//! CP-PC-001 code pairing runs for both roles, joined to the CP-FP-001
//! pairing session of `pairing` (SDK-D18 §3, SDK-D19).
//!
//! Initiator (creator), one slot:
//! 1. [`FormationState::offer_code`] opens a fresh code-mode session and
//!    returns a [`CodeOffer`]: the code to show and the announce message A.
//! 2. [`CodeOffer::on_c1`] runs CPace as party B and answers with C2
//!    (Q1 under tagI). Only the first C1 counts (PC-10).
//! 3. [`CodeOffer::on_c3`] checks tagV. A wrong tag consumes the code and is
//!    counted against the slot (PC-4, PC-5). A good one gives a
//!    [`VerifiedCode`] with the sas to show.
//! 4. After the user confirmed that both screens show the same sas (PC-15),
//!    [`FormationState::confirm_code`] pins Q2 with the code-mode Q (PC-14)
//!    and sends the CP-FP-001 challenge. A mismatch goes to
//!    [`FormationState::reject_code`]. The creator attests only after this
//!    point, so PC-15 holds before step 5.
//!
//! Invitee:
//! 1. [`CodeEntry::start`] takes the typed code and the announce message and
//!    gives C1 (CPace party A).
//! 2. [`CodeEntry::on_c2`] checks tagI before Q1 is used (PC-11), admits Q1
//!    like a scanned Q1 and returns the new formation state, C3 and the sas,
//!    which the UI shows before consent (PC-15).
//!
//! Code runs are not durable. CPace secrets, the password, ISK, kI, kV and
//! sas live only in these values and are erased when they are dropped
//! (PC-3, PC-9). A crash in the middle consumes the code (PC-4).

use serde_json::Value;
use zeroize::Zeroizing;

use super::code::{transcript, Code, CodeKeys, Message, MAX_FAILED_RUNS, SHARE_BYTES};
use super::cpace::{self, Inputs, PartyA};
use super::pairing::{enter_invitation, FormationState, NewInvitee, Output, Role};
use super::qr::{self, QrKind};
use super::util::{decode_b64url, encode_b64url};
use crate::engine::{EngineError, Result};
use crate::rng::Rng;

fn invalid(reason: impl Into<String>) -> EngineError {
    EngineError::InvalidInput(reason.into())
}

fn not_permitted(reason: impl Into<String>) -> EngineError {
    EngineError::NotPermitted(reason.into())
}

fn share_of(text: &str) -> Result<[u8; SHARE_BYTES]> {
    Ok(decode_b64url(text, SHARE_BYTES)?.try_into().expect("length checked"))
}

// MARK: Initiator

enum Run {
    /// Announced, waiting for the first C1.
    Waiting,
    /// CPace done; C2 sent, waiting for C3.
    Responded { c1: Vec<u8>, c2: Vec<u8>, t: String, keys: CodeKeys },
    /// Consumed: verified or failed (PC-4).
    Done,
}

/// The initiator's side of one code (one slot, one Q1, one sessionID).
pub struct CodeOffer {
    slot_id: String,
    code: Code,
    sid: [u8; 16],
    sid_text: String,
    q1: Value,
    q1_text: String,
    run: Run,
}

/// A code run whose tagV verified. Shows `sas`; the user decides.
pub struct VerifiedCode {
    slot_id: String,
    q2: Value,
    transcript: String,
    /// The 4-digit short authentication string (PC-15).
    pub sas: String,
}

pub enum InitiatorOutcome {
    Verified(VerifiedCode),
    /// tagV did not verify: the code is consumed. `failures` counts the failed
    /// runs of this slot; at [`MAX_FAILED_RUNS`] no further code is offered
    /// until [`FormationState::continue_code_pairing`] (PC-5).
    WrongCode { failures: u32 },
}

impl FormationState {
    /// Creator: a new code for an unbound slot, with a fresh code-mode
    /// pairing session (PC-1). Refused after [`MAX_FAILED_RUNS`] failed runs
    /// until the user explicitly continues (PC-5).
    pub fn offer_code(&mut self, slot_id: &str, now: u64, rng: &mut dyn Rng) -> Result<CodeOffer> {
        self.tick(now)?;
        self.check_live()?;
        let slot = self.slots.iter().find(|s| s.slot_id == slot_id).ok_or_else(|| invalid("unknown slot"))?;
        if slot.code_failures >= MAX_FAILED_RUNS {
            return Err(not_permitted(
                "code pairing stopped for this slot after failed attempts: someone may have used a wrong or overheard code",
            ));
        }
        let q1_text = self.open_session(slot_id, now, true, rng)?;
        let (kind, q1) = qr::decode(&q1_text)?;
        debug_assert_eq!(kind, QrKind::Init);
        let code = Code::generate(rng);
        let mut sid = [0u8; 16];
        rng.fill(&mut sid);
        Ok(CodeOffer { slot_id: slot_id.into(), code, sid, sid_text: encode_b64url(&sid), q1, q1_text, run: Run::Waiting })
    }

    /// Creator: the user explicitly continues code pairing for a slot after
    /// the PC-5 stop.
    pub fn continue_code_pairing(&mut self, slot_id: &str) -> Result<()> {
        self.require_creator()?;
        let slot = self.slots.iter_mut().find(|s| s.slot_id == slot_id).ok_or_else(|| invalid("unknown slot"))?;
        slot.code_failures = 0;
        Ok(())
    }

    /// Creator: both screens show the same sas. Pins Q2 with the code-mode Q
    /// and sends the CP-FP-001 challenge.
    pub fn confirm_code(&mut self, verified: VerifiedCode, now: u64, rng: &mut dyn Rng) -> Result<Output> {
        self.tick(now)?;
        self.check_live()?;
        self.pin_response(verified.q2.clone(), Some(&verified.transcript), now, rng)
    }

    /// Creator: the sas differs. Counts as a failed run and retires the
    /// session (PC-4, PC-5). Returns the slot's failed-run count.
    pub fn reject_code(&mut self, verified: VerifiedCode) -> Result<u32> {
        self.code_run_failed(&verified.slot_id, &verified.q2["sessionID"])
    }

    fn require_creator(&self) -> Result<()> {
        if self.role != Role::Creator {
            return Err(not_permitted("operation is for the other formation role"));
        }
        Ok(())
    }

    fn code_run_failed(&mut self, slot_id: &str, session_id: &Value) -> Result<u32> {
        self.require_creator()?;
        let slot = self.slots.iter_mut().find(|s| s.slot_id == slot_id).ok_or_else(|| invalid("unknown slot"))?;
        if let Some(session) = slot.session.as_mut() {
            if session.code && session.q1["sessionID"] == *session_id && session.q2.is_none() {
                session.retired = true;
            }
        }
        slot.code_failures = slot.code_failures.saturating_add(1);
        Ok(slot.code_failures)
    }
}

impl CodeOffer {
    /// The code to show, `NNN-PPPP-PPPP`.
    pub fn code(&self) -> Zeroizing<String> {
        self.code.display()
    }

    pub fn slot_id(&self) -> &str {
        &self.slot_id
    }

    /// Q1.expiresAt: the code expires with its Q1 (PC-5).
    pub fn expires_at(&self) -> u64 {
        self.q1["expiresAt"].as_u64().unwrap_or(0)
    }

    /// Message A.
    pub fn announce(&self) -> Result<Vec<u8>> {
        Message::Announce { nameplate: self.code.nameplate_text(), code_session_id: self.sid_text.clone() }.encode()
    }

    fn live(&self, now: u64) -> Result<()> {
        if now >= self.expires_at() {
            return Err(not_permitted("code expired"));
        }
        Ok(())
    }

    /// C1 → C2. The first C1 for this codeSessionID runs CPace; the exact same
    /// C1 again gets the same C2; any other later C1 is ignored (`None`,
    /// PC-10). A C1 for another nameplate or session is an error.
    pub fn on_c1(&mut self, bytes: &[u8], now: u64, rng: &mut dyn Rng) -> Result<Option<Vec<u8>>> {
        match &self.run {
            Run::Waiting => {}
            Run::Responded { c1, c2, .. } if c1.as_slice() == bytes => return Ok(Some(c2.clone())),
            _ => return Ok(None),
        }
        self.live(now)?;
        let Message::One { nameplate, code_session_id, yb } = Message::decode(bytes)? else {
            return Err(invalid("expected pair-code-1"));
        };
        if nameplate != self.code.nameplate_text() || code_session_id != self.sid_text {
            return Err(invalid("pair-code-1 is for another code session"));
        }
        let ci = self.code.channel_identifier();
        let inputs = Inputs { prs: self.code.password(), ci: &ci, sid: &self.sid };
        let (ya, isk) = cpace::respond(&inputs, &share_of(&yb)?, rng)?;
        let ya = encode_b64url(&ya);
        let keys = CodeKeys::derive(&isk, &self.sid);
        drop(isk);
        let t = transcript(&nameplate, &self.sid_text, &ya, &yb)?;
        let tag_i = keys.tag_initiator(&t, &self.q1)?;
        let c2 = Message::Two { code_session_id: self.sid_text.clone(), ya, q1: self.q1_text.clone(), tag_i }.encode()?;
        self.run = Run::Responded { c1: bytes.to_vec(), c2: c2.clone(), t, keys };
        Ok(Some(c2))
    }

    /// C3: checks tagV in constant time (PC-12). Consumes the code either
    /// way; a failure is recorded on the slot in `state`.
    pub fn on_c3(&mut self, state: &mut FormationState, bytes: &[u8], now: u64) -> Result<InitiatorOutcome> {
        let Run::Responded { t, keys, .. } = &self.run else {
            return Err(not_permitted("pair-code-3 not expected now"));
        };
        self.live(now)?;
        let Message::Three { code_session_id, q2, tag_v } = Message::decode(bytes)? else {
            return Err(invalid("expected pair-code-3"));
        };
        if code_session_id != self.sid_text {
            return Err(invalid("pair-code-3 is for another code session"));
        }
        let (_, q2) = qr::decode(&q2)?;
        let ok = keys.verify_invitee(t, &self.q1, &q2, &tag_v)?;
        let t = t.clone();
        let sas = keys.sas.clone();
        self.run = Run::Done;
        if !ok {
            let failures = state.code_run_failed(&self.slot_id, &self.q1["sessionID"])?;
            return Ok(InitiatorOutcome::WrongCode { failures });
        }
        Ok(InitiatorOutcome::Verified(VerifiedCode { slot_id: self.slot_id.clone(), q2, transcript: t, sas }))
    }
}

// MARK: Invitee

/// The invitee's side of one code run, after the code was typed.
pub struct CodeEntry {
    code: Code,
    sid: [u8; 16],
    sid_text: String,
    yb: String,
    c1: Vec<u8>,
    party: Option<PartyA>,
}

/// What the invitee's device needs besides the code: its own identity and
/// keys for the formation (as in [`NewInvitee`]).
pub struct NewCodeInvitee<'a> {
    pub authorization_key: Value,
    pub mls_signature_key: &'a [u8],
    pub member_id: String,
    pub now: u64,
}

pub enum InviteeOutcome {
    /// Q1 verified and admitted. Send `c3`, show `sas` (PC-15).
    Joined { state: Box<FormationState>, c3: Vec<u8>, sas: String },
    /// tagI did not verify: "wrong code". Nothing was sent; the run is over
    /// (PC-11).
    WrongCode,
}

impl CodeEntry {
    /// Starts the run for a typed code and the initiator's announce message
    /// with the same nameplate. Returns the entry; C1 is [`CodeEntry::c1`].
    pub fn start(code_text: &str, announce: &[u8], rng: &mut dyn Rng) -> Result<Self> {
        let code = Code::parse(code_text)?;
        let Message::Announce { nameplate, code_session_id } = Message::decode(announce)? else {
            return Err(invalid("expected pair-code-announce"));
        };
        if nameplate != code.nameplate_text() {
            return Err(invalid("announce is for another nameplate"));
        }
        let sid: [u8; 16] = decode_b64url(&code_session_id, 16)?.try_into().expect("length checked");
        let ci = code.channel_identifier();
        let (party, yb) = PartyA::start(&Inputs { prs: code.password(), ci: &ci, sid: &sid }, rng)?;
        let yb = encode_b64url(&yb);
        let c1 = Message::One { nameplate, code_session_id: code_session_id.clone(), yb: yb.clone() }.encode()?;
        Ok(Self { code, sid, sid_text: code_session_id, yb, c1, party: Some(party) })
    }

    /// Message C1 (send again unchanged if needed).
    pub fn c1(&self) -> &[u8] {
        &self.c1
    }

    /// C2 → C3. A C2 for another code session is an error and leaves the run
    /// open; otherwise the run ends here.
    pub fn on_c2(&mut self, bytes: &[u8], n: NewCodeInvitee, rng: &mut dyn Rng) -> Result<InviteeOutcome> {
        if self.party.is_none() {
            return Err(not_permitted("pair-code-2 already processed"));
        }
        let Message::Two { code_session_id, ya, q1: q1_text, tag_i } = Message::decode(bytes)? else {
            return Err(invalid("expected pair-code-2"));
        };
        if code_session_id != self.sid_text {
            return Err(invalid("pair-code-2 is for another code session"));
        }
        let ya_share = share_of(&ya)?;
        let isk = self.party.take().expect("checked").finish(&ya_share)?;
        let keys = CodeKeys::derive(&isk, &self.sid);
        drop(isk);
        let t = transcript(&self.code.nameplate_text(), &self.sid_text, &ya, &self.yb)?;
        let (_, q1) = qr::decode(&q1_text)?;
        if !keys.verify_initiator(&t, &q1, &tag_i)? {
            return Ok(InviteeOutcome::WrongCode);
        }
        let invitee = NewInvitee {
            q1_text: &q1_text,
            authorization_key: n.authorization_key,
            mls_signature_key: n.mls_signature_key,
            member_id: n.member_id,
            now: n.now,
        };
        let (state, q2) = enter_invitation(invitee, q1.clone(), Some(&t), rng)?;
        let tag_v = keys.tag_invitee(&t, &q1, &q2)?;
        let c3 = Message::Three { code_session_id: self.sid_text.clone(), q2: qr::encode(&q2)?, tag_v }.encode()?;
        Ok(InviteeOutcome::Joined { state: Box::new(state), c3, sas: keys.sas.clone() })
    }
}
