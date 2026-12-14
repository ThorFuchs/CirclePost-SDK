//! UniFFI surface of CP-PC-001 direct code pairing (SDK-D20, S16a).
//!
//! The formation state stays durable in the store as for QR pairing; a code
//! run itself is not durable (PC-3, PC-4, PC-9). It lives in a
//! [`FormationCodeOffer`] (creator) or [`FormationCodeEntry`] (invitee)
//! object held by the platform. Dropping the object, or a crash, consumes
//! the code; CPace secrets, ISK, kI, kV and the password are erased when the
//! object is released.
//!
//! The four carrier messages (A, C1, C2, C3) are opaque bytes for the
//! platform. [`code_message_info`] tells a carrier what a received message
//! is and which nameplate or code session it belongs to, so it can route it
//! without parsing JSON.
//!
//! Creator: `formation_offer_code` → show `code()`, broadcast `announce()` →
//! `on_c1` → send C2 → `formation_code_check` with C3 → both screens show the
//! sas → `formation_confirm_code` (or `formation_reject_code`) → continue
//! with the challenge envelope as after `formation_scan_response`.
//!
//! Invitee: type the code → pick the announce with the code's nameplate →
//! `FormationCodeEntry::new` → send `c1()` → `formation_code_join` with C2 →
//! show the sas → send C3 → continue as after `formation_scan_invitation`
//! (challenge, then `formation_consent`).

use std::sync::{Arc, Mutex};

use circlepost_core::rng::OsRng;

use crate::circle::new_mls_identity;
use crate::error::{CircleMlsError, Result};
use crate::formation::code::{Code, Message};
use crate::formation::code_session::{CodeEntry, CodeOffer, InitiatorOutcome, InviteeOutcome, NewCodeInvitee, VerifiedCode};
use crate::formation_api::{auth_value, load, output, random_member_id, save, status, AuthorizationKey, FormationOutput, FormationStatus};
use crate::store;
use crate::CircleMls;

fn poisoned<T>(_: T) -> CircleMlsError {
    CircleMlsError::Engine("code run lock poisoned".into())
}

/// The four CP-PC-001 carrier messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CodeMessageKind {
    /// A: initiator → broadcast (`pair-code-announce`).
    Announce,
    /// C1: invitee → initiator (`pair-code-1`).
    One,
    /// C2: initiator → invitee (`pair-code-2`).
    Two,
    /// C3: invitee → initiator (`pair-code-3`).
    Three,
}

/// Routing facts of one checked carrier message.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CodeMessageInfo {
    pub kind: CodeMessageKind,
    /// The 3-character nameplate (A and C1 only).
    pub nameplate: Option<String>,
    /// The codeSessionID of the run.
    pub code_session_id: String,
}

/// What a carrier message is, or an error if it is not a well-formed
/// CP-PC-001 message (for example a circlepost-oob-v1 envelope).
#[uniffi::export]
pub fn code_message_info(message: Vec<u8>) -> Result<CodeMessageInfo> {
    Ok(match Message::decode(&message)? {
        Message::Announce { nameplate, code_session_id } => {
            CodeMessageInfo { kind: CodeMessageKind::Announce, nameplate: Some(nameplate), code_session_id }
        }
        Message::One { nameplate, code_session_id, .. } => {
            CodeMessageInfo { kind: CodeMessageKind::One, nameplate: Some(nameplate), code_session_id }
        }
        Message::Two { code_session_id, .. } => CodeMessageInfo { kind: CodeMessageKind::Two, nameplate: None, code_session_id },
        Message::Three { code_session_id, .. } => CodeMessageInfo { kind: CodeMessageKind::Three, nameplate: None, code_session_id },
    })
}

/// The nameplate of a typed code (case-insensitive input), to find the
/// matching announce. Fails if the text is not a well-formed code.
#[uniffi::export]
pub fn code_nameplate(code: String) -> Result<String> {
    Ok(Code::parse(&code)?.nameplate_text())
}

// MARK: Creator

struct OfferRun {
    offer: CodeOffer,
    verified: Option<VerifiedCode>,
}

/// The creator's side of one code (one slot, one code session).
#[derive(uniffi::Object)]
pub struct FormationCodeOffer {
    formation_id: String,
    run: Mutex<OfferRun>,
}

#[uniffi::export]
impl FormationCodeOffer {
    pub fn formation_id(&self) -> String {
        self.formation_id.clone()
    }

    /// The code to show, `NNN-PPPP-PPPP`.
    pub fn code(&self) -> Result<String> {
        Ok(self.run.lock().map_err(poisoned)?.offer.code().to_string())
    }

    pub fn slot_id(&self) -> Result<String> {
        Ok(self.run.lock().map_err(poisoned)?.offer.slot_id().to_string())
    }

    /// The code expires with its Q1 (PC-5).
    pub fn expires_at(&self) -> Result<u64> {
        Ok(self.run.lock().map_err(poisoned)?.offer.expires_at())
    }

    /// Message A, to broadcast on the carrier.
    pub fn announce(&self) -> Result<Vec<u8>> {
        Ok(self.run.lock().map_err(poisoned)?.offer.announce()?)
    }

    /// C1 → C2. The first C1 runs CPace; the same C1 again gets the same C2;
    /// any other later C1 is ignored (`None`, PC-10).
    pub fn on_c1(&self, c1: Vec<u8>, now: u64) -> Result<Option<Vec<u8>>> {
        Ok(self.run.lock().map_err(poisoned)?.offer.on_c1(&c1, now, &mut OsRng)?)
    }
}

/// The creator's result for C3.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CodeCheck {
    /// tagV verified. Show `sas` and ask the user whether the other screen
    /// shows the same four digits (PC-15).
    Verified { sas: String },
    /// Wrong code: the code is consumed. `failures` counts this slot's failed
    /// runs; after three no further code is offered until
    /// `formation_continue_code_pairing` (PC-5).
    WrongCode { failures: u32 },
}

/// The invitee's result for C2.
// A UniFFI enum cannot box its variants.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CodeJoin {
    /// Q1 verified and admitted. Show `sas` (PC-15), send `c3`; the formation
    /// continues as after `formation_scan_invitation`.
    Joined { c3: Vec<u8>, sas: String, status: FormationStatus },
    /// tagI did not verify: wrong code. Nothing was sent or stored (PC-11).
    WrongCode,
}

/// The invitee's side of one code run, after the code was typed.
#[derive(uniffi::Object)]
pub struct FormationCodeEntry {
    entry: Mutex<CodeEntry>,
}

#[uniffi::export]
impl FormationCodeEntry {
    /// Starts the run for a typed code and the announce message with the
    /// same nameplate.
    #[uniffi::constructor]
    pub fn new(code: String, announce: Vec<u8>) -> Result<Arc<Self>> {
        Ok(Arc::new(Self { entry: Mutex::new(CodeEntry::start(&code, &announce, &mut OsRng)?) }))
    }

    /// Message C1 (send again unchanged if needed).
    pub fn c1(&self) -> Result<Vec<u8>> {
        Ok(self.entry.lock().map_err(poisoned)?.c1().to_vec())
    }
}

#[uniffi::export]
impl CircleMls {
    // MARK: Direct code pairing (CP-PC-001, SDK-D20)

    /// Creator: a new code for an unbound slot, with a fresh code-mode
    /// pairing session (PC-1). Refused after three failed runs of the slot
    /// until `formation_continue_code_pairing` (PC-5).
    pub fn formation_offer_code(&self, formation_id: String, slot_id: String, now: u64) -> Result<Arc<FormationCodeOffer>> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            let offer = state.offer_code(&slot_id, now, &mut OsRng)?;
            save(tx, &mut state, engine.as_deref())?;
            Ok(Arc::new(FormationCodeOffer { formation_id: formation_id.clone(), run: Mutex::new(OfferRun { offer, verified: None }) }))
        })
    }

    /// Creator: checks C3. A wrong tag consumes the code and counts against
    /// the slot (PC-4, PC-5).
    pub fn formation_code_check(&self, offer: Arc<FormationCodeOffer>, c3: Vec<u8>, now: u64) -> Result<CodeCheck> {
        let mut run = offer.run.lock().map_err(poisoned)?;
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &offer.formation_id)?;
            let outcome = run.offer.on_c3(&mut state, &c3, now)?;
            save(tx, &mut state, engine.as_deref())?;
            Ok(match outcome {
                InitiatorOutcome::Verified(verified) => {
                    let sas = verified.sas.clone();
                    run.verified = Some(verified);
                    CodeCheck::Verified { sas }
                }
                InitiatorOutcome::WrongCode { failures } => CodeCheck::WrongCode { failures },
            })
        })
    }

    /// Creator: the user confirmed that both screens show the same sas.
    /// Pins Q2 with the code-mode Q (PC-14) and returns the challenge
    /// envelope for the invitee.
    pub fn formation_confirm_code(&self, offer: Arc<FormationCodeOffer>, now: u64) -> Result<FormationOutput> {
        let mut run = offer.run.lock().map_err(poisoned)?;
        let verified = run.verified.take().ok_or_else(|| CircleMlsError::NotPermitted("no verified code to confirm".into()))?;
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &offer.formation_id)?;
            let out = state.confirm_code(verified, now, &mut OsRng)?;
            save(tx, &mut state, engine.as_deref())?;
            output(out, &state)
        })
    }

    /// Creator: the sas differs. Counts as a failed run and retires the
    /// session (PC-4, PC-5). Returns the slot's failed-run count.
    pub fn formation_reject_code(&self, offer: Arc<FormationCodeOffer>) -> Result<u32> {
        let mut run = offer.run.lock().map_err(poisoned)?;
        let verified = run.verified.take().ok_or_else(|| CircleMlsError::NotPermitted("no verified code to reject".into()))?;
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &offer.formation_id)?;
            let failures = state.reject_code(verified)?;
            save(tx, &mut state, engine.as_deref())?;
            Ok(failures)
        })
    }

    /// Creator: the user explicitly continues code pairing for a slot after
    /// the PC-5 stop.
    pub fn formation_continue_code_pairing(&self, formation_id: String, slot_id: String) -> Result<FormationStatus> {
        self.with_tx(|tx| {
            let (mut state, engine) = load(tx, &formation_id)?;
            state.continue_code_pairing(&slot_id)?;
            save(tx, &mut state, engine.as_deref())?;
            status(&state)
        })
    }

    /// Invitee: checks C2 (tagI before Q1 is used, PC-11), admits Q1 and
    /// stores the new attempt like `formation_scan_invitation`. The run ends
    /// here either way.
    pub fn formation_code_join(
        &self,
        entry: Arc<FormationCodeEntry>,
        c2: Vec<u8>,
        authorization_key: AuthorizationKey,
        now: u64,
    ) -> Result<CodeJoin> {
        let mut entry = entry.entry.lock().map_err(poisoned)?;
        self.with_tx(|tx| {
            let (mls_key, engine) = new_mls_identity()?;
            let invitee = NewCodeInvitee {
                authorization_key: auth_value(&authorization_key),
                mls_signature_key: &mls_key,
                member_id: random_member_id(),
                now,
            };
            let InviteeOutcome::Joined { state, c3, sas } = entry.on_c2(&c2, invitee, &mut OsRng)? else {
                return Ok(CodeJoin::WrongCode);
            };
            if store::formation_exists(tx, &state.formation_id)? {
                return Err(CircleMlsError::NotPermitted(
                    "this device already holds an attempt for this formation; a fresh attempt needs a fresh formation".into(),
                ));
            }
            let text = serde_json::to_string(&*state).map_err(|e| CircleMlsError::Storage(e.to_string()))?;
            store::insert_formation(tx, &state.formation_id, &state.recipient_key_digest()?, &text, Some(&engine))?;
            Ok(CodeJoin::Joined { c3, sas, status: status(&state)? })
        })
    }
}
