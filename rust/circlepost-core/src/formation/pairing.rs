//! Durable direct pairing and slot binding (CP-FP-001 §3, §5.3.1) for both
//! roles. The state of one local formation attempt is a single serialized
//! [`FormationState`] row; every operation loads it, checks, mutates and
//! writes it back together with its replay facts in one SQLite transaction,
//! before any output leaves the core.
//!
//! Time: callers pass a trusted UTC `now`. The state keeps a high-water mark
//! and fails closed if the clock goes backwards. The 1800-second session bound
//! is measured on that same nonregressing clock.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::commitment::{commit, ACCEPTANCE, BOUND_ROSTER, INTENDED_MANIFEST, INVITATION, TRANSFER};
use super::envelope::{self, Recipient, Scope};
use super::finalize::{Engine, Finalization, Step};
use super::jcs::{canonical, parse_exact};
use super::keys::{admit_ed25519_public, random_bytes, x25519_public, FormationSigner};
use super::qr::{self, QrKind};
use super::records::{
    check_authorization_key, check_human_window, check_label, check_manifest, key_bytes, verify_signed,
    HUMAN_WINDOW, MAX_GENERATION, PAIR_WINDOW,
};
use super::{invalid, PROFILE};
use crate::engine::{EngineError, Result};
use crate::rng::Rng;
use super::util::{decode_b64url, encode_b64url};

/// Accepted distinct envelope IDs per local attempt (§5.1).
pub const MAX_ADMITTED_ENVELOPES: u64 = 1024;

fn not_permitted(reason: impl Into<String>) -> EngineError {
    EngineError::NotPermitted(reason.into())
}

fn formation_error(reason: impl Into<String>) -> EngineError {
    EngineError::Formation(reason.into())
}

fn random_id(rng: &mut dyn Rng) -> String {
    encode_b64url(&random_bytes::<16>(rng))
}

fn time_of(record: &Value, field: &str) -> u64 {
    record["body"][field].as_u64().unwrap_or(u64::MAX)
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Creator,
    Invitee,
}

/// Creator view of one direct pairing session (one invitation generation).
#[derive(Serialize, Deserialize, Clone)]
pub struct CreatorSession {
    pub q1: Value,
    pub started_at: u64,
    pub q2: Option<Value>,
    pub q: Option<String>,
    pub challenge: Option<String>,
    /// Exact signed pairing transfers in step order (1..3).
    pub steps: Vec<Value>,
    /// Last prepared outbound envelopes of this session (for exact retry).
    pub outbound: Vec<String>,
    pub retired: bool,
    /// Code mode (CP-PC-001): Q1 goes over the carrier under a code, never as
    /// a QR observation, and Q binds the code transcript (PC-13, PC-14).
    #[serde(default)]
    pub code: bool,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct CreatorSlot {
    pub slot_id: String,
    pub label: String,
    pub own: bool,
    /// Current signed invitation (None for the creator's own slot).
    pub invitation: Option<Value>,
    pub session: Option<CreatorSession>,
    /// {invitation, acceptance, attestation} once bound.
    pub binding: Option<Value>,
    /// Failed code runs since the user last chose to continue (PC-5).
    #[serde(default)]
    pub code_failures: u32,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct InviteeSession {
    pub q1: Value,
    pub q2: Value,
    pub q: String,
    pub entered_at: u64,
    pub invitation: Option<Value>,
    pub challenge: Option<String>,
    pub steps: Vec<Value>,
    pub acceptance: Option<Value>,
    pub attestation: Option<Value>,
    pub outbound: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct FormationState {
    pub role: Role,
    pub formation_id: String,
    pub member_id: String,
    pub signing_seed: String,
    pub recipient_secret: String,
    pub authorization_key: Value,
    pub mls_signature_key: String,
    pub manifest: Option<Value>,
    pub intended: Option<String>,
    /// Nonregressing trusted-clock high-water mark.
    pub clock: u64,
    pub stopped: Option<String>,
    pub slots: Vec<CreatorSlot>,
    pub invitee: Option<InviteeSession>,
    /// Finalization state once FStart is fixed (creator) or admitted.
    #[serde(default)]
    pub finalization: Option<Finalization>,
    /// Prepared advisory stops, deliverable again until `abort_expires`.
    #[serde(default)]
    pub abort_outbound: Vec<String>,
    #[serde(default)]
    pub abort_expires: u64,
    /// Temporary formation keys and caches erased (§5.5).
    #[serde(default)]
    pub keys_erased: bool,
    /// Unfinished MLS state of the attempt discarded (§5.5).
    #[serde(default)]
    pub mls_erased: bool,
    /// Explicit irreversible local discard.
    #[serde(default)]
    pub discarded: bool,
    /// The provider-assigned CircleID, pinned from the first validated
    /// CircleStatus of this formation (CP-FP-001 §6.4). Never chosen or
    /// proposed by the client and never part of a formation record.
    #[serde(default)]
    pub circle_id: Option<String>,
}

/// Effect of one admitted input or local action.
pub enum Disposition {
    Accepted,
    Duplicate,
    Conflict,
}

pub struct Output {
    pub disposition: Disposition,
    pub outbound: Vec<Vec<u8>>,
}

impl Output {
    fn accepted(outbound: Vec<Vec<u8>>) -> Self {
        Output { disposition: Disposition::Accepted, outbound }
    }
}

/// Lookup of an admitted envelope ID: (digest, cached response, response expiry).
pub type SeenLookup<'a> = dyn Fn(&str) -> Result<Option<(String, String, u64)>> + 'a;

/// A replay fact to persist with the state change (§5.3.1).
pub struct InputFact {
    pub envelope_id: String,
    pub digest: String,
    pub semantic_key: String,
    pub response: Vec<String>,
    pub response_expires: u64,
}

impl FormationState {
    pub fn signer(&self) -> Result<FormationSigner> {
        if self.keys_erased {
            return Err(not_permitted("formation keys erased"));
        }
        let seed = decode_b64url(&self.signing_seed, 32)?;
        FormationSigner::from_seed(&seed.try_into().expect("32"))
    }

    pub fn recipient_secret(&self) -> Result<[u8; 32]> {
        if self.keys_erased {
            return Err(not_permitted("formation keys erased"));
        }
        Ok(decode_b64url(&self.recipient_secret, 32)?.try_into().expect("32"))
    }

    pub fn recipient_key_digest(&self) -> Result<String> {
        envelope::recipient_key_digest(&x25519_public(&self.recipient_secret()?))
    }

    fn scope(&self) -> Scope {
        Scope { formation_id: self.formation_id.clone() }
    }

    fn h(&self) -> Option<u64> {
        self.manifest.as_ref().and_then(|m| m["humanIssuedAt"].as_u64())
    }

    fn intended(&self) -> Result<&str> {
        self.intended.as_deref().ok_or_else(|| not_permitted("manifest not yet admitted"))
    }

    /// Advances the nonregressing clock; fails closed on regression.
    pub fn tick(&mut self, now: u64) -> Result<()> {
        if now < self.clock {
            return Err(not_permitted("trusted clock regressed; formation fails closed"));
        }
        self.clock = now;
        // No readiness set by E: the attempt has failed (§4).
        if self.stopped.is_none() && !self.readiness_complete() && self.finalization.as_ref().is_some_and(|f| now >= f.e()) {
            self.stopped = Some("finalization deadline passed without the complete readiness set".into());
        }
        Ok(())
    }

    pub fn check_live(&self) -> Result<()> {
        match &self.stopped {
            Some(reason) => Err(not_permitted(format!("formation stopped: {reason}"))),
            None => Ok(()),
        }
    }

    fn own_formation_key(&self) -> Result<String> {
        Ok(encode_b64url(&self.signer()?.public_key()))
    }

    fn own_recipient_key(&self) -> Result<String> {
        Ok(encode_b64url(&x25519_public(&self.recipient_secret()?)))
    }

    /// One signed transfer sealed to `recipient_key`, as exact envelope bytes.
    /// The envelope ID comes from `rng`; the HPKE ephemeral key is drawn by
    /// hpke-rs itself (SDK-D20 §1).
    #[allow(clippy::too_many_arguments)]
    pub fn emit(&self, kind: &str, payload: Value, recipient: &str, recipient_key: &str, expires_at: u64, now: u64, rng: &mut dyn Rng) -> Result<(Value, Vec<u8>)> {
        let key = decode_b64url(recipient_key, 32)?;
        let body = json!({
            "type": "transfer",
            "formationProfile": PROFILE,
            "formationID": self.formation_id,
            "signerMemberID": self.member_id,
            "recipientMemberID": recipient,
            "recipientKeyDigest": envelope::recipient_key_digest(&key)?,
            "envelopeID": envelope::new_envelope_id(rng),
            "intendedManifestCommitment": self.intended()?,
            "issuedAt": now,
            "expiresAt": expires_at,
            "kind": kind,
            "payload": payload,
        });
        let record = self.signer()?.sign_record(body)?;
        let env = envelope::seal(&record, &key, &self.scope())?;
        Ok((record, canonical(&env)?))
    }
}

// MARK: Creator

pub struct NewCreator<'a> {
    pub origin: &'a str,
    pub own_label: &'a str,
    pub other_labels: &'a [String],
    pub authorization_key: Value,
    pub mls_signature_key: &'a [u8],
    pub formation_id: String,
    pub member_id: String,
    pub now: u64,
}

/// Freeze: fresh scope and keys, manifest M, generation-1 invitations and the
/// creator's own null-invitation binding, all at H = now.
pub fn create(c: NewCreator, rng: &mut dyn Rng) -> Result<FormationState> {
    check_human_window(c.now)?;
    check_label(c.own_label)?;
    c.other_labels.iter().try_for_each(|l| check_label(l))?;
    if !(1..=7).contains(&c.other_labels.len()) {
        return Err(invalid("a Circle has 2..8 members"));
    }
    check_authorization_key(&c.authorization_key)?;
    admit_ed25519_public(c.mls_signature_key)?;
    let h = c.now;
    let signer = FormationSigner::generate(rng)?;
    let recipient_secret = random_bytes::<32>(rng);
    let mut state = FormationState {
        role: Role::Creator,
        formation_id: c.formation_id,
        member_id: c.member_id,
        signing_seed: encode_b64url(&*signer.seed()),
        recipient_secret: encode_b64url(&recipient_secret),
        authorization_key: c.authorization_key,
        mls_signature_key: encode_b64url(c.mls_signature_key),
        manifest: None,
        intended: None,
        clock: h,
        stopped: None,
        slots: vec![],
        invitee: None,
        finalization: None,
        abort_outbound: vec![],
        abort_expires: 0,
        keys_erased: false,
        mls_erased: false,
        discarded: false,
        circle_id: None,
    };
    check_distinct_keys(&[&state.authorization_key["publicKey"], &json!(state.mls_signature_key), &json!(state.own_formation_key()?)])?;
    let own_slot = random_id(rng);
    let mut slots = vec![CreatorSlot {
        slot_id: own_slot.clone(),
        label: c.own_label.into(),
        own: true,
        invitation: None,
        session: None,
        binding: None,
        code_failures: 0,
    }];
    for label in c.other_labels {
        slots.push(CreatorSlot { slot_id: random_id(rng), label: label.clone(), own: false, invitation: None, session: None, binding: None, code_failures: 0 });
    }
    slots.sort_by(|a, b| a.slot_id.cmp(&b.slot_id));
    let manifest = json!({
        "formationProfile": PROFILE,
        "formationID": state.formation_id,
        "deliveryOrigin": c.origin,
        "membershipPolicy": "fixed",
        "creatorMemberID": state.member_id,
        "initiatorSlotID": own_slot,
        "initiatorFormationSigningKey": state.own_formation_key()?,
        "initiatorRecipientKey": state.own_recipient_key()?,
        "humanIssuedAt": h,
        "humanExpiresAt": h + HUMAN_WINDOW,
        "mlsVersion": 1,
        "cipherSuite": 1,
        "slots": slots.iter().map(|s| json!({"slotID": s.slot_id, "displayLabel": s.label})).collect::<Vec<_>>(),
    });
    check_manifest(&manifest)?;
    let intended = commit(INTENDED_MANIFEST, &manifest)?;
    state.manifest = Some(manifest);
    state.intended = Some(intended.clone());
    for slot in &mut slots {
        if slot.own {
            continue;
        }
        slot.invitation = Some(state.invitation(&slot.slot_id, 1, h, rng)?);
    }
    // Own slot: explicit null-invitation acceptance and attestation.
    let accept = signer.sign_record(state.accept_body(&own_slot, Value::Null, Value::Null, h)?)?;
    let attest = signer.sign_record(state.attest_body(&own_slot, &state.member_id, &accept, h)?)?;
    let own = slots.iter_mut().find(|s| s.own).expect("own slot");
    own.binding = Some(json!({"invitation": Value::Null, "acceptance": accept, "attestation": attest}));
    state.slots = slots;
    Ok(state)
}

impl FormationState {
    fn base(&self, kind: &str) -> Value {
        json!({
            "type": kind,
            "formationProfile": PROFILE,
            "formationID": self.formation_id,
            "signerMemberID": self.member_id,
        })
    }

    fn with(mut base: Value, extra: Value) -> Value {
        for (k, v) in extra.as_object().expect("object") {
            base[k] = v.clone();
        }
        base
    }

    fn invitation(&self, slot_id: &str, generation: u64, issued_at: u64, rng: &mut dyn Rng) -> Result<Value> {
        let h_end = self.h().expect("creator manifest") + HUMAN_WINDOW;
        let body = Self::with(
            self.base("invite"),
            json!({"intendedManifestCommitment": self.intended()?, "slotID": slot_id, "invitationID": random_id(rng),
                   "generation": generation, "issuedAt": issued_at, "expiresAt": h_end}),
        );
        self.signer()?.sign_record(body)
    }

    fn accept_body(&self, slot_id: &str, invitation_commitment: Value, transcript: Value, accepted_at: u64) -> Result<Value> {
        Ok(Self::with(
            self.base("accept"),
            json!({"intendedManifestCommitment": self.intended()?, "slotID": slot_id,
                   "invitationCommitment": invitation_commitment, "pairingTranscriptDigest": transcript,
                   "acceptedAt": accepted_at, "authorizationKey": self.authorization_key,
                   "mlsSignatureKey": self.mls_signature_key, "formationSigningKey": self.own_formation_key()?,
                   "recipientKey": self.own_recipient_key()?}),
        ))
    }

    fn attest_body(&self, slot_id: &str, member_id: &str, acceptance: &Value, bound_at: u64) -> Result<Value> {
        Ok(Self::with(
            self.base("attest"),
            json!({"intendedManifestCommitment": self.intended()?, "slotID": slot_id, "memberID": member_id,
                   "acceptanceCommitment": commit(ACCEPTANCE, acceptance)?, "boundAt": bound_at}),
        ))
    }

    fn creator_slot(&mut self, slot_id: &str) -> Result<&mut CreatorSlot> {
        self.slots.iter_mut().find(|s| s.slot_id == slot_id).ok_or_else(|| invalid("unknown slot"))
    }

    /// Creator: Q1 for one unbound slot. A live session is shown again
    /// unchanged; an expired or abandoned one is retired durably and the slot
    /// gets a fresh invitation generation and session (§3.5).
    pub fn pairing_qr(&mut self, slot_id: &str, now: u64, rng: &mut dyn Rng) -> Result<String> {
        self.open_session(slot_id, now, false, rng)
    }

    /// Q1 text of a pairing session in QR or code mode. A code always gets a
    /// fresh session (PC-1, PC-4), and a session never changes its mode
    /// (PC-13): switching retires the unpinned session of the other mode.
    pub(super) fn open_session(&mut self, slot_id: &str, now: u64, code: bool, rng: &mut dyn Rng) -> Result<String> {
        self.require_role(Role::Creator)?;
        let h_end = self.h().expect("creator manifest") + HUMAN_WINDOW;
        let me = self.clone();
        let slot = self.creator_slot(slot_id)?;
        if slot.own || slot.binding.is_some() {
            return Err(not_permitted("slot already bound"));
        }
        if let Some(session) = &slot.session {
            let live = !session.retired && now < q1_expires(&session.q1) && now - session.started_at < PAIR_WINDOW;
            if live && !code && !session.code {
                return qr::encode(&session.q1);
            }
            if live && session.q2.is_some() {
                return Err(not_permitted("a pairing is in progress for this slot"));
            }
        }
        if slot.session.is_some() {
            let generation = slot.invitation.as_ref().map(|i| i["body"]["generation"].as_u64().unwrap_or(0)).unwrap_or(0);
            if generation >= MAX_GENERATION {
                return Err(not_permitted("invitation generations exhausted for this slot"));
            }
            if now >= h_end {
                return Err(not_permitted("human formation window expired"));
            }
            slot.invitation = Some(me.invitation(slot_id, generation + 1, now, rng)?);
        }
        let invitation = slot.invitation.clone().expect("invitation");
        let (issued, expires) = (time_of(&invitation, "issuedAt"), time_of(&invitation, "expiresAt"));
        if now < issued || now >= expires || now >= h_end {
            return Err(not_permitted("invitation not usable now"));
        }
        let q1 = json!({
            "type": "pair-qr-init",
            "formationProfile": PROFILE,
            "formationID": me.formation_id,
            "sessionID": random_id(rng),
            "slotID": slot_id,
            "intendedManifestCommitment": me.intended()?,
            "invitationCommitment": commit(INVITATION, &invitation)?,
            "creatorMemberID": me.member_id,
            "formationSigningKey": me.own_formation_key()?,
            "recipientKey": me.own_recipient_key()?,
            "expiresAt": (now + PAIR_WINDOW).min(expires).min(h_end),
        });
        let text = qr::encode(&q1)?;
        slot.session = Some(CreatorSession {
            q1,
            started_at: now,
            q2: None,
            q: None,
            challenge: None,
            steps: vec![],
            outbound: vec![],
            retired: false,
            code,
        });
        Ok(text)
    }

    /// Creator: pins the directly scanned Q2 and sends the encrypted challenge.
    pub fn scan_response(&mut self, text: &str, now: u64, rng: &mut dyn Rng) -> Result<Output> {
        self.require_role(Role::Creator)?;
        let (kind, q2) = qr::decode(text)?;
        if kind != QrKind::Response {
            return Err(invalid("expected a pair-qr-response"));
        }
        self.pin_response(q2, None, now, rng)
    }

    /// Pins Q2, from a QR observation (`code_transcript` None) or a verified
    /// code run (the code transcript T), and sends the encrypted challenge.
    pub(super) fn pin_response(&mut self, q2: Value, code_transcript: Option<&str>, now: u64, rng: &mut dyn Rng) -> Result<Output> {
        self.require_role(Role::Creator)?;
        let manifest = self.manifest.clone().expect("creator manifest");
        let invitation_keys = self.bound_and_pinned_keys(&q2["sessionID"]);
        let me = self.clone();
        let slot = self
            .slots
            .iter_mut()
            .find(|s| {
                s.session.as_ref().is_some_and(|x| !x.retired && x.q1["sessionID"] == q2["sessionID"] && x.code == code_transcript.is_some())
            })
            .ok_or_else(|| not_permitted("no live pairing session for this QR"))?;
        let session = slot.session.as_mut().expect("session");
        if let Some(pinned) = &session.q2 {
            if *pinned == q2 && now < q1_expires(&session.q1) {
                // Same observation again: the exact prepared challenge.
                let outbound = session.outbound.iter().map(|e| e.as_bytes().to_vec()).collect();
                return Ok(Output { disposition: Disposition::Duplicate, outbound });
            }
            return Err(not_permitted("a different Q2 is already pinned for this session"));
        }
        session_fresh(&session.q1, session.started_at, now)?;
        let q1 = &session.q1;
        let same_scope = ["formationProfile", "formationID", "slotID"].iter().all(|f| q1[f] == q2[f]);
        if !same_scope || q2["q1Commitment"] != qr::q1_commitment(q1)? {
            return Err(formation_error("Q2 does not bind this Q1"));
        }
        let member = q2["memberID"].as_str().expect("checked");
        let (ids, signing, recipients) = invitation_keys;
        if member == me.member_id || ids.iter().any(|m| m == member) {
            return Err(formation_error("Q2 MemberID is not fresh in this formation"));
        }
        if signing.iter().any(|k| *k == q2["formationSigningKey"]) || recipients.iter().any(|k| *k == q2["recipientKey"]) {
            return Err(formation_error("Q2 reuses a key already pinned in this formation"));
        }
        let challenge = encode_b64url(&random_bytes::<32>(rng));
        let q = match code_transcript {
            None => qr::pair_commitment(q1, &q2)?,
            Some(t) => super::code::pair_code_commitment(q1, &q2, t)?,
        };
        let payload = json!({"qrCommitment": q, "challenge": challenge, "manifest": manifest,
                             "invitation": slot.invitation.clone().expect("invitation")});
        let (record, bytes) = me.emit("pair-challenge", payload, member, q2["recipientKey"].as_str().expect("checked"), q1_expires(q1), now, rng)?;
        session.q2 = Some(q2);
        session.q = Some(q);
        session.challenge = Some(challenge);
        session.steps = vec![record];
        session.outbound = vec![String::from_utf8(bytes.clone()).expect("JSON")];
        Ok(Output::accepted(vec![bytes]))
    }

    /// MemberIDs, signing keys (all three roles) and recipient keys already
    /// bound or pinned in other sessions of this formation.
    fn bound_and_pinned_keys(&self, except_session: &Value) -> (Vec<String>, Vec<Value>, Vec<Value>) {
        let mut ids = vec![];
        let mut signing = vec![];
        let mut recipients = vec![];
        for slot in &self.slots {
            if let Some(b) = &slot.binding {
                let a = &b["acceptance"]["body"];
                ids.push(a["signerMemberID"].as_str().unwrap_or_default().to_string());
                signing.extend([a["authorizationKey"]["publicKey"].clone(), a["mlsSignatureKey"].clone(), a["formationSigningKey"].clone()]);
                recipients.push(a["recipientKey"].clone());
            }
            if let (Some(s), None) = (&slot.session, &slot.binding) {
                if s.q1["sessionID"] != *except_session && !s.retired {
                    if let Some(q2) = &s.q2 {
                        ids.push(q2["memberID"].as_str().unwrap_or_default().to_string());
                        signing.push(q2["formationSigningKey"].clone());
                        recipients.push(q2["recipientKey"].clone());
                    }
                }
            }
        }
        (ids, signing, recipients)
    }

    fn require_role(&self, role: Role) -> Result<()> {
        if self.role != role {
            return Err(not_permitted("operation is for the other formation role"));
        }
        Ok(())
    }

    /// The bound roster object B once every slot is bound (G01 input).
    pub fn bound_roster(&self) -> Option<Value> {
        if self.role != Role::Creator || self.slots.iter().any(|s| s.binding.is_none()) {
            return None;
        }
        let bindings: Vec<Value> = self.slots.iter().map(|s| s.binding.clone().expect("bound")).collect();
        Some(json!({"intendedManifestCommitment": self.intended, "bindings": bindings}))
    }

    pub fn bound_roster_commitment(&self) -> Result<Option<String>> {
        self.bound_roster().map(|b| commit(BOUND_ROSTER, &b)).transpose()
    }
}

/// Q1.expiresAt.
fn q1_expires(q1: &Value) -> u64 {
    q1["expiresAt"].as_u64().unwrap_or(0)
}

/// Direct-session freshness at every admission and emission: before the
/// Q1 cutoff and within 1800 seconds of local session entry.
fn session_fresh(q1: &Value, started_at: u64, now: u64) -> Result<()> {
    if now >= q1_expires(q1) || now.saturating_sub(started_at) >= PAIR_WINDOW {
        return Err(not_permitted("pairing session expired"));
    }
    Ok(())
}

/// Every key in `keys` pairwise distinct.
fn check_distinct_keys(keys: &[&Value]) -> Result<()> {
    for (i, a) in keys.iter().enumerate() {
        if keys[i + 1..].contains(a) {
            return Err(formation_error("signing keys must be distinct across members and roles"));
        }
    }
    Ok(())
}

// MARK: Invitee

pub struct NewInvitee<'a> {
    pub q1_text: &'a str,
    pub authorization_key: Value,
    pub mls_signature_key: &'a [u8],
    pub member_id: String,
    pub now: u64,
}

/// Invitee: admits a directly scanned Q1, generates fresh per-attempt keys and
/// returns the state plus the Q2 text to show back to the creator.
pub fn scan_invitation(n: NewInvitee, rng: &mut dyn Rng) -> Result<(FormationState, String)> {
    let (kind, q1) = qr::decode(n.q1_text)?;
    if kind != QrKind::Init {
        return Err(invalid("expected a pair-qr-init"));
    }
    let (state, q2) = enter_invitation(n, q1, None, rng)?;
    Ok((state, qr::encode(&q2)?))
}

/// Invitee: admits Q1, from a QR observation (`code_transcript` None) or a
/// verified code run (the code transcript T), and returns the state and Q2.
pub(super) fn enter_invitation(n: NewInvitee, q1: Value, code_transcript: Option<&str>, rng: &mut dyn Rng) -> Result<(FormationState, Value)> {
    if n.now >= q1_expires(&q1) {
        return Err(not_permitted("pairing QR expired"));
    }
    check_authorization_key(&n.authorization_key)?;
    admit_ed25519_public(n.mls_signature_key)?;
    let signer = FormationSigner::generate(rng)?;
    let recipient_secret = random_bytes::<32>(rng);
    let mut state = FormationState {
        role: Role::Invitee,
        formation_id: q1["formationID"].as_str().expect("checked").into(),
        member_id: n.member_id,
        signing_seed: encode_b64url(&*signer.seed()),
        recipient_secret: encode_b64url(&recipient_secret),
        authorization_key: n.authorization_key,
        mls_signature_key: encode_b64url(n.mls_signature_key),
        manifest: None,
        intended: None,
        clock: n.now,
        stopped: None,
        slots: vec![],
        invitee: None,
        finalization: None,
        abort_outbound: vec![],
        abort_expires: 0,
        keys_erased: false,
        mls_erased: false,
        discarded: false,
        circle_id: None,
    };
    if state.member_id == q1["creatorMemberID"] {
        return Err(formation_error("MemberID collision with the creator"));
    }
    let own_formation_key = json!(state.own_formation_key()?);
    check_distinct_keys(&[&state.authorization_key["publicKey"], &json!(state.mls_signature_key), &own_formation_key, &q1["formationSigningKey"]])?;
    if q1["recipientKey"] == json!(state.own_recipient_key()?) {
        return Err(formation_error("recipient key collision"));
    }
    let credential = qr::credential_commitment(
        &state.member_id,
        &state.authorization_key,
        &state.mls_signature_key,
        own_formation_key.as_str().expect("string"),
        &state.own_recipient_key()?,
    )?;
    let q2 = json!({
        "type": "pair-qr-response",
        "formationProfile": PROFILE,
        "formationID": q1["formationID"],
        "sessionID": q1["sessionID"],
        "slotID": q1["slotID"],
        "q1Commitment": qr::q1_commitment(&q1)?,
        "memberID": state.member_id,
        "formationSigningKey": own_formation_key,
        "recipientKey": state.own_recipient_key()?,
        "credentialCommitment": credential,
    });
    let q = match code_transcript {
        None => qr::pair_commitment(&q1, &q2)?,
        Some(t) => super::code::pair_code_commitment(&q1, &q2, t)?,
    };
    state.invitee = Some(InviteeSession {
        q1,
        q2: q2.clone(),
        q,
        entered_at: n.now,
        invitation: None,
        challenge: None,
        steps: vec![],
        acceptance: None,
        attestation: None,
        outbound: vec![],
    });
    Ok((state, q2))
}

impl FormationState {
    fn session(&self) -> Result<&InviteeSession> {
        self.invitee.as_ref().ok_or_else(|| not_permitted("no invitee session"))
    }

    /// Invitee: explicit human consent after a verified step 3. Signs and
    /// sends the acceptance (step 4).
    pub fn consent(&mut self, now: u64, rng: &mut dyn Rng) -> Result<Output> {
        self.require_role(Role::Invitee)?;
        let s = self.session()?.clone();
        if s.steps.len() != 3 || s.acceptance.is_some() {
            return Err(not_permitted("consent requires a completed challenge exchange"));
        }
        session_fresh(&s.q1, s.entered_at, now)?;
        let invitation = s.invitation.clone().expect("admitted with step 1");
        let h = self.h().expect("manifest admitted");
        if now < time_of(&invitation, "issuedAt") || now < h || now >= time_of(&invitation, "expiresAt") {
            return Err(not_permitted("invitation not usable now"));
        }
        let transcript = qr::pairing_transcript_digest(&s.q, &s.steps[0], &s.steps[1], &s.steps[2])?;
        let slot = s.q1["slotID"].as_str().expect("checked");
        let body = self.accept_body(slot, json!(commit(INVITATION, &invitation)?), json!(transcript), now)?;
        let acceptance = self.signer()?.sign_record(body)?;
        let (_, bytes) = self.emit(
            "acceptance",
            acceptance.clone(),
            s.q1["creatorMemberID"].as_str().expect("checked"),
            s.q1["recipientKey"].as_str().expect("checked"),
            q1_expires(&s.q1),
            now,
            rng,
        )?;
        let session = self.invitee.as_mut().expect("session");
        session.acceptance = Some(acceptance);
        session.outbound = vec![String::from_utf8(bytes.clone()).expect("JSON")];
        Ok(Output::accepted(vec![bytes]))
    }

    /// Exact prepared outbound envelopes that may still be retransmitted.
    pub fn retransmittable(&self, now: u64) -> Vec<Vec<u8>> {
        if self.stopped.is_some() {
            // Only the already prepared advisory stops, until their expiry.
            if now < self.abort_expires {
                return self.abort_outbound.iter().map(|e| e.as_bytes().to_vec()).collect();
            }
            return vec![];
        }
        let mut out = vec![];
        if let Some(s) = &self.invitee {
            if now < q1_expires(&s.q1) && s.attestation.is_none() {
                out.extend(s.outbound.iter().map(|e| e.as_bytes().to_vec()));
            }
        }
        for slot in &self.slots {
            if let Some(s) = &slot.session {
                if !s.retired && now < q1_expires(&s.q1) {
                    out.extend(s.outbound.iter().map(|e| e.as_bytes().to_vec()));
                }
            }
        }
        if let Some(f) = &self.finalization {
            if now < f.e() {
                out.extend(f.outbound.iter().map(|e| e.as_bytes().to_vec()));
            }
        }
        out
    }
}

// MARK: Inbound transfers

/// Decrypts and authenticates one envelope for this attempt, applies the
/// replay rules of §5.3.1 and, for a new input, the phase transition.
/// Returns the output and, for a newly admitted input, the replay fact.
#[allow(clippy::too_many_arguments)]
pub fn receive(
    state: &mut FormationState,
    bytes: &[u8],
    now: u64,
    seen: &SeenLookup,
    semantic_seen: &dyn Fn(&str) -> Result<bool>,
    admitted: u64,
    engine: &mut dyn Engine,
    rng: &mut dyn Rng,
) -> Result<(Output, Option<InputFact>)> {
    let secret = state.recipient_secret()?;
    let record = envelope::open(bytes, &state.scope(), &Recipient { member_id: &state.member_id, private_key: &secret })?;
    let body = record["body"].clone();
    let signer = body["signerMemberID"].as_str().expect("checked").to_string();
    let kind = body["kind"].as_str().expect("checked").to_string();
    let finalization = STATE_KINDS.contains(&kind.as_str());
    // Pairing kinds: the pinned direct counterpart. Finalization kinds: the
    // manifest creator key or a member key from the verified B. Advisory
    // stops: an admitted bound member only (§5.2.1).
    let pairing = if finalization {
        let key = if kind == "abort" { state.abort_signer(&signer)? } else { state.finalization_signer(&kind, &signer)? };
        super::keys::verify_record(&record, &decode_b64url(&key, 32)?)?;
        None
    } else {
        let (key, q1, started_at) = state.expected_signer(&signer)?;
        super::keys::verify_record(&record, &decode_b64url(&key, 32)?)?;
        Some((q1, started_at))
    };

    // Replay custody: exact duplicate, authenticated conflict, or new.
    let envelope_id = body["envelopeID"].as_str().expect("checked").to_string();
    let digest = super::commitment::digest(bytes);
    if let Some((stored, response, expires)) = seen(&envelope_id)? {
        if stored != digest {
            state.stopped = Some(format!("conflict: envelope {envelope_id} reused with different bytes"));
            return Ok((Output { disposition: Disposition::Conflict, outbound: vec![] }, None));
        }
        let cached: Vec<String> = serde_json::from_str(&response).map_err(|e| EngineError::Storage(e.to_string()))?;
        let outbound = if now < expires && state.stopped.is_none() { cached.into_iter().map(String::into_bytes).collect() } else { vec![] };
        return Ok((Output { disposition: Disposition::Duplicate, outbound }, None));
    }
    state.check_live()?;
    let semantic_key = match &pairing {
        Some((q1, _)) => format!("pair/{}/{}/{}", q1["sessionID"].as_str().unwrap_or_default(), kind, signer),
        // Finalization semantics (one offer, one ready per member, one
        // group) are enforced on the state itself.
        None => format!("final/{kind}/{signer}/{envelope_id}"),
    };
    if semantic_seen(&semantic_key)? {
        return Err(not_permitted("a different envelope for this step was already admitted"));
    }
    if admitted >= MAX_ADMITTED_ENVELOPES {
        return Err(not_permitted("admitted envelope budget exhausted"));
    }

    let Some((q1, started_at)) = pairing else {
        let step = state.on_finalization(&record, now, engine, rng)?;
        let (disposition, outbound) = match step {
            Step::Out(out) => (Disposition::Accepted, out),
            Step::Same => (Disposition::Duplicate, vec![]),
            Step::Conflict(reason) => {
                state.stopped = Some(format!("conflict: {reason}"));
                return Ok((Output { disposition: Disposition::Conflict, outbound: vec![] }, None));
            }
        };
        let fact = InputFact {
            envelope_id,
            digest,
            semantic_key,
            response: outbound.iter().map(|b| String::from_utf8(b.clone()).expect("JSON")).collect(),
            response_expires: body["expiresAt"].as_u64().expect("checked"),
        };
        return Ok((Output { disposition, outbound }, Some(fact)));
    };

    // Fresh direct transfer time (§3.2.1).
    session_fresh(&q1, started_at, now)?;
    let issued = body["issuedAt"].as_u64().expect("checked");
    if body["expiresAt"] != q1["expiresAt"] || issued > now || body["intendedManifestCommitment"] != q1["intendedManifestCommitment"] {
        return Err(not_permitted("transfer time or scope not admitted"));
    }

    let outbound = match (state.role, kind.as_str()) {
        (Role::Creator, "pair-response") => state.creator_on_response(&record, now, rng)?,
        (Role::Creator, "acceptance") => state.creator_on_acceptance(&record, now, rng)?,
        (Role::Invitee, "pair-challenge") => state.invitee_on_challenge(&record, now, rng)?,
        (Role::Invitee, "pair-confirm") => state.invitee_on_confirm(&record)?,
        (Role::Invitee, "attestation") => state.invitee_on_attestation(&record)?,
        _ => return Err(not_permitted(format!("transfer kind {kind} not expected now"))),
    };
    let fact = InputFact {
        envelope_id,
        digest,
        semantic_key,
        response: outbound.iter().map(|b| String::from_utf8(b.clone()).expect("JSON")).collect(),
        response_expires: q1_expires(&q1),
    };
    Ok((Output::accepted(outbound), Some(fact)))
}

/// Transfer kinds authorized by the formation state rather than a live
/// pairing session (§5.2, §5.2.1).
const STATE_KINDS: [&str; 5] = ["finalization-start", "keypackage-offer", "initial-group", "readiness", "abort"];

impl FormationState {
    /// (pinned formation key, Q1, local session start) of an authorized
    /// direct counterpart. Unknown signers are rejected without allocation.
    fn expected_signer(&self, signer: &str) -> Result<(String, Value, u64)> {
        match self.role {
            Role::Invitee => {
                let s = self.session()?;
                if s.q1["creatorMemberID"] != signer {
                    return Err(formation_error("transfer signer is not the pinned creator"));
                }
                Ok((s.q1["formationSigningKey"].as_str().expect("checked").into(), s.q1.clone(), s.entered_at))
            }
            Role::Creator => {
                let session = self
                    .slots
                    .iter()
                    .filter_map(|slot| slot.session.as_ref())
                    .find(|s| !s.retired && s.q2.as_ref().is_some_and(|q2| q2["memberID"] == signer))
                    .ok_or_else(|| formation_error("transfer signer is not a pinned pairing counterpart"))?;
                let q2 = session.q2.as_ref().expect("pinned");
                Ok((q2["formationSigningKey"].as_str().expect("checked").into(), session.q1.clone(), session.started_at))
            }
        }
    }

    fn creator_session_of(&mut self, signer: &str) -> Result<&mut CreatorSlot> {
        self.slots
            .iter_mut()
            .find(|slot| slot.session.as_ref().is_some_and(|s| !s.retired && s.q2.as_ref().is_some_and(|q2| q2["memberID"] == signer)))
            .ok_or_else(|| formation_error("unknown pairing counterpart"))
    }

    /// Step 2 → step 3: verify challenge link and echo, send the confirmation.
    fn creator_on_response(&mut self, record: &Value, now: u64, rng: &mut dyn Rng) -> Result<Vec<Vec<u8>>> {
        let body = &record["body"];
        let me = self.clone();
        let slot = self.creator_session_of(body["signerMemberID"].as_str().expect("checked"))?;
        let s = slot.session.as_mut().expect("session");
        if s.steps.len() != 1 {
            return Err(not_permitted("pair-response not expected now"));
        }
        let p = &body["payload"];
        decode_b64url(p["challenge"].as_str().ok_or_else(|| invalid("challenge"))?, 32)?;
        decode_b64url(p["echo"].as_str().ok_or_else(|| invalid("echo"))?, 32)?;
        if p["qrCommitment"] != json!(s.q) || p["challengeCommitment"] != commit(TRANSFER, &s.steps[0])? || p["echo"] != json!(s.challenge) {
            return Err(formation_error("pair-response does not answer this challenge"));
        }
        let q2 = s.q2.clone().expect("pinned");
        let payload = json!({"qrCommitment": s.q, "responseCommitment": commit(TRANSFER, record)?, "echo": p["challenge"]});
        let (confirm, bytes) = me.emit("pair-confirm", payload, q2["memberID"].as_str().expect("checked"), q2["recipientKey"].as_str().expect("checked"), q1_expires(&s.q1), now, rng)?;
        s.steps.push(record.clone());
        s.steps.push(confirm);
        s.outbound = vec![String::from_utf8(bytes.clone()).expect("JSON")];
        Ok(vec![bytes])
    }

    /// Step 4 → step 5: verify the acceptance against Q2, the transcript and
    /// all uniqueness rules, bind the slot atomically and send the attestation.
    fn creator_on_acceptance(&mut self, record: &Value, now: u64, rng: &mut dyn Rng) -> Result<Vec<Vec<u8>>> {
        let body = &record["body"];
        let signer = body["signerMemberID"].as_str().expect("checked").to_string();
        let me = self.clone();
        let h = me.h().expect("creator manifest");
        let slot_index = self
            .slots
            .iter()
            .position(|slot| slot.session.as_ref().is_some_and(|s| !s.retired && s.q2.as_ref().is_some_and(|q2| q2["memberID"] == signer)))
            .ok_or_else(|| formation_error("unknown pairing counterpart"))?;
        let slot = &self.slots[slot_index];
        let s = slot.session.clone().expect("session");
        if s.steps.len() != 3 || slot.binding.is_some() {
            return Err(not_permitted("acceptance not expected now"));
        }
        let q2 = s.q2.clone().expect("pinned");
        let q2 = &q2;
        let accept = &body["payload"];
        verify_signed(accept, "accept", &me.formation_id, &signer, &key_bytes(q2, "formationSigningKey")?)?;
        let a = &accept["body"];
        let invitation = slot.invitation.clone().expect("invitation");
        let transcript = qr::pairing_transcript_digest(s.q.as_deref().expect("q"), &s.steps[0], &s.steps[1], &s.steps[2])?;
        let credential = qr::credential_commitment(
            &signer,
            &a["authorizationKey"],
            a["mlsSignatureKey"].as_str().expect("checked"),
            a["formationSigningKey"].as_str().expect("checked"),
            a["recipientKey"].as_str().expect("checked"),
        )?;
        let consistent = a["intendedManifestCommitment"] == me.intended()?
            && a["slotID"] == slot.slot_id
            && a["invitationCommitment"] == commit(INVITATION, &invitation)?
            && a["pairingTranscriptDigest"] == transcript
            && a["formationSigningKey"] == q2["formationSigningKey"]
            && a["recipientKey"] == q2["recipientKey"]
            && q2["credentialCommitment"] == credential;
        if !consistent {
            return Err(formation_error("acceptance does not match the pinned pairing"));
        }
        let accepted_at = time_of(accept, "acceptedAt");
        let cutoff = q1_expires(&s.q1);
        if accepted_at < time_of(&invitation, "issuedAt") || accepted_at < h || accepted_at > time_of(record, "issuedAt") || accepted_at > now || now >= cutoff {
            return Err(not_permitted("acceptance time not admitted"));
        }
        // Uniqueness across the complete bound roster (§2.3).
        let (ids, mut signing, recipients) = me.bound_and_pinned_keys(&s.q1["sessionID"]);
        if ids.contains(&signer) || recipients.contains(&a["recipientKey"]) {
            return Err(formation_error("member or recipient key already bound"));
        }
        signing.extend([a["authorizationKey"]["publicKey"].clone(), a["mlsSignatureKey"].clone(), a["formationSigningKey"].clone()]);
        check_distinct_keys(&signing.iter().collect::<Vec<_>>())?;

        let attest = me.signer()?.sign_record(me.attest_body(&slot.slot_id, &signer, accept, now)?)?;
        let (_, bytes) = me.emit("attestation", attest.clone(), &signer, q2["recipientKey"].as_str().expect("checked"), cutoff, now, rng)?;
        let slot = &mut self.slots[slot_index];
        slot.binding = Some(json!({"invitation": invitation, "acceptance": accept, "attestation": attest}));
        let s = slot.session.as_mut().expect("session");
        s.outbound = vec![String::from_utf8(bytes.clone()).expect("JSON")];
        Ok(vec![bytes])
    }

    /// Step 1 → step 2: admit M and the signed invitation for the own slot,
    /// then answer with an encrypted fresh challenge.
    fn invitee_on_challenge(&mut self, record: &Value, now: u64, rng: &mut dyn Rng) -> Result<Vec<Vec<u8>>> {
        let s = self.session()?.clone();
        if !s.steps.is_empty() {
            return Err(not_permitted("pair-challenge not expected now"));
        }
        let body = &record["body"];
        let p = &body["payload"];
        decode_b64url(p["challenge"].as_str().ok_or_else(|| invalid("challenge"))?, 32)?;
        if p["qrCommitment"] != s.q {
            return Err(formation_error("challenge is not for this QR pair"));
        }
        let m = &p["manifest"];
        check_manifest(m)?;
        let q1 = &s.q1;
        let pinned = commit(INTENDED_MANIFEST, m)? == q1["intendedManifestCommitment"]
            && m["formationID"] == self.formation_id
            && m["creatorMemberID"] == q1["creatorMemberID"]
            && m["initiatorFormationSigningKey"] == q1["formationSigningKey"]
            && m["initiatorRecipientKey"] == q1["recipientKey"]
            && m["initiatorSlotID"] != q1["slotID"]
            && m["slots"].as_array().expect("checked").iter().any(|x| x["slotID"] == q1["slotID"]);
        if !pinned {
            return Err(formation_error("manifest does not match the scanned QR"));
        }
        let h = m["humanIssuedAt"].as_u64().expect("checked");
        let h_end = h + HUMAN_WINDOW;
        let inv = &p["invitation"];
        verify_signed(inv, "invite", &self.formation_id, q1["creatorMemberID"].as_str().expect("checked"), &key_bytes(q1, "formationSigningKey")?)?;
        let ib = &inv["body"];
        let (issued, expires) = (time_of(inv, "issuedAt"), time_of(inv, "expiresAt"));
        let invitation_ok = ib["intendedManifestCommitment"] == q1["intendedManifestCommitment"]
            && ib["slotID"] == q1["slotID"]
            && commit(INVITATION, inv)? == q1["invitationCommitment"]
            && h <= issued
            && issued < expires
            && expires <= h_end
            && issued <= now
            && now < expires
            && q1_expires(q1) <= expires
            && q1_expires(q1) <= h_end
            && issued <= time_of(record, "issuedAt")
            && h <= time_of(record, "issuedAt");
        if !invitation_ok {
            return Err(formation_error("invitation or its times not admitted"));
        }
        let challenge = encode_b64url(&random_bytes::<32>(rng));
        self.manifest = Some(m.clone());
        self.intended = Some(q1["intendedManifestCommitment"].as_str().expect("checked").into());
        let payload = json!({"qrCommitment": s.q, "challengeCommitment": commit(TRANSFER, record)?, "echo": p["challenge"], "challenge": challenge});
        let (response, bytes) = self.emit("pair-response", payload, q1["creatorMemberID"].as_str().expect("checked"), q1["recipientKey"].as_str().expect("checked"), q1_expires(q1), now, rng)?;
        let session = self.invitee.as_mut().expect("session");
        session.invitation = Some(inv.clone());
        session.challenge = Some(challenge);
        session.steps = vec![record.clone(), response];
        session.outbound = vec![String::from_utf8(bytes.clone()).expect("JSON")];
        Ok(vec![bytes])
    }

    /// Step 3: verify the response link and the echo of our challenge.
    fn invitee_on_confirm(&mut self, record: &Value) -> Result<Vec<Vec<u8>>> {
        let s = self.session()?.clone();
        if s.steps.len() != 2 {
            return Err(not_permitted("pair-confirm not expected now"));
        }
        let p = &record["body"]["payload"];
        decode_b64url(p["echo"].as_str().ok_or_else(|| invalid("echo"))?, 32)?;
        if p["qrCommitment"] != s.q || p["responseCommitment"] != commit(TRANSFER, &s.steps[1])? || p["echo"] != json!(s.challenge) {
            return Err(formation_error("pair-confirm does not answer this response"));
        }
        self.invitee.as_mut().expect("session").steps.push(record.clone());
        Ok(vec![])
    }

    /// Step 5: the creator's attestation of our exact acceptance.
    fn invitee_on_attestation(&mut self, record: &Value) -> Result<Vec<Vec<u8>>> {
        let s = self.session()?.clone();
        let acceptance = s.acceptance.as_ref().ok_or_else(|| not_permitted("attestation before acceptance"))?;
        if s.attestation.is_some() {
            return Err(not_permitted("already attested"));
        }
        let att = &record["body"]["payload"];
        verify_signed(att, "attest", &self.formation_id, s.q1["creatorMemberID"].as_str().expect("checked"), &key_bytes(&s.q1, "formationSigningKey")?)?;
        let b = &att["body"];
        let bound_at = time_of(att, "boundAt");
        let ok = b["intendedManifestCommitment"] == s.q1["intendedManifestCommitment"]
            && b["slotID"] == s.q1["slotID"]
            && b["memberID"] == self.member_id
            && b["acceptanceCommitment"] == commit(ACCEPTANCE, acceptance)?
            && bound_at >= time_of(acceptance, "acceptedAt")
            && bound_at < q1_expires(&s.q1)
            && bound_at <= time_of(record, "issuedAt");
        if !ok {
            return Err(formation_error("attestation does not bind our acceptance"));
        }
        self.invitee.as_mut().expect("session").attestation = Some(att.clone());
        Ok(vec![])
    }
}

/// Parses envelope bytes just far enough to read the routing hint.
pub fn recipient_hint(bytes: &[u8]) -> Result<String> {
    let env = parse_exact(bytes, envelope::MAX_ENVELOPE_BYTES)?;
    let hint = env.get("recipientKeyDigest").and_then(Value::as_str).ok_or_else(|| invalid("envelope routing hint"))?;
    decode_b64url(hint, 32)?;
    Ok(hint.to_string())
}
