//! Finalization (CDA-FP-001 §3.2, §4, §5.2, §5.4): the single FStart, one
//! KeyPackage offer per noncreator, the locked selection and the one initial
//! group, the transcript T with C and R from actual engine state, and the
//! complete readiness set (G03).
//!
//! Engine work runs in the same SQLite transaction as the formation state
//! (the [`Engine`] passed in is bound to that transaction), so the offer and
//! its private KeyPackage state, the selection lock and the group, or the
//! consumed Welcome and the own readiness statement commit together.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::commitment::{commit, digest, ACCEPTANCE, BOUND_ROSTER, FINALIZATION_START, FORMATION_CONTEXT, INVITATION, OFFER, ROSTER_COMMITMENT, ROUTING_ROSTER};
use super::jcs::canonical;
use super::pairing::{FormationState, Role};
use super::records::{check_human_window, verify_signed, FINALIZATION_WINDOW, HUMAN_WINDOW};
use super::{decode_b64url_range, invalid, Closed, MAX_TIME, PROFILE};
use crate::error::{CircleMlsError, Result};
use crate::profile::{decode_b64url, encode_b64url};
use crate::types::{FormationResult, RosterEntry};

/// One complete KeyPackage MLSMessage (§4.1.1).
pub const MAX_KEY_PACKAGE_BYTES: usize = 8192;
/// One common complete Welcome MLSMessage (§4.1.1).
pub const MAX_WELCOME_BYTES: usize = 65_536;
/// E + 601 must stay representable (§4).
const ACTIVATION_GRACE: u64 = 601;

fn not_permitted(reason: impl Into<String>) -> CircleMlsError {
    CircleMlsError::NotPermitted(reason.into())
}

fn formation_error(reason: impl Into<String>) -> CircleMlsError {
    CircleMlsError::Formation(reason.into())
}

fn t(record: &Value, field: &str) -> u64 {
    record["body"][field].as_u64().unwrap_or(u64::MAX)
}

/// MLS engine operations on this attempt's Circle, inside the caller's
/// transaction.
pub(crate) trait Engine {
    fn key_package(&mut self, not_before: u64, not_after: u64) -> Result<Vec<u8>>;
    /// Creator: an admissible KeyPackage of exactly this member and bound MLS
    /// signature key, ending by `max_not_after`.
    fn check_key_package(&mut self, key_package: &[u8], member_id: &str, signature_key: &[u8], max_not_after: u64) -> Result<()>;
    fn create_group(&mut self, roster: Vec<RosterEntry>, key_packages: Vec<Vec<u8>>, max_not_after: u64) -> Result<FormationResult>;
    fn join_group(&mut self, roster: Vec<RosterEntry>, welcome: Vec<u8>) -> Result<FormationResult>;
    fn exporter(&mut self, context: &[u8]) -> Result<Vec<u8>>;
}

/// Durable finalization state of one attempt.
#[derive(Serialize, Deserialize, Clone, Default)]
pub(crate) struct Finalization {
    pub bound_roster: Value,
    pub start: Value,
    pub f0: String,
    pub descriptor: Value,
    pub r0: String,
    /// Creator: verified offers and package bytes by MemberID.
    pub offers: BTreeMap<String, (Value, String)>,
    /// Noncreator: own exact offer and package (base64url).
    pub own_offer: Option<(Value, String)>,
    pub transcript: Option<Value>,
    pub c: Option<String>,
    pub r: Option<String>,
    /// Verified original ready statements by signer MemberID.
    pub readiness: BTreeMap<String, Value>,
    /// Prepared outbound envelopes that may be delivered again before E.
    pub outbound: Vec<String>,
    /// Set only on a validated, matching provider `200 active` (§6.2.1).
    pub activated: bool,
    /// Provider custody: exposure flags, observation and scheduler (§5.5).
    #[serde(default)]
    pub provider: super::provider::ProviderState,
}

impl Finalization {
    pub(crate) fn f(&self) -> u64 {
        t(&self.start, "issuedAt")
    }
    pub(crate) fn e(&self) -> u64 {
        t(&self.start, "expiresAt")
    }
}

/// A bound member, as projected from the verified bound roster B.
#[derive(Clone)]
pub(crate) struct Member {
    pub member_id: String,
    pub slot_id: String,
    pub formation_key: String,
    pub recipient_key: String,
    pub mls_key: String,
    pub authorization_key: Value,
}

/// Projects B into members, in slot order. B must already be verified.
pub(crate) fn members(bound: &Value) -> Vec<Member> {
    bound["bindings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| {
            let a = &b["acceptance"]["body"];
            let s = |f: &str| a[f].as_str().unwrap_or_default().to_string();
            Member {
                member_id: s("signerMemberID"),
                slot_id: s("slotID"),
                formation_key: s("formationSigningKey"),
                recipient_key: s("recipientKey"),
                mls_key: s("mlsSignatureKey"),
                authorization_key: a["authorizationKey"].clone(),
            }
        })
        .collect()
}

/// Verifies a complete bound roster object against the pinned manifest
/// (§2.2, §3.5, §3.2.1). `f` bounds every boundAt; `issued` (the containing
/// transfer's issuedAt) bounds every nested event time.
pub(crate) fn verify_bound_roster(m: &Value, intended: &str, bound: &Value, f: u64, issued: u64) -> Result<Vec<Member>> {
    let o = Closed::new(bound, &["intendedManifestCommitment", "bindings"])?;
    if o.get("intendedManifestCommitment") != intended {
        return Err(formation_error("bound roster is for another manifest"));
    }
    let slots = m["slots"].as_array().ok_or_else(|| invalid("manifest slots"))?;
    let bindings = o.get("bindings").as_array().ok_or_else(|| invalid("bindings"))?;
    if bindings.len() != slots.len() {
        return Err(formation_error("bound roster does not cover every slot"));
    }
    let (circle, formation) = (m["circleID"].as_str().unwrap_or_default(), m["formationID"].as_str().unwrap_or_default());
    let creator = m["creatorMemberID"].as_str().unwrap_or_default();
    let creator_key = decode_b64url(m["initiatorFormationSigningKey"].as_str().unwrap_or_default(), 32)?;
    let h = m["humanIssuedAt"].as_u64().unwrap_or(u64::MAX);
    let h_end = h.saturating_add(HUMAN_WINDOW);
    let mut signing: Vec<Value> = vec![];
    let mut recipients: Vec<Value> = vec![];
    let mut ids: Vec<Value> = vec![];
    for (binding, slot) in bindings.iter().zip(slots) {
        let b = Closed::new(binding, &["invitation", "acceptance", "attestation"])?;
        let (inv, acc, att) = (b.get("invitation"), b.get("acceptance"), b.get("attestation"));
        let member = acc["body"]["signerMemberID"].as_str().ok_or_else(|| invalid("acceptance signer"))?;
        let member_key = decode_b64url(acc["body"]["formationSigningKey"].as_str().ok_or_else(|| invalid("formation key"))?, 32)?;
        verify_signed(acc, "accept", circle, formation, member, &member_key)?;
        verify_signed(att, "attest", circle, formation, creator, &creator_key)?;
        let a = &acc["body"];
        let (accepted, bound_at) = (t(acc, "acceptedAt"), t(att, "boundAt"));
        let own_slot = slot["slotID"] == m["initiatorSlotID"];
        let mut ok = a["slotID"] == slot["slotID"]
            && a["intendedManifestCommitment"] == intended
            && att["body"]["intendedManifestCommitment"] == intended
            && att["body"]["slotID"] == slot["slotID"]
            && att["body"]["memberID"] == member
            && att["body"]["acceptanceCommitment"] == commit(ACCEPTANCE, acc)?
            && h <= accepted
            && accepted <= bound_at
            && bound_at < h_end
            && bound_at <= f
            && bound_at <= issued;
        if own_slot {
            ok = ok
                && inv.is_null()
                && member == creator
                && a["invitationCommitment"].is_null()
                && a["pairingTranscriptDigest"].is_null()
                && a["formationSigningKey"] == m["initiatorFormationSigningKey"]
                && a["recipientKey"] == m["initiatorRecipientKey"];
        } else {
            verify_signed(inv, "invite", circle, formation, creator, &creator_key)?;
            ok = ok
                && member != creator
                && inv["body"]["slotID"] == slot["slotID"]
                && inv["body"]["intendedManifestCommitment"] == intended
                && a["invitationCommitment"] == commit(INVITATION, inv)?
                && !a["pairingTranscriptDigest"].is_null()
                && t(inv, "issuedAt") <= accepted
                && h <= t(inv, "issuedAt")
                && bound_at < t(inv, "expiresAt")
                && t(inv, "expiresAt") <= h_end
                && t(inv, "issuedAt") <= issued;
        }
        if !ok {
            return Err(formation_error("bound roster binding not admitted"));
        }
        ids.push(json!(member));
        signing.extend([a["authorizationKey"]["publicKey"].clone(), a["mlsSignatureKey"].clone(), a["formationSigningKey"].clone()]);
        recipients.push(a["recipientKey"].clone());
    }
    for list in [&ids, &signing, &recipients] {
        for (i, x) in list.iter().enumerate() {
            if list[i + 1..].contains(x) {
                return Err(formation_error("bound roster repeats a member or key"));
            }
        }
    }
    Ok(members(bound))
}

/// D: the eight-field routing descriptor (§4.2).
fn descriptor(m: &Value, members: &[Member], f: u64, e: u64) -> Value {
    let mut roster: Vec<Value> = members.iter().map(|x| json!({"memberID": x.member_id, "authorizationKey": x.authorization_key})).collect();
    roster.sort_by(|a, b| a["memberID"].as_str().cmp(&b["memberID"].as_str()));
    json!({
        "formationProfile": PROFILE,
        "circleID": m["circleID"],
        "formationID": m["formationID"],
        "providerOrigin": m["providerOrigin"],
        "creatorMemberID": m["creatorMemberID"],
        "issuedAt": f,
        "expiresAt": e,
        "roster": roster,
    })
}

/// The MLS roster pinned by B: MemberID and MLS signature key.
fn mls_roster(members: &[Member]) -> Result<Vec<RosterEntry>> {
    members
        .iter()
        .map(|x| Ok(RosterEntry { member_id: x.member_id.clone(), signature_key: decode_b64url(&x.mls_key, 32)? }))
        .collect()
}

/// What a received finalization input did.
pub(crate) enum Step {
    Out(Vec<Vec<u8>>),
    /// Identical statement already held: no effect.
    Same,
    /// Authenticated contradiction: sticky halt.
    Conflict(String),
}

impl FormationState {
    pub(crate) fn fin(&self) -> Result<&Finalization> {
        self.finalization.as_ref().ok_or_else(|| not_permitted("finalization not started"))
    }

    fn m(&self) -> &Value {
        self.manifest.as_ref().expect("manifest admitted")
    }

    fn own_slot(&self) -> String {
        match self.role {
            Role::Creator => self.m()["initiatorSlotID"].as_str().unwrap_or_default().into(),
            Role::Invitee => self.invitee.as_ref().map(|s| s.q1["slotID"].as_str().unwrap_or_default().into()).unwrap_or_default(),
        }
    }

    fn remember(&mut self, outbound: &[Vec<u8>]) {
        if let Some(f) = self.finalization.as_mut() {
            f.outbound.extend(outbound.iter().map(|b| String::from_utf8(b.clone()).expect("JSON")));
        }
    }

    /// Creator: fixes the one FStart at F = now and sends B and the signed
    /// start to every bound member (§3.2).
    pub(crate) fn finalize(&mut self, now: u64) -> Result<Vec<Vec<u8>>> {
        if self.role != Role::Creator {
            return Err(not_permitted("only the creator starts finalization"));
        }
        if self.finalization.is_some() {
            return Err(not_permitted("finalization already started; no second FStart"));
        }
        let bound = self.bound_roster().ok_or_else(|| not_permitted("every slot must be bound first"))?;
        let m = self.m().clone();
        let h = m["humanIssuedAt"].as_u64().expect("checked");
        let f = now;
        if f < h || f >= h + HUMAN_WINDOW {
            return Err(not_permitted("finalization start outside the human window"));
        }
        check_human_window(h)?;
        let e = f + FINALIZATION_WINDOW;
        if e + ACTIVATION_GRACE > MAX_TIME {
            return Err(invalid("E + 601 must be a representable timestamp"));
        }
        let intended = self.intended.clone().expect("creator manifest");
        let members = verify_bound_roster(&m, &intended, &bound, f, f)?;
        let start = self.signer()?.sign_record(json!({
            "type": "start", "formationProfile": PROFILE, "circleID": self.circle_id, "formationID": self.formation_id,
            "signerMemberID": self.member_id, "intendedManifestCommitment": intended,
            "boundRosterCommitment": commit(BOUND_ROSTER, &bound)?, "issuedAt": f, "expiresAt": e,
        }))?;
        let d = descriptor(&m, &members, f, e);
        self.finalization = Some(Finalization {
            f0: commit(FINALIZATION_START, &start["body"])?,
            r0: commit(ROUTING_ROSTER, &d)?,
            descriptor: d,
            bound_roster: bound.clone(),
            start: start.clone(),
            ..Default::default()
        });
        let mut out = vec![];
        for x in members.iter().filter(|x| x.member_id != self.member_id) {
            let payload = json!({"boundRoster": bound, "start": start});
            out.push(self.emit("finalization-start", payload, &x.member_id, &x.recipient_key, e, now)?.1);
        }
        self.remember(&out);
        Ok(out)
    }

    /// The authorized transfer signer key for a finalization kind.
    pub(crate) fn finalization_signer(&self, kind: &str, signer: &str) -> Result<String> {
        let m = self.manifest.as_ref().ok_or_else(|| not_permitted("manifest not yet admitted"))?;
        let creator = m["creatorMemberID"].as_str().unwrap_or_default();
        match kind {
            "finalization-start" | "initial-group" if signer == creator && self.role == Role::Invitee => {
                Ok(m["initiatorFormationSigningKey"].as_str().unwrap_or_default().into())
            }
            "keypackage-offer" | "readiness" => {
                let f = self.fin()?;
                members(&f.bound_roster)
                    .into_iter()
                    .find(|x| x.member_id == signer && x.member_id != self.member_id && (kind == "readiness" || self.role == Role::Creator))
                    .map(|x| x.formation_key)
                    .ok_or_else(|| formation_error("transfer signer is not an authorized bound member"))
            }
            _ => Err(formation_error(format!("{kind} not authorized from this signer"))),
        }
    }

    /// Dispatch of an authenticated finalization transfer.
    pub(crate) fn on_finalization(&mut self, record: &Value, now: u64, engine: &mut dyn Engine) -> Result<Step> {
        let body = &record["body"];
        let kind = body["kind"].as_str().unwrap_or_default();
        let issued = t(record, "issuedAt");
        if body["intendedManifestCommitment"] != json!(self.intended) || issued > now {
            return Err(not_permitted("transfer scope or time not admitted"));
        }
        if kind == "abort" {
            return self.on_abort(record, now);
        }
        if kind == "finalization-start" {
            return self.on_start(record, now, engine);
        }
        let fin = self.fin()?;
        let (f, e) = (fin.f(), fin.e());
        if t(record, "expiresAt") != e || issued < f || now >= e {
            return Err(not_permitted("finalization transfer outside F..E"));
        }
        match (self.role, kind) {
            (Role::Creator, "keypackage-offer") => self.on_offer(record, now, engine),
            (Role::Invitee, "initial-group") => self.on_initial_group(record, now, engine),
            (_, "readiness") => self.on_readiness(record, engine),
            _ => Err(not_permitted(format!("transfer kind {kind} not expected now"))),
        }
    }

    /// Noncreator: admits B and FStart, then creates its one KeyPackage and
    /// signed offer (revision 1) and sends them to the creator.
    fn on_start(&mut self, record: &Value, now: u64, engine: &mut dyn Engine) -> Result<Step> {
        if self.role != Role::Invitee || self.finalization.is_some() {
            return Err(not_permitted("finalization-start not expected now"));
        }
        let session = self.invitee.clone().ok_or_else(|| not_permitted("no pairing"))?;
        let acceptance = session.acceptance.clone().ok_or_else(|| not_permitted("own acceptance not sent"))?;
        let p = Closed::new(&record["body"]["payload"], &["boundRoster", "start"])?;
        let (bound, start) = (p.get("boundRoster").clone(), p.get("start").clone());
        let m = self.m().clone();
        let intended = self.intended.clone().expect("admitted");
        let creator = m["creatorMemberID"].as_str().unwrap_or_default();
        let creator_key = decode_b64url(m["initiatorFormationSigningKey"].as_str().unwrap_or_default(), 32)?;
        verify_signed(&start, "start", &self.circle_id, &self.formation_id, creator, &creator_key)?;
        let (f, e) = (t(&start, "issuedAt"), t(&start, "expiresAt"));
        let h = m["humanIssuedAt"].as_u64().unwrap_or(u64::MAX);
        let issued = t(record, "issuedAt");
        let start_ok = start["body"]["intendedManifestCommitment"] == intended
            && start["body"]["boundRosterCommitment"] == commit(BOUND_ROSTER, &bound)?
            && f.checked_add(FINALIZATION_WINDOW) == Some(e)
            && h <= f
            && f < h + HUMAN_WINDOW
            && f <= now
            && now < e
            && t(record, "expiresAt") == e
            && e + ACTIVATION_GRACE <= MAX_TIME
            && f <= issued
            && issued < e;
        if !start_ok {
            return Err(formation_error("finalization start not admitted"));
        }
        let members = verify_bound_roster(&m, &intended, &bound, f, issued)?;
        let own = members
            .iter()
            .position(|x| x.member_id == self.member_id)
            .ok_or_else(|| formation_error("own member missing from the bound roster"))?;
        let own_binding = &bound["bindings"][own];
        let own_ok = own_binding["acceptance"] == acceptance
            && session.attestation.as_ref().is_none_or(|a| own_binding["attestation"] == *a)
            && own_binding["acceptance"]["body"]["slotID"] == session.q1["slotID"];
        if !own_ok {
            return Err(formation_error("bound roster does not carry this device's exact binding"));
        }
        let f0 = commit(FINALIZATION_START, &start["body"])?;
        let d = descriptor(&m, &members, f, e);
        // One fresh KeyPackage: lifetime now..E (at most 86400 s, ends by E).
        let key_package = engine.key_package(now, e)?;
        let offer = self.signer()?.sign_record(json!({
            "type": "offer", "formationProfile": PROFILE, "circleID": self.circle_id, "formationID": self.formation_id,
            "signerMemberID": self.member_id, "finalizationCommitment": f0, "slotID": session.q1["slotID"],
            "revision": 1, "offeredAt": now, "keyPackageDigest": digest(&key_package),
        }))?;
        let kp = encode_b64url(&key_package);
        let mut session = session;
        if session.attestation.is_none() {
            session.attestation = Some(own_binding["attestation"].clone());
        }
        self.invitee = Some(session);
        self.finalization = Some(Finalization {
            r0: commit(ROUTING_ROSTER, &d)?,
            descriptor: d,
            f0,
            bound_roster: bound,
            start,
            own_offer: Some((offer.clone(), kp.clone())),
            ..Default::default()
        });
        let (_, bytes) = self.emit(
            "keypackage-offer",
            json!({"offer": offer, "keyPackage": kp}),
            creator,
            m["initiatorRecipientKey"].as_str().unwrap_or_default(),
            e,
            now,
        )?;
        self.remember(std::slice::from_ref(&bytes));
        Ok(Step::Out(vec![bytes]))
    }

    /// Checks a `{offer, keyPackage}` pair against B and F0; returns the
    /// package bytes.
    fn check_offer(&self, pair: &Value, member: &Member, fin: &Finalization, issued: u64) -> Result<Vec<u8>> {
        let p = Closed::new(pair, &["offer", "keyPackage"])?;
        let offer = p.get("offer");
        verify_signed(offer, "offer", &self.circle_id, &self.formation_id, &member.member_id, &decode_b64url(&member.formation_key, 32)?)?;
        let bytes = decode_b64url_range(p.str("keyPackage")?, 1, MAX_KEY_PACKAGE_BYTES)?;
        let at = t(offer, "offeredAt");
        let ok = offer["body"]["finalizationCommitment"] == fin.f0
            && offer["body"]["slotID"] == member.slot_id
            && offer["body"]["revision"] == 1
            && offer["body"]["keyPackageDigest"] == digest(&bytes)
            && fin.f() <= at
            && at < fin.e()
            && at <= issued;
        if !ok {
            return Err(formation_error("KeyPackage offer not admitted"));
        }
        Ok(bytes)
    }

    /// Creator: one revision-1 offer per noncreator. The last one locks the
    /// selection and creates the one initial group in the same transaction.
    fn on_offer(&mut self, record: &Value, now: u64, engine: &mut dyn Engine) -> Result<Step> {
        let fin = self.fin()?.clone();
        if fin.transcript.is_some() {
            return Err(not_permitted("selection already locked"));
        }
        let signer = record["body"]["signerMemberID"].as_str().unwrap_or_default().to_string();
        let all = members(&fin.bound_roster);
        let member = all.iter().find(|x| x.member_id == signer).ok_or_else(|| formation_error("offer from an unbound member"))?;
        let pair = &record["body"]["payload"];
        let bytes = self.check_offer(pair, member, &fin, t(record, "issuedAt"))?;
        let entry = (pair["offer"].clone(), pair["keyPackage"].as_str().unwrap_or_default().to_string());
        if let Some(held) = fin.offers.get(&signer) {
            if *held == entry {
                return Ok(Step::Same);
            }
            return Ok(Step::Conflict(format!("two different revision-1 offers from {signer}")));
        }
        // Checked now, so a stored offer can never block the group later.
        engine.check_key_package(&bytes, &member.member_id, &decode_b64url(&member.mls_key, 32)?, fin.e())?;
        let fin = self.finalization.as_mut().expect("started");
        fin.offers.insert(signer, entry);
        if fin.offers.len() + 1 < all.len() {
            return Ok(Step::Out(vec![]));
        }
        self.create_initial_group(&all, now, engine).map(Step::Out)
    }

    fn create_initial_group(&mut self, all: &[Member], now: u64, engine: &mut dyn Engine) -> Result<Vec<Vec<u8>>> {
        let fin = self.fin()?.clone();
        // Exact ordered selection: ASCII MemberID order, no creator entry.
        let selected: Vec<(&String, &(Value, String))> = fin.offers.iter().collect();
        let packages: Vec<Vec<u8>> = selected.iter().map(|(_, (_, kp))| decode_b64url_range(kp, 1, MAX_KEY_PACKAGE_BYTES)).collect::<Result<_>>()?;
        let result = engine.create_group(mls_roster(all)?, packages, fin.e())?;
        let welcome = result.welcome.clone().ok_or_else(|| formation_error("no Welcome"))?;
        if welcome.len() > MAX_WELCOME_BYTES {
            return Err(formation_error("Welcome exceeds 65536 bytes"));
        }
        let (transcript, c, r) = self.transcript(&fin, &result, &welcome)?;
        let ready = self.own_ready(&r, &transcript, now, engine)?;
        let selection: Vec<Value> = selected.iter().map(|(_, (offer, kp))| json!({"offer": offer, "keyPackage": kp})).collect();
        let payload = json!({
            "finalizationCommitment": fin.f0,
            "selectedPackages": selection,
            "welcome": encode_b64url(&welcome),
            "groupContextDigest": transcript["groupContextDigest"],
            "formationContextCommitment": c,
            "rosterCommitment": r,
        });
        let mut out = vec![];
        for x in all.iter().filter(|x| x.member_id != self.member_id) {
            out.push(self.emit("initial-group", payload.clone(), &x.member_id, &x.recipient_key, fin.e(), now)?.1);
            out.push(self.emit("readiness", ready.clone(), &x.member_id, &x.recipient_key, fin.e(), now)?.1);
        }
        let own = self.member_id.clone();
        let f = self.finalization.as_mut().expect("started");
        f.transcript = Some(transcript);
        f.c = Some(c);
        f.r = Some(r);
        f.readiness.insert(own, ready);
        f.provider.r_exp = true;
        self.remember(&out);
        Ok(out)
    }

    /// T, C and R from actual verified engine state (§4.2, §4.1.1).
    fn transcript(&self, fin: &Finalization, result: &FormationResult, welcome: &[u8]) -> Result<(Value, String, String)> {
        if result.epoch != 1 || result.epoch_authenticator.len() != 32 {
            return Err(formation_error("initial group is not at epoch 1"));
        }
        let mut selected: Vec<Value> = fin
            .offers
            .iter()
            .map(|(id, (offer, _))| Ok(json!({"memberID": id, "offerCommitment": commit(OFFER, offer)?})))
            .collect::<Result<_>>()?;
        selected.sort_by(|a, b| a["memberID"].as_str().cmp(&b["memberID"].as_str()));
        let transcript = json!({
            "intendedManifestCommitment": self.intended,
            "boundRosterCommitment": commit(BOUND_ROSTER, &fin.bound_roster)?,
            "finalizationCommitment": fin.f0,
            "routingCommitment": fin.r0,
            "selectedOffers": selected,
            "mlsGroupID": self.circle_id,
            "mlsEpoch": "1",
            "groupContextDigest": digest(&result.group_context),
            "welcomeDigest": digest(welcome),
            "epochAuthenticator": encode_b64url(&result.epoch_authenticator),
        });
        let c = commit(FORMATION_CONTEXT, &transcript)?;
        let r = commit(ROSTER_COMMITMENT, &json!({"descriptor": fin.descriptor, "formationContextCommitment": c}))?;
        Ok((transcript, c, r))
    }

    fn exporter_context(&self, r: &str, member_id: &str) -> Result<Vec<u8>> {
        canonical(&json!({"formationProfile": PROFILE, "circleID": self.circle_id, "formationID": self.formation_id,
                          "rosterCommitment": r, "memberID": member_id}))
    }

    /// The own signed ready statement with the purpose-bound exporter witness.
    fn own_ready(&self, r: &str, transcript: &Value, now: u64, engine: &mut dyn Engine) -> Result<Value> {
        let witness = engine.exporter(&self.exporter_context(r, &self.member_id)?)?;
        self.signer()?.sign_record(json!({
            "type": "ready", "formationProfile": PROFILE, "circleID": self.circle_id, "formationID": self.formation_id,
            "signerMemberID": self.member_id, "intendedManifestCommitment": self.intended, "rosterCommitment": r,
            "slotID": self.own_slot(), "groupContextDigest": transcript["groupContextDigest"],
            "formationSigningKey": encode_b64url(&self.signer()?.public_key()), "issuedAt": now,
            "exporterWitness": encode_b64url(&witness),
        }))
    }

    /// Noncreator: verifies the selection (own exact offer included), joins
    /// through the Welcome, derives T/C/R locally and compares the claims,
    /// then signs and sends its own readiness to every other member.
    fn on_initial_group(&mut self, record: &Value, now: u64, engine: &mut dyn Engine) -> Result<Step> {
        let fin = self.fin()?.clone();
        if fin.transcript.is_some() {
            return Err(not_permitted("initial group already integrated"));
        }
        let (own_offer, own_kp) = fin.own_offer.clone().ok_or_else(|| not_permitted("no own offer"))?;
        let p = Closed::new(
            &record["body"]["payload"],
            &["finalizationCommitment", "selectedPackages", "welcome", "groupContextDigest", "formationContextCommitment", "rosterCommitment"],
        )?;
        for d in ["groupContextDigest", "formationContextCommitment", "rosterCommitment"] {
            p.bytes(d, 32)?;
        }
        if p.get("finalizationCommitment") != fin.f0.as_str() {
            return Err(formation_error("initial group is for another finalization"));
        }
        let all = members(&fin.bound_roster);
        let mut noncreators: Vec<&Member> = all.iter().filter(|x| x.member_id != self.m()["creatorMemberID"]).collect();
        noncreators.sort_by(|a, b| a.member_id.cmp(&b.member_id));
        let selection = p.get("selectedPackages").as_array().ok_or_else(|| invalid("selectedPackages"))?;
        if selection.len() != noncreators.len() {
            return Err(formation_error("selection must hold exactly one package per noncreator"));
        }
        let mut offers = BTreeMap::new();
        let mut packages = vec![];
        for (pair, member) in selection.iter().zip(&noncreators) {
            let bytes = self.check_offer(pair, member, &fin, t(record, "issuedAt"))?;
            if member.member_id == self.member_id && (pair["offer"] != own_offer || pair["keyPackage"] != own_kp.as_str()) {
                return Ok(Step::Conflict("selection does not carry this device's exact offer".into()));
            }
            offers.insert(member.member_id.clone(), (pair["offer"].clone(), pair["keyPackage"].as_str().unwrap_or_default().to_string()));
            packages.push(bytes);
        }
        let welcome = decode_b64url_range(p.str("welcome")?, 1, MAX_WELCOME_BYTES)?;
        let result = engine.join_group(mls_roster(&all)?, welcome.clone())?;
        let mut local = fin.clone();
        local.offers = offers;
        let (transcript, c, r) = self.transcript(&local, &result, &welcome)?;
        if p.get("groupContextDigest") != &transcript["groupContextDigest"] || p.get("formationContextCommitment") != c.as_str() || p.get("rosterCommitment") != r.as_str() {
            return Ok(Step::Conflict("initial group claims differ from the locally verified state".into()));
        }
        let ready = self.own_ready(&r, &transcript, now, engine)?;
        let mut out = vec![];
        for x in all.iter().filter(|x| x.member_id != self.member_id) {
            out.push(self.emit("readiness", ready.clone(), &x.member_id, &x.recipient_key, fin.e(), now)?.1);
        }
        let own = self.member_id.clone();
        let f = self.finalization.as_mut().expect("started");
        f.offers = local.offers;
        f.transcript = Some(transcript);
        f.c = Some(c);
        f.r = Some(r);
        // Readiness that arrived before the group is never buffered (it was
        // deferred); hold only verified statements.
        f.readiness.insert(own, ready);
        f.provider.r_exp = true;
        self.remember(&out);
        Ok(Step::Out(out))
    }

    /// One original ready statement, directly or relayed by a bound member.
    fn on_readiness(&mut self, record: &Value, engine: &mut dyn Engine) -> Result<Step> {
        let fin = self.fin()?.clone();
        let (r, transcript) = match (&fin.r, &fin.transcript) {
            (Some(r), Some(tr)) => (r.clone(), tr.clone()),
            _ => return Err(not_permitted("readiness before the group is established (deferred)")),
        };
        let ready = &record["body"]["payload"];
        let signer = ready["body"]["signerMemberID"].as_str().ok_or_else(|| invalid("ready signer"))?.to_string();
        let member = members(&fin.bound_roster)
            .into_iter()
            .find(|x| x.member_id == signer && x.member_id != self.member_id)
            .ok_or_else(|| formation_error("ready statement from an unbound member"))?;
        verify_signed(ready, "ready", &self.circle_id, &self.formation_id, &signer, &decode_b64url(&member.formation_key, 32)?)?;
        let b = &ready["body"];
        let issued = t(ready, "issuedAt");
        let witness = engine.exporter(&self.exporter_context(&r, &signer)?)?;
        let ok = b["intendedManifestCommitment"] == json!(self.intended)
            && b["slotID"] == member.slot_id
            && b["formationSigningKey"] == member.formation_key
            && fin.f() <= issued
            && issued < fin.e()
            && issued <= t(record, "issuedAt");
        if !ok {
            return Err(formation_error("ready statement not admitted"));
        }
        if b["rosterCommitment"] != r || b["groupContextDigest"] != transcript["groupContextDigest"] || b["exporterWitness"] != encode_b64url(&witness) {
            return Ok(Step::Conflict(format!("ready statement of {signer} is for another group context")));
        }
        if let Some(held) = fin.readiness.get(&signer) {
            return Ok(if held == ready { Step::Same } else { Step::Conflict(format!("two different ready statements from {signer}")) });
        }
        self.finalization.as_mut().expect("started").readiness.insert(signer, ready.clone());
        Ok(Step::Out(vec![]))
    }

    /// G03: a verified ready statement from every member for one context.
    pub(crate) fn readiness_complete(&self) -> bool {
        self.finalization.as_ref().is_some_and(|f| f.r.is_some() && f.readiness.len() == members(&f.bound_roster).len())
    }

    /// The ten-field CDA provision body (D flattened plus C and R), creator only.
    pub(crate) fn provision_body(&self) -> Result<Option<Vec<u8>>> {
        let f = self.fin()?;
        if self.role != Role::Creator {
            return Ok(None);
        }
        let mut body = f.descriptor.clone();
        body["formationContextCommitment"] = json!(f.c);
        body["rosterCommitment"] = json!(f.r);
        Ok(Some(canonical(&body)?))
    }
}
