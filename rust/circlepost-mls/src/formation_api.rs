//! UniFFI API of the CP-FP-001 formation state machine (pairing, binding,
//! finalization to G03)
//! (SDK-D02). Every call is one IMMEDIATE SQLite transaction on the same
//! database as the MLS facade: state, replay facts and prepared outbound
//! envelopes are durable before any output is returned to the app.
//!
//! The app shows and scans QR texts, gets human consent, and carries the
//! opaque envelope bytes between devices. It never handles formation keys.

use serde_json::{json, Value};

use crate::circle::{insert_forming, new_mls_identity};
use crate::error::{CircleMlsError, Result};
use crate::formation::finalize::{members, Engine};
use crate::formation::delivery::{self as provider, Observation, Op};
use crate::formation::stop::Discard;
use crate::formation::pairing::{self, Disposition, FormationState, NewCreator, NewInvitee, Output, Role};
use crate::formation::records::HUMAN_WINDOW;
use crate::formation::keys::random_bytes;
use crate::profile::{check_origin, encode_b64url};
use crate::store;
use crate::types::RosterEntry;
use circlepost_core::engine::{FormationResult as CoreFormationResult, Result as CoreResult, RosterEntry as CoreRosterEntry};
use crate::CircleMls;
use circlepost_core::rng::OsRng;

/// Engine operations on the attempt's membership (keyed by FormationID, the
/// MLS group_id) inside the caller's transaction.
struct TxEngine<'a> {
    tx: &'a rusqlite::Transaction<'a>,
    formation_id: String,
}

impl Engine for TxEngine<'_> {
    fn key_package(&mut self, not_before: u64, not_after: u64) -> CoreResult<Vec<u8>> {
        Ok(CircleMls::create_key_package_tx(self.tx, &self.formation_id, not_before, not_after)?)
    }
    fn check_key_package(&mut self, key_package: &[u8], member_id: &str, signature_key: &[u8], max_not_after: u64) -> CoreResult<()> {
        Ok(CircleMls::check_key_package_tx(self.tx, &self.formation_id, key_package, member_id, signature_key, max_not_after)?)
    }
    fn create_group(&mut self, roster: Vec<CoreRosterEntry>, key_packages: Vec<Vec<u8>>, max_not_after: u64) -> CoreResult<CoreFormationResult> {
        let roster = roster.into_iter().map(RosterEntry::from).collect();
        Ok(CircleMls::create_group_tx(self.tx, &self.formation_id, roster, key_packages, Some(max_not_after))?.into())
    }
    fn join_group(&mut self, roster: Vec<CoreRosterEntry>, welcome: Vec<u8>) -> CoreResult<CoreFormationResult> {
        let roster = roster.into_iter().map(RosterEntry::from).collect();
        Ok(CircleMls::join_group_tx(self.tx, &self.formation_id, roster, welcome)?.into())
    }
    fn exporter(&mut self, context: &[u8]) -> CoreResult<Vec<u8>> {
        Ok(CircleMls::readiness_exporter_tx(self.tx, &self.formation_id, context.to_vec())?)
    }
}

/// The member's CirclePost HTTP authorization key, bound in its acceptance.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AuthorizationPublicKey {
    /// Canonical base64url KeyID (16 octets).
    pub key_id: String,
    /// Raw Ed25519 public key (32 octets).
    pub public_key: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum FormationRole {
    Creator,
    Invitee,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum FormationStage {
    /// Creator: at least one slot is not bound yet.
    Pairing,
    /// Creator: every slot is bound; the bound roster B is fixed (G01 input).
    AllBound,
    /// Invitee: Q2 shown, waiting for the encrypted challenge.
    AwaitingChallenge,
    /// Invitee: response sent, waiting for the confirmation.
    AwaitingConfirm,
    /// Invitee: pairing verified; waiting for the person's explicit consent.
    AwaitingConsent,
    /// Invitee: acceptance sent, waiting for the creator's attestation.
    AwaitingAttestation,
    /// Invitee: own slot attested (provisional until the full bound roster).
    Bound,
    /// Creator: FStart sent; collecting one KeyPackage offer per noncreator.
    Finalizing,
    /// Invitee: B and FStart verified, own offer sent; waiting for the group.
    OfferSent,
    /// The one initial group is established at epoch 1 and C/R are fixed;
    /// collecting verified readiness statements.
    GroupEstablished,
    /// G03: a verified ready statement from every member for one context.
    /// Application records stay blocked until CirclePost activation.
    ReadinessComplete,
    /// CirclePost activation recorded for exactly this roster commitment.
    Activated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SlotState {
    /// Creator view: no live pairing session.
    Open,
    /// Creator view: a pairing session is live.
    Pairing,
    Bound,
    /// Invitee view of another person's slot: not known to this device.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FormationSlot {
    pub slot_id: String,
    /// Committed display label: show with spoofing and bidi care.
    pub display_label: String,
    pub own: bool,
    pub creator: bool,
    pub state: SlotState,
    pub member_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FormationStatus {
    pub formation_id: String,
    /// The provider-assigned CircleID, pinned from the first validated
    /// CircleStatus for this formation (CP-FP-001 §6.4); None before. Every
    /// ordinary operation addresses the Circle by this value.
    pub circle_id: Option<String>,
    pub member_id: String,
    pub role: FormationRole,
    pub stage: FormationStage,
    /// Sticky local stop or conflict halt.
    pub stopped: Option<String>,
    /// Known once the manifest is admitted.
    pub delivery_origin: Option<String>,
    pub human_expires_at: Option<u64>,
    pub slots: Vec<FormationSlot>,
    /// B, once every slot is bound (creator) or admitted with FStart.
    pub bound_roster_commitment: Option<String>,
    /// F, once FStart is fixed.
    pub finalization_issued_at: Option<u64>,
    /// E = F + 86400: deadline for the complete readiness set.
    pub finalization_expires_at: Option<u64>,
    /// C, once the initial group is established.
    pub formation_context_commitment: Option<String>,
    /// R, once the initial group is established.
    pub roster_commitment: Option<String>,
    /// Verified ready statements held (own included).
    pub readiness_count: u32,
    pub member_count: u32,
    /// CirclePost provider custody, once finalization has started.
    pub delivery: Option<DeliveryProgress>,
    /// Temporary formation keys and caches are erased (§5.5).
    pub keys_erased: bool,
    /// The unfinished MLS state of this attempt is discarded (§5.5).
    pub mls_state_erased: bool,
}

/// Validated provider observation (CP-FP-001 §5.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DeliveryObservation {
    Unknown,
    Pending,
    /// `409 formation_already_active` to an abort: not a full active status.
    ActiveReported,
    Active,
    Aborted,
    Expired,
    /// A first provision answered `410 formation_expired`: remote history unknown.
    ExpiredHistoryUnknown,
    /// Closed after activation.
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DeliveryProgress {
    pub observation: DeliveryObservation,
    /// Pre-E attempts used of 64.
    pub attempts_used: u32,
    /// No request before this time.
    pub next_attempt_at: u64,
    /// Automatic scheduling is paused until an explicit resume.
    pub paused: Option<String>,
    pub readiness_exposed: bool,
    pub provision_exposed: bool,
    pub confirmation_exposed: bool,
    pub abort_exposed: bool,
    pub abort_requested: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DeliveryOperation {
    /// `PUT /v1/formations/{formationID}` (creator).
    Provision,
    /// `POST /v1/formations/{formationID}/activation`.
    Activate,
    /// `POST /v1/formations/{formationID}/formation-abort`.
    Abort,
}

/// One exact provider request to `/v1/formations/{formation_id}...`. Send
/// `body` unchanged, signed by the initial authorization key `key_id` of
/// `member_id` with a fresh HTTP signature over the formation scope {origin,
/// formationID, memberID, keyID}, and report the result with the same
/// `dispatch`. No CircleID is sent: the provider assigns it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DeliveryRequest {
    pub dispatch: u64,
    pub operation: DeliveryOperation,
    pub formation_id: String,
    pub member_id: String,
    pub key_id: String,
    /// Exact JCS request body.
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DeliveryStep {
    Send { request: DeliveryRequest },
    /// Nothing before this trusted time (backoff or Retry-After).
    Wait { not_before: u64 },
    /// Nothing to send automatically; the reason is for the UI.
    Idle { reason: String },
}

/// A CircleStatus decoded by the validating CirclePost client.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DeliveryCircleStatus {
    /// The provider-assigned CircleID. Pinned from the first validated
    /// status; a different value later halts the attempt (sticky conflict).
    pub circle_id: String,
    pub formation_id: String,
    /// Canonical base64url of the 32-octet roster commitment.
    pub roster_commitment: String,
    pub roster_size: u64,
    pub confirmations_received: u64,
    pub expires_at: u64,
    /// `pending`, `active` or `closed`.
    pub state: String,
    /// `pending`, `activated`, `aborted` or `expired`.
    pub formation_outcome: String,
}

/// The correlated result of one dispatched request.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DeliveryOutcome {
    /// A contract-validated CircleStatus success.
    Status { http_status: u16, status: DeliveryCircleStatus },
    /// A contract-validated CirclePost Problem.
    Problem { http_status: u16, code: String, retry_after: Option<u64> },
    /// Timeout, transport failure, untrusted or inconsistent response: the
    /// provider outcome is unknown.
    Unknown { reason: String },
}

fn observation(o: Observation) -> DeliveryObservation {
    match o {
        Observation::Unknown => DeliveryObservation::Unknown,
        Observation::Pending => DeliveryObservation::Pending,
        Observation::ActiveReported => DeliveryObservation::ActiveReported,
        Observation::Active => DeliveryObservation::Active,
        Observation::Aborted => DeliveryObservation::Aborted,
        Observation::Expired => DeliveryObservation::Expired,
        Observation::ExpiredHistoryUnknown => DeliveryObservation::ExpiredHistoryUnknown,
        Observation::Closed => DeliveryObservation::Closed,
    }
}

/// What the app needs to activate the formed Circle at the CirclePost provider
/// (available after G03).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FormationActivation {
    pub formation_id: String,
    pub delivery_origin: String,
    pub roster_commitment: String,
    pub formation_context_commitment: String,
    /// F.
    pub issued_at: u64,
    /// E.
    pub expires_at: u64,
    /// Creator only: the exact JCS bytes of the nine-field CirclePost provision body
    /// (seven-field routing descriptor D plus C and R; no CircleID). None on
    /// a noncreator device.
    pub provision_body: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TransferDisposition {
    /// A new input was admitted and its effect is durable.
    Accepted,
    /// The exact same envelope was admitted before; nothing changed.
    Duplicate,
    /// An authenticated envelope reused an admitted ID with different bytes:
    /// the attempt is halted (sticky).
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FormationOutput {
    pub disposition: TransferDisposition,
    /// Exact circlepost-oob-v1 envelopes to deliver to the counterpart, unchanged.
    pub outbound: Vec<Vec<u8>>,
    pub status: FormationStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct InvitationScan {
    /// QR text (`CP1:`) to show to the creator.
    pub response_qr: String,
    pub status: FormationStatus,
}

pub(crate) fn auth_value(key: &AuthorizationPublicKey) -> Value {
    json!({"keyID": key.key_id, "algorithm": "ed25519", "publicKey": encode_b64url(&key.public_key)})
}

pub(crate) fn load(tx: &rusqlite::Transaction, formation_id: &str) -> Result<(FormationState, Option<Vec<u8>>)> {
    let (text, engine) = store::load_formation(tx, formation_id)?;
    let state = serde_json::from_str(&text).map_err(|e| CircleMlsError::Storage(format!("formation state: {e}")))?;
    Ok((state, engine))
}

/// Writes the state after applying custody (§5.5): temporary keys, caches
/// and, where the no-exposure predicate or a terminal outcome allows,
/// unfinished MLS state are erased in the same transaction.
pub(crate) fn save(tx: &rusqlite::Transaction, state: &mut FormationState, engine: Option<&[u8]>) -> Result<()> {
    let mut engine = engine;
    match state.custody() {
        Discard::Nothing => {}
        Discard::Keys => {
            state.erase_keys();
            store::formation_clear_responses(tx, &state.formation_id)?;
        }
        Discard::KeysAndMls => {
            state.erase_keys();
            store::formation_clear_responses(tx, &state.formation_id)?;
            CircleMls::abandon_tx(tx, &state.formation_id)?;
            state.mls_erased = true;
            engine = None;
        }
    }
    let text = serde_json::to_string(state).map_err(|e| CircleMlsError::Storage(e.to_string()))?;
    store::save_formation(tx, &state.formation_id, &text, engine)
}

pub(crate) fn status(state: &FormationState) -> Result<FormationStatus> {
    let manifest = state.manifest.as_ref();
    let initiator = manifest.and_then(|m| m["initiatorSlotID"].as_str()).unwrap_or_default();
    let fin = state.finalization.as_ref();
    let bound: Vec<_> = fin.map(|f| members(&f.bound_roster)).unwrap_or_default();
    let (stage, mut slots) = match state.role {
        Role::Creator => {
            let slots: Vec<FormationSlot> = state
                .slots
                .iter()
                .map(|s| FormationSlot {
                    slot_id: s.slot_id.clone(),
                    display_label: s.label.clone(),
                    own: s.own,
                    creator: s.own,
                    state: if s.binding.is_some() {
                        SlotState::Bound
                    } else if s.session.as_ref().is_some_and(|x| !x.retired && state.clock < x.q1["expiresAt"].as_u64().unwrap_or(0)) {
                        SlotState::Pairing
                    } else {
                        SlotState::Open
                    },
                    member_id: s.binding.as_ref().and_then(|b| b["acceptance"]["body"]["signerMemberID"].as_str()).map(String::from),
                })
                .collect();
            let all = slots.iter().all(|s| s.state == SlotState::Bound);
            (if all { FormationStage::AllBound } else { FormationStage::Pairing }, slots)
        }
        Role::Invitee => {
            let s = state.invitee.as_ref().expect("invitee session");
            let stage = match (s.steps.len(), &s.acceptance, &s.attestation) {
                (_, _, Some(_)) => FormationStage::Bound,
                (_, Some(_), None) => FormationStage::AwaitingAttestation,
                (3, None, None) => FormationStage::AwaitingConsent,
                (0, None, None) => FormationStage::AwaitingChallenge,
                _ => FormationStage::AwaitingConfirm,
            };
            let own = s.q1["slotID"].as_str().unwrap_or_default();
            let slots = manifest
                .map(|m| {
                    m["slots"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|x| {
                            let id = x["slotID"].as_str().unwrap_or_default();
                            let (st, member) = if id == initiator {
                                (SlotState::Bound, m["creatorMemberID"].as_str().map(String::from))
                            } else if id == own {
                                (if stage == FormationStage::Bound { SlotState::Bound } else { SlotState::Pairing }, Some(state.member_id.clone()))
                            } else {
                                (SlotState::Unknown, None)
                            };
                            FormationSlot {
                                slot_id: id.into(),
                                display_label: x["displayLabel"].as_str().unwrap_or_default().into(),
                                own: id == own,
                                creator: id == initiator,
                                state: st,
                                member_id: member,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            (stage, slots)
        }
    };
    // With B admitted, every slot is known bound.
    for slot in &mut slots {
        if let Some(m) = bound.iter().find(|m| m.slot_id == slot.slot_id) {
            slot.state = SlotState::Bound;
            slot.member_id = Some(m.member_id.clone());
        }
    }
    let stage = match fin {
        None => stage,
        Some(f) if f.activated => FormationStage::Activated,
        Some(_) if state.readiness_complete() => FormationStage::ReadinessComplete,
        Some(f) if f.r.is_some() => FormationStage::GroupEstablished,
        Some(_) if state.role == Role::Creator => FormationStage::Finalizing,
        Some(_) => FormationStage::OfferSent,
    };
    let bound_roster_commitment = match fin {
        Some(f) => Some(crate::formation::commitment::commit(crate::formation::commitment::BOUND_ROSTER, &f.bound_roster)?),
        None => state.bound_roster_commitment()?,
    };
    Ok(FormationStatus {
        formation_id: state.formation_id.clone(),
        circle_id: state.circle_id.clone(),
        member_id: state.member_id.clone(),
        role: if state.role == Role::Creator { FormationRole::Creator } else { FormationRole::Invitee },
        stage,
        stopped: state.stopped.clone(),
        delivery_origin: manifest.and_then(|m| m["deliveryOrigin"].as_str()).map(String::from),
        human_expires_at: manifest.and_then(|m| m["humanIssuedAt"].as_u64()).map(|h| h + HUMAN_WINDOW),
        slots,
        bound_roster_commitment,
        finalization_issued_at: fin.map(|f| f.f()),
        finalization_expires_at: fin.map(|f| f.e()),
        formation_context_commitment: fin.and_then(|f| f.c.clone()),
        roster_commitment: fin.and_then(|f| f.r.clone()),
        readiness_count: fin.map_or(0, |f| f.readiness.len() as u32),
        member_count: manifest.and_then(|m| m["slots"].as_array()).map_or(0, |a| a.len() as u32),
        delivery: fin.map(|f| {
            let p = &f.provider;
            DeliveryProgress {
                observation: observation(p.observation),
                attempts_used: p.attempts,
                next_attempt_at: p.next_not_before,
                paused: p.paused.clone(),
                readiness_exposed: p.r_exp,
                provision_exposed: p.p_exp,
                confirmation_exposed: p.a_exp,
                abort_exposed: p.abort_exp,
                abort_requested: p.abort_requested,
            }
        }),
        keys_erased: state.keys_erased,
        mls_state_erased: state.mls_erased,
    })
}

pub(crate) fn output(o: Output, state: &FormationState) -> Result<FormationOutput> {
    Ok(FormationOutput {
        disposition: match o.disposition {
            Disposition::Accepted => TransferDisposition::Accepted,
            Disposition::Duplicate => TransferDisposition::Duplicate,
            Disposition::Conflict => TransferDisposition::Conflict,
        },
        outbound: o.outbound,
        status: status(state)?,
    })
}

pub(crate) fn random_member_id() -> String {
    encode_b64url(&random_bytes::<16>(&mut OsRng))
}

impl CircleMls {
    /// Every formation this database knows, the oldest first. For Rust
    /// applications; the platforms keep their own list.
    pub fn formation_ids(&self) -> Result<Vec<String>> {
        self.with_tx(store::formation_ids)
    }
}

#[uniffi::export]
impl CircleMls {
    // MARK: Asynchronous formation (CP-FP-001), pairing and binding

    /// Creator: freezes a new formation attempt at H = `now`: fresh
    /// FormationID, MemberID, slot IDs and per-attempt keys (no CircleID: the
    /// provider assigns it at the first provision); the
    /// manifest with the creator's slot and 1..7 further slots; one signed
    /// invitation per slot; the creator's own binding. `delivery_origin` must
    /// be the participant-approved canonical HTTPS origin.
    pub fn formation_create(
        &self,
        delivery_origin: String,
        own_label: String,
        other_labels: Vec<String>,
        authorization_key: AuthorizationPublicKey,
        now: u64,
    ) -> Result<FormationStatus> {
        check_origin(&delivery_origin)?;
        self.with_tx(|tx| {
            let formation_id = random_member_id();
            let member_id = random_member_id();
            let (mls_key, engine) = new_mls_identity()?;
            let state = pairing::create(NewCreator {
                origin: &delivery_origin,
                own_label: &own_label,
                other_labels: &other_labels,
                authorization_key: auth_value(&authorization_key),
                mls_signature_key: &mls_key,
                formation_id: formation_id.clone(),
                member_id: member_id.clone(),
                now,
            }, &mut OsRng)?;
            insert_forming(tx, &formation_id, &member_id, &delivery_origin, &mls_key, engine)?;
            let text = serde_json::to_string(&state).map_err(|e| CircleMlsError::Storage(e.to_string()))?;
            store::insert_formation(tx, &formation_id, &state.recipient_key_digest()?, &text, None)?;
            status(&state)
        })
    }

    /// Creator: the Q1 text (`CP1:`) to show for one unbound slot. Shows the
    /// live session again unchanged; after expiry it starts a new invitation
    /// generation (at most 32) with a fresh session.
    pub fn formation_pairing_qr(&self, formation_id: String, slot_id: String, now: u64) -> Result<String> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            state.check_live()?;
            state.tick(now)?;
            let text = state.pairing_qr(&slot_id, now, &mut OsRng)?;
            save(tx, &mut state, engine.as_deref())?;
            Ok(text)
        })
    }

    /// Creator: pins the directly scanned Q2 and returns the encrypted
    /// challenge envelope for that person.
    pub fn formation_scan_response(&self, formation_id: String, qr_text: String, now: u64) -> Result<FormationOutput> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            state.check_live()?;
            state.tick(now)?;
            let out = state.scan_response(&qr_text, now, &mut OsRng)?;
            save(tx, &mut state, engine.as_deref())?;
            output(out, &state)
        })
    }

    /// Invitee: admits a directly scanned Q1 and returns the Q2 text to show
    /// back. Generates this device's MemberID and per-attempt keys, including
    /// the MLS signature key; the Circle membership row is created once the
    /// manifest (and its provider origin) is verified.
    pub fn formation_scan_invitation(&self, qr_text: String, authorization_key: AuthorizationPublicKey, now: u64) -> Result<InvitationScan> {
        self.with_tx(|tx| {
            let (mls_key, engine) = new_mls_identity()?;
            let (state, response_qr) = pairing::scan_invitation(NewInvitee {
                q1_text: &qr_text,
                authorization_key: auth_value(&authorization_key),
                mls_signature_key: &mls_key,
                member_id: random_member_id(),
                now,
            }, &mut OsRng)?;
            if store::formation_exists(tx, &state.formation_id)? {
                return Err(CircleMlsError::NotPermitted(
                    "this device already holds an attempt for this formation; a fresh attempt needs a fresh formation".into(),
                ));
            }
            let text = serde_json::to_string(&state).map_err(|e| CircleMlsError::Storage(e.to_string()))?;
            store::insert_formation(tx, &state.formation_id, &state.recipient_key_digest()?, &text, Some(&engine))?;
            Ok(InvitationScan { response_qr, status: status(&state)? })
        })
    }

    /// Either role: admits one received circlepost-oob-v1 envelope. The attempt is
    /// selected by the envelope's recipient key digest; unknown or invalid
    /// envelopes change nothing. Returns any response envelopes to deliver.
    pub fn formation_receive(&self, envelope: Vec<u8>, now: u64) -> Result<FormationOutput> {
        self.with_tx(|tx| {
            let hint = pairing::recipient_hint(&envelope)?;
            let formation_id = store::formation_for_recipient(tx, &hint)?
                .ok_or_else(|| CircleMlsError::InvalidInput("envelope is for no local formation key".into()))?;
            let (mut state, mut engine) = load(tx, &formation_id)?;
            state.tick(now)?;
            let had_manifest = state.manifest.is_some();
            let admitted = store::formation_input_count(tx, &formation_id)?;
            let mut engine_ops = TxEngine { tx, formation_id: state.formation_id.clone() };
            let (out, fact) = pairing::receive(
                &mut state,
                &envelope,
                now,
                &|id| Ok(store::formation_input(tx, &formation_id, id)?),
                &|key| Ok(store::formation_semantic_seen(tx, &formation_id, key)?),
                admitted,
                &mut engine_ops,
                &mut OsRng,
            )?;
            if let Some(f) = &fact {
                let response = serde_json::to_string(&f.response).map_err(|e| CircleMlsError::Storage(e.to_string()))?;
                store::insert_formation_input(tx, &formation_id, &f.envelope_id, &f.digest, &f.semantic_key, &response, f.response_expires)?;
            }
            // Invitee: the verified manifest fixes the provider origin; the
            // Circle membership with the pre-generated MLS key starts now.
            if !had_manifest && state.role == Role::Invitee {
                if let (Some(m), Some(e)) = (&state.manifest, engine.take()) {
                    let origin = m["deliveryOrigin"].as_str().unwrap_or_default().to_string();
                    let key = crate::profile::decode_b64url(&state.mls_signature_key, 32)?;
                    insert_forming(tx, &state.formation_id, &state.member_id, &origin, &key, e)?;
                }
            }
            save(tx, &mut state, engine.as_deref())?;
            output(out, &state)
        })
    }

    /// Invitee: the person's explicit consent after the verified challenge
    /// exchange. Returns the acceptance envelope for the creator.
    pub fn formation_consent(&self, formation_id: String, now: u64) -> Result<FormationOutput> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            state.check_live()?;
            state.tick(now)?;
            let out = state.consent(now, &mut OsRng)?;
            save(tx, &mut state, engine.as_deref())?;
            output(out, &state)
        })
    }

    /// The exact prepared envelopes that may still be delivered again (no
    /// re-signing, no new HPKE randomness). Empty after a stop or cutoff.
    pub fn formation_retransmit(&self, formation_id: String, now: u64) -> Result<Vec<Vec<u8>>> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            state.tick(now)?;
            save(tx, &mut state, engine.as_deref())?;
            Ok(state.retransmittable(now))
        })
    }

    /// Sticky local stop (decline or cancel). Nothing is sent; no further
    /// formation output is produced for this attempt.
    pub fn formation_stop(&self, formation_id: String, reason: String) -> Result<FormationStatus> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            if state.finalization.as_ref().is_some_and(|f| f.activated) {
                return Err(CircleMlsError::NotPermitted("the Circle is locally active: use ordinary Leave".into()));
            }
            if state.stopped.is_none() {
                state.stopped = Some(format!("local stop: {reason}"));
            }
            save(tx, &mut state, engine.as_deref())?;
            status(&state)
        })
    }

    // MARK: Finalization (CP-FP-001 §3.2, §4)

    /// Creator: fixes the one FStart at F = `now` (every slot bound, inside
    /// the human window) and returns one finalization-start envelope per
    /// noncreator. There is never a second FStart for this attempt.
    pub fn formation_finalize(&self, formation_id: String, now: u64) -> Result<FormationOutput> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            state.check_live()?;
            state.tick(now)?;
            let outbound = state.finalize(now, &mut OsRng)?;
            save(tx, &mut state, engine.as_deref())?;
            output(Output { disposition: Disposition::Accepted, outbound }, &state)
        })
    }

    /// After G03: the values for CirclePost activation (informational; the requests
    /// themselves come from [`Self::formation_delivery_step`]).
    pub fn formation_activation(&self, formation_id: String) -> Result<FormationActivation> {
        self.with_tx(|tx| {
            let (state, _) = load(tx, &formation_id)?;
            state.check_live()?;
            if !state.readiness_complete() {
                return Err(CircleMlsError::NotPermitted("activation requires the complete readiness set (G03)".into()));
            }
            let f = state.fin()?;
            Ok(FormationActivation {
                formation_id: state.formation_id.clone(),
                delivery_origin: state.manifest.as_ref().and_then(|m| m["deliveryOrigin"].as_str()).unwrap_or_default().into(),
                roster_commitment: f.r.clone().expect("G03"),
                formation_context_commitment: f.c.clone().expect("G03"),
                issued_at: f.f(),
                expires_at: f.e(),
                provision_body: state.provision_body()?,
            })
        })
    }

    // MARK: Advisory stop and custody (CP-FP-001 §5.2.1, §5.5)

    /// The person's explicit cancel of a bound attempt: records the sticky
    /// stop, then returns one signed advisory stop per bound counterpart
    /// (none before the own binding: then the stop is local only). With
    /// `provider_abort`, also schedules the provider formation-abort (needs a
    /// fixed R, before E) through [`Self::formation_delivery_step`].
    pub fn formation_abort(&self, formation_id: String, reason: String, provider_abort: bool, now: u64) -> Result<FormationOutput> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            state.tick(now)?;
            let outbound = state.abort(&reason, provider_abort, now, &mut OsRng)?;
            save(tx, &mut state, engine.as_deref())?;
            output(Output { disposition: Disposition::Accepted, outbound }, &state)
        })
    }

    /// Explicit irreversible local discard of a stopped attempt: formation
    /// keys and the unfinished MLS state are erased; reconciliation and Leave
    /// for it are no longer possible. Makes no claim about the provider.
    pub fn formation_discard(&self, formation_id: String) -> Result<FormationStatus> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            state.discard()?;
            save(tx, &mut state, engine.as_deref())?;
            status(&state)
        })
    }

    // MARK: CirclePost provider (CP-FP-001 §6, §6.2.1)

    /// The next provider request, a wait, or why nothing is due. A returned
    /// request is already durably recorded as possibly exposed and counted;
    /// send it at most once and report with [`Self::formation_delivery_outcome`].
    /// A later step supersedes an unreported request.
    pub fn formation_delivery_step(&self, formation_id: String, now: u64) -> Result<DeliveryStep> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            state.tick(now)?;
            let step = state.provider_step(now)?;
            let key_id = state.authorization_key["keyID"].as_str().unwrap_or_default().to_string();
            save(tx, &mut state, engine.as_deref())?;
            Ok(match step {
                provider::Step::Send { dispatch, op, body } => DeliveryStep::Send {
                    request: DeliveryRequest {
                        dispatch,
                        operation: match op {
                            Op::Provision => DeliveryOperation::Provision,
                            Op::Activate => DeliveryOperation::Activate,
                            Op::Abort => DeliveryOperation::Abort,
                        },
                        formation_id: state.formation_id.clone(),
                        member_id: state.member_id.clone(),
                        key_id,
                        body,
                    },
                },
                provider::Step::Wait(t) => DeliveryStep::Wait { not_before: t },
                provider::Step::Idle(reason) => DeliveryStep::Idle { reason },
            })
        })
    }

    /// Integrates the correlated outcome of request `dispatch`. A reply to a
    /// superseded dispatch changes nothing. The first validated CircleStatus
    /// pins the provider-assigned CircleID (attempt and MLS membership, same
    /// transaction); a later different CircleID halts the attempt. Local
    /// activation (the gate for application records) happens only here, on a
    /// matching `200 active`.
    pub fn formation_delivery_outcome(&self, formation_id: String, dispatch: u64, outcome: DeliveryOutcome, now: u64) -> Result<FormationStatus> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            state.tick(now)?;
            let outcome = match outcome {
                DeliveryOutcome::Status { http_status, status: s } => provider::Outcome::Status {
                    http: http_status,
                    status: provider::Status {
                        circle_id_taken: store::formation_for_circle(tx, &s.circle_id)?.is_some_and(|f| f != formation_id),
                        circle_id: s.circle_id,
                        formation_id: s.formation_id,
                        roster_commitment: s.roster_commitment,
                        roster_size: s.roster_size,
                        confirmations_received: s.confirmations_received,
                        expires_at: s.expires_at,
                        state: s.state,
                        formation_outcome: s.formation_outcome,
                    },
                },
                DeliveryOutcome::Problem { http_status, code, retry_after } => provider::Outcome::Problem { http: http_status, code, retry_after },
                DeliveryOutcome::Unknown { .. } => provider::Outcome::Unknown,
            };
            state.provider_outcome(dispatch, outcome, now)?;
            if let Some(circle_id) = &state.circle_id {
                if store::circle_exists(tx, &formation_id)? {
                    CircleMls::pin_circle_id_tx(tx, &formation_id, circle_id)?;
                }
            }
            save(tx, &mut state, engine.as_deref())?;
            status(&state)
        })
    }

    /// Explicit user resume or foreground re-entry: a new bounded episode
    /// (after E: an explicit reconciliation of already exposed requests).
    pub fn formation_delivery_resume(&self, formation_id: String, now: u64) -> Result<FormationStatus> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            state.tick(now)?;
            state.provider_resume(now)?;
            save(tx, &mut state, engine.as_deref())?;
            status(&state)
        })
    }

    pub fn formation_status(&self, formation_id: String) -> Result<FormationStatus> {
        self.with_tx(|tx| status(&load(tx, &formation_id)?.0))
    }
}

#[cfg(test)]
#[path = "formation_api_tests.rs"]
mod tests;
