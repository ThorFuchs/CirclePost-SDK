//! Advisory stop (CDA-FP-001 §5.2.1) and local custody of formation secrets
//! (§5.5).
//!
//! A local abort records the sticky stop durably before any signed advisory
//! leaves the core. Advisories go only between bound members, never through a
//! relay, and never adopt a claimed context: an unknown or conflicting
//! nonnull F0/R only causes a safety halt.
//!
//! Custody: temporary formation keys (signing seed, HPKE recipient secret)
//! and cached outbound transfers are erased once no further formation
//! transfer can be needed. Unfinished MLS state is discarded only under the
//! no-exposure predicate, on a terminal provider outcome, or on an explicit
//! irreversible local discard; otherwise it is kept for reconciliation.

use serde_json::{json, Value};

use super::finalize::{members, Step};
use super::pairing::{FormationState, Role};
use super::provider::Observation;
use super::records::{FINALIZATION_WINDOW, HUMAN_WINDOW};
use super::{invalid, Closed};
use crate::error::{CircleMlsError, Result};
use crate::profile::decode_b64url;

fn not_permitted(reason: impl Into<String>) -> CircleMlsError {
    CircleMlsError::NotPermitted(reason.into())
}

fn t(record: &Value, field: &str) -> u64 {
    record["body"][field].as_u64().unwrap_or(u64::MAX)
}

/// What custody requires after an operation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Discard {
    Nothing,
    /// Temporary formation keys and caches.
    Keys,
    /// Keys and the unfinished MLS state of the attempt.
    KeysAndMls,
}

impl FormationState {
    fn human_window(&self) -> Option<(u64, u64)> {
        let h = self.manifest.as_ref()?["humanIssuedAt"].as_u64()?;
        Some((h, h + HUMAN_WINDOW))
    }

    /// Whether this device holds an admitted binding (§5.2.1 sender rule).
    fn bound(&self) -> bool {
        match self.role {
            Role::Creator => self.manifest.is_some(),
            Role::Invitee => self.invitee.as_ref().is_some_and(|s| s.attestation.is_some()),
        }
    }

    /// Bound counterparts an advisory may go to: every other member of B, or
    /// before FStart the bound slots (creator) or the creator (invitee).
    fn stop_recipients(&self) -> Vec<(String, String)> {
        if let Some(f) = &self.finalization {
            return members(&f.bound_roster)
                .into_iter()
                .filter(|m| m.member_id != self.member_id)
                .map(|m| (m.member_id, m.recipient_key))
                .collect();
        }
        match self.role {
            Role::Creator => self
                .slots
                .iter()
                .filter(|s| !s.own)
                .filter_map(|s| s.binding.as_ref())
                .map(|b| {
                    let a = &b["acceptance"]["body"];
                    (a["signerMemberID"].as_str().unwrap_or_default().into(), a["recipientKey"].as_str().unwrap_or_default().into())
                })
                .collect(),
            Role::Invitee => {
                let m = self.manifest.as_ref().expect("bound");
                vec![(m["creatorMemberID"].as_str().unwrap_or_default().into(), m["initiatorRecipientKey"].as_str().unwrap_or_default().into())]
            }
        }
    }

    /// Explicit local abort. Records the sticky stop, then (if bound) signs
    /// one advisory per bound counterpart for the contexts fixed so far. With
    /// `provider`, also asks for the provider formation-abort (needs F0 and R,
    /// before E).
    pub(crate) fn abort(&mut self, reason: &str, provider: bool, now: u64) -> Result<Vec<Vec<u8>>> {
        if self.finalization.as_ref().is_some_and(|f| f.activated) {
            return Err(not_permitted("the Circle is locally active: use ordinary Leave"));
        }
        if provider {
            let ok = self.finalization.as_ref().is_some_and(|f| f.r.is_some() && now < f.e());
            if !ok {
                return Err(not_permitted("a provider formation-abort needs a fixed roster commitment before E"));
            }
        }
        if self.stopped.is_some() {
            // Already stopped: only the provider abort may still be requested;
            // no new advisory after a stop.
            if provider {
                self.finalization.as_mut().expect("checked").provider.abort_requested = true;
                return Ok(vec![]);
            }
            return Err(not_permitted("already stopped"));
        }
        self.stopped = Some(format!("local abort: {reason}"));
        if provider {
            self.finalization.as_mut().expect("checked").provider.abort_requested = true;
        }
        if !self.bound() || self.keys_erased {
            return Ok(vec![]);
        }
        let (f0, r, expires) = match &self.finalization {
            Some(f) => (json!(f.f0), json!(f.r), f.e()),
            None => (Value::Null, Value::Null, self.human_window().expect("bound").1),
        };
        if now >= expires {
            return Ok(vec![]);
        }
        let mut out = vec![];
        for (member, key) in self.stop_recipients() {
            let payload = json!({"finalizationCommitment": f0, "rosterCommitment": r});
            out.push(self.emit("abort", payload, &member, &key, expires, now)?.1);
        }
        self.abort_outbound = out.iter().map(|b| String::from_utf8(b.clone()).expect("JSON")).collect();
        self.abort_expires = expires;
        Ok(out)
    }

    /// The formation key of an authorized advisory signer, or an error.
    pub(crate) fn abort_signer(&self, signer: &str) -> Result<String> {
        if !self.bound() || signer == self.member_id {
            return Err(CircleMlsError::Formation("advisory stop not admissible without an admitted binding".into()));
        }
        if let Some(f) = &self.finalization {
            if let Some(m) = members(&f.bound_roster).into_iter().find(|m| m.member_id == signer) {
                return Ok(m.formation_key);
            }
        }
        let m = self.manifest.as_ref().expect("bound");
        match self.role {
            Role::Invitee if m["creatorMemberID"] == signer => Ok(m["initiatorFormationSigningKey"].as_str().unwrap_or_default().into()),
            Role::Creator => self
                .slots
                .iter()
                .filter_map(|s| s.binding.as_ref())
                .map(|b| &b["acceptance"]["body"])
                .find(|a| a["signerMemberID"] == signer)
                .map(|a| a["formationSigningKey"].as_str().unwrap_or_default().into())
                .ok_or_else(|| CircleMlsError::Formation("advisory stop from an unbound sender".into())),
            Role::Invitee => Err(CircleMlsError::Formation("advisory stop from an unbound sender".into())),
        }
    }

    /// A received, authenticated advisory stop (§5.2.1 table).
    pub(crate) fn on_abort(&mut self, record: &Value, now: u64) -> Result<Step> {
        if self.finalization.as_ref().is_some_and(|f| f.activated) {
            return Err(not_permitted("locally active: an advisory stop has no effect"));
        }
        let p = Closed::new(&record["body"]["payload"], &["finalizationCommitment", "rosterCommitment"])?;
        let claim = |field: &str| -> Result<Option<String>> {
            match p.get(field) {
                Value::Null => Ok(None),
                Value::String(s) => decode_b64url(s, 32).map(|_| Some(s.clone())),
                _ => Err(invalid(format!("{field} must be null or a digest"))),
            }
        };
        let (f0, r) = (claim("finalizationCommitment")?, claim("rosterCommitment")?);
        if f0.is_none() && r.is_some() {
            return Err(invalid("R without F0 is inadmissible"));
        }
        let signer = record["body"]["signerMemberID"].as_str().unwrap_or_default().to_string();
        let (issued, expires) = (t(record, "issuedAt"), t(record, "expiresAt"));
        let (h, h_end) = self.human_window().ok_or_else(|| not_permitted("no manifest"))?;
        let known = self.finalization.as_ref().map(|f| (f.f0.clone(), f.r.clone(), f.f(), f.e()));
        let exact = match (&f0, &r, &known) {
            (None, None, _) => true,
            (Some(a), None, Some((kf0, _, _, _))) => a == kf0,
            (Some(a), Some(b), Some((kf0, Some(kr), _, _))) => a == kf0 && b == kr,
            _ => false,
        };
        let admitted = if exact {
            match (&f0, &known) {
                (None, _) => expires == h_end && h <= issued && issued <= now && now < h_end,
                (Some(_), Some((_, _, f, e))) => expires == *e && *f <= issued && issued <= now && now < *e,
                (Some(_), None) => false,
            }
        } else {
            // Unknown or conflicting context: only a safety halt, never
            // adoption of the claimed F/E.
            match &known {
                Some((_, _, f, e)) => expires == *e && *f <= issued && issued <= now && now < *e,
                None => {
                    h <= issued
                        && issued <= now
                        && now < expires
                        && u128::from(expires) < u128::from(h_end) + u128::from(FINALIZATION_WINDOW)
                        && expires - issued <= FINALIZATION_WINDOW
                }
            }
        };
        if !admitted {
            return Err(not_permitted("advisory stop scope or time not admitted"));
        }
        self.stopped = Some(if exact {
            format!("advisory stop from {signer}")
        } else {
            format!("safety halt: advisory stop from {signer} with an unknown or conflicting context")
        });
        Ok(Step::Out(vec![]))
    }

    /// What custody requires now (§5.5).
    pub(crate) fn custody(&self) -> Discard {
        let fin = self.finalization.as_ref();
        let observation = fin.map(|f| f.provider.observation).unwrap_or_default();
        let wanted = if self.discarded
            || matches!(observation, Observation::Aborted | Observation::Expired | Observation::ExpiredHistoryUnknown)
        {
            Discard::KeysAndMls
        } else if fin.is_some_and(|f| f.activated) || observation == Observation::Closed {
            Discard::Keys
        } else if self.stopped.is_some() {
            let exposed = fin.is_some_and(|f| f.provider.r_exp || f.provider.p_exp || f.provider.a_exp || f.provider.abort_exp);
            if exposed {
                Discard::Keys
            } else {
                Discard::KeysAndMls
            }
        } else {
            Discard::Nothing
        };
        match wanted {
            Discard::KeysAndMls if !self.mls_erased => Discard::KeysAndMls,
            Discard::KeysAndMls | Discard::Keys if !self.keys_erased => Discard::Keys,
            _ => Discard::Nothing,
        }
    }

    /// Erases the temporary formation keys and cached formation transfers
    /// (the stop advisories already prepared stay deliverable until their
    /// expiry). Public records, commitments and terminal facts remain.
    pub(crate) fn erase_keys(&mut self) {
        self.signing_seed.clear();
        self.recipient_secret.clear();
        for slot in &mut self.slots {
            if let Some(s) = slot.session.as_mut() {
                s.outbound.clear();
                s.challenge = None;
            }
        }
        if let Some(s) = self.invitee.as_mut() {
            s.outbound.clear();
            s.challenge = None;
        }
        if let Some(f) = self.finalization.as_mut() {
            f.outbound.clear();
        }
        self.keys_erased = true;
    }

    /// Explicit irreversible local discard of a stopped attempt: keys and
    /// MLS state go; reconciliation and Leave are no longer possible.
    pub(crate) fn discard(&mut self) -> Result<()> {
        if self.finalization.as_ref().is_some_and(|f| f.activated) {
            return Err(not_permitted("the Circle is locally active: use ordinary Leave"));
        }
        if self.stopped.is_none() {
            return Err(not_permitted("stop the attempt before discarding it"));
        }
        self.discarded = true;
        if let Some(f) = self.finalization.as_mut() {
            f.provider.abort_requested = false;
            f.provider.paused = Some("locally discarded".into());
        }
        Ok(())
    }
}
