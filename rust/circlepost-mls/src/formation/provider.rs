//! CirclePost provider lifecycle of one formation attempt (CP-FP-001 §5.5, §6.1–6.4,
//! §6.2.1): exposure flags, the provider observation, the bounded and
//! serialized request scheduler, and the decision table for every validated
//! response or transport outcome.
//!
//! The core decides; the app only sends. [`FormationState::provider_step`]
//! returns the exact next request (or a wait or an idle reason). The exposure
//! flag, the attempt count and the dispatch ordinal of that request are
//! durable before it is returned, so a crash after the call never forgets
//! that the request may have escaped. The app reports the validated answer,
//! or that the outcome is unknown, with [`FormationState::provider_outcome`];
//! replies to superseded dispatches are ignored.
//!
//! Local activation (the gate for application records) happens only on a
//! validated `200 active` CircleStatus that matches the pinned descriptor,
//! after G03, with the own confirmation exposed and no stop.
//!
//! The provider assigns the CircleID at the first admitted provision
//! (CDA-E04). The attempt pins it from the first validated CircleStatus for
//! its FormationID; a later status with a different CircleID is a sticky
//! safety conflict, handled like `409 circlepost.circle_conflict` (§6.2, §6.4).

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::finalize::members;
use super::jcs::canonical;
use super::pairing::{FormationState, Role};
use crate::error::{CircleMlsError, Result};
use crate::profile::identifier;

/// Automatic or user-resumed pre-E provision/activation attempts per attempt.
pub const MAX_ATTEMPTS: u32 = 64;
/// Attempts in one foreground or resume episode before E.
pub const EPISODE_ATTEMPTS: u32 = 12;
/// Attempts in one explicit reconciliation episode after E.
pub const RECONCILE_ATTEMPTS: u32 = 8;
/// Upper bound of the exponential delay between attempts of one episode.
pub const MAX_BACKOFF: u64 = 60;

fn not_permitted(reason: impl Into<String>) -> CircleMlsError {
    CircleMlsError::NotPermitted(reason.into())
}

/// The three formation operations at the provider, all under
/// `/v1/formations/{formationID}` (CP-FP-001 §6.1–6.3).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Op {
    Provision,
    Activate,
    Abort,
}

/// The validated provider observation (§5.5). Only correlated, validated
/// responses change it; a generic 401/404 or a timeout never does.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Observation {
    #[default]
    Unknown,
    Pending,
    /// An authenticated `409 formation_already_active` to an abort: not a
    /// full active status and never a reason to activate locally.
    ActiveReported,
    Active,
    Aborted,
    Expired,
    /// A creator's first provision answered `410 formation_expired` with no
    /// prior positive observation: further admission expired, remote history
    /// unknown.
    ExpiredHistoryUnknown,
    /// Closed after activation (ordinary closure).
    Closed,
}

impl Observation {
    fn terminal(self) -> bool {
        matches!(self, Self::Aborted | Self::Expired | Self::ExpiredHistoryUnknown | Self::Closed)
    }
}

/// Durable provider-side custody of one attempt.
#[derive(Serialize, Deserialize, Clone, Default)]
pub(crate) struct ProviderState {
    /// Own readiness may have escaped.
    pub r_exp: bool,
    /// Own creator provision may have escaped.
    pub p_exp: bool,
    /// Own activation confirmation may have escaped.
    pub a_exp: bool,
    /// Own provider formation-abort may have escaped.
    pub abort_exp: bool,
    /// Creator: a validated pending or active answer to the provision.
    pub provision_seen: bool,
    pub observation: Observation,
    /// Monotone dispatch ordinal.
    pub dispatch: u64,
    /// The one unresolved flight.
    pub outstanding: Option<(u64, Op)>,
    /// Pre-E attempts, initial calls included (never reset).
    pub attempts: u32,
    /// Attempts in the current episode.
    pub episode: u32,
    /// The current episode is an explicit reconciliation after E.
    pub reconciling: bool,
    /// No request before this trusted time (backoff, Retry-After).
    pub next_not_before: u64,
    /// Automatic scheduling paused until an explicit resume.
    pub paused: Option<String>,
    /// The person explicitly asked for a provider formation-abort.
    pub abort_requested: bool,
}

/// What the app should do next.
pub(crate) enum Step {
    Send { dispatch: u64, op: Op, body: Vec<u8> },
    Wait(u64),
    Idle(String),
}

/// A provider CircleStatus as the app's validated client decoded it.
pub(crate) struct Status {
    /// The provider-assigned CircleID.
    pub circle_id: String,
    /// This CircleID is already pinned locally by another formation.
    pub circle_id_taken: bool,
    pub formation_id: String,
    pub roster_commitment: String,
    pub roster_size: u64,
    pub confirmations_received: u64,
    pub expires_at: u64,
    pub state: String,
    pub formation_outcome: String,
}

/// One correlated result of a dispatched request.
pub(crate) enum Outcome {
    Status { http: u16, status: Status },
    Problem { http: u16, code: String, retry_after: Option<u64> },
    /// Timeout, lost response, transport failure or an untrusted or
    /// inconsistent response: the provider outcome is unknown.
    Unknown,
}

impl FormationState {
    fn provider(&mut self) -> &mut ProviderState {
        &mut self.finalization.as_mut().expect("finalization").provider
    }

    fn halt(&mut self, reason: String) {
        if self.stopped.is_none() {
            self.stopped = Some(format!("conflict: {reason}"));
        }
        let p = self.provider();
        p.abort_requested = false;
    }

    /// The exact next provider request, a wait, or why nothing is due.
    pub(crate) fn provider_step(&mut self, now: u64) -> Result<Step> {
        let Some(fin) = &self.finalization else { return Ok(Step::Idle("finalization not started".into())) };
        let p = &fin.provider;
        if fin.activated {
            return Ok(Step::Idle("locally active".into()));
        }
        if p.observation.terminal() {
            return Ok(Step::Idle(format!("terminal provider outcome: {:?}", p.observation)));
        }
        if let Some(reason) = &p.paused {
            return Ok(Step::Idle(format!("paused: {reason}")));
        }
        let Some(r) = fin.r.clone() else { return Ok(Step::Idle("initial group not established".into())) };
        let e = fin.e();
        let past = now >= e;
        let op = if p.abort_requested {
            if matches!(p.observation, Observation::Active | Observation::ActiveReported) {
                return Ok(Step::Idle("activation was reported; use ordinary Leave".into()));
            }
            Op::Abort
        } else if let Some(reason) = &self.stopped {
            return Ok(Step::Idle(format!("stopped: {reason}")));
        } else if !self.readiness_complete() {
            return Ok(Step::Idle("waiting for the complete readiness set (G03)".into()));
        } else if self.role == Role::Creator && !p.provision_seen {
            Op::Provision
        } else {
            Op::Activate
        };
        if past {
            let exposed = match op {
                Op::Provision => p.p_exp,
                Op::Activate => p.a_exp,
                Op::Abort => p.abort_exp,
            };
            if !exposed || !p.reconciling {
                return Ok(Step::Idle("deadline E passed: only an explicit reconciliation of an already exposed request".into()));
            }
            if p.episode >= RECONCILE_ATTEMPTS {
                return Ok(Step::Idle("reconciliation episode used up; resume explicitly".into()));
            }
        } else {
            if p.attempts >= MAX_ATTEMPTS {
                return Ok(Step::Idle(format!("attempt budget ({MAX_ATTEMPTS}) exhausted")));
            }
            if p.episode >= EPISODE_ATTEMPTS {
                return Ok(Step::Idle(format!("episode budget ({EPISODE_ATTEMPTS}) used up; resume explicitly")));
            }
        }
        if now < p.next_not_before {
            return Ok(Step::Wait(p.next_not_before));
        }
        let body = match op {
            Op::Provision => self.provision_body()?.ok_or_else(|| not_permitted("only the creator provisions"))?,
            Op::Activate | Op::Abort => canonical(&json!({"formationID": self.formation_id, "rosterCommitment": r}))?,
        };
        let p = self.provider();
        p.dispatch += 1;
        match op {
            Op::Provision => p.p_exp = true,
            Op::Activate => p.a_exp = true,
            Op::Abort => p.abort_exp = true,
        }
        if !past {
            p.attempts += 1;
        }
        p.episode += 1;
        p.outstanding = Some((p.dispatch, op));
        Ok(Step::Send { dispatch: p.dispatch, op, body })
    }

    /// Explicit user resume or foreground re-entry: a new episode within the
    /// remaining total. Never shortens a pending delay or Retry-After.
    pub(crate) fn provider_resume(&mut self, now: u64) -> Result<()> {
        let e = self.fin()?.e();
        let p = self.provider();
        p.paused = None;
        p.episode = 0;
        p.reconciling = now >= e;
        Ok(())
    }

    /// Integrates one correlated outcome. Returns false for a reply to a
    /// superseded or unknown dispatch, which changes nothing.
    pub(crate) fn provider_outcome(&mut self, dispatch: u64, outcome: Outcome, now: u64) -> Result<bool> {
        let fin = self.fin()?;
        let (e, r) = (fin.e(), fin.r.clone());
        let n = members(&fin.bound_roster).len() as u64;
        let p = self.provider();
        let Some((flight, op)) = p.outstanding else { return Ok(false) };
        if flight != dispatch {
            return Ok(false);
        }
        p.outstanding = None;
        let k = p.episode.max(1);
        let backoff = MAX_BACKOFF.min(1u64 << (k - 1).min(6));
        p.next_not_before = p.next_not_before.max(now.saturating_add(backoff));
        match outcome {
            Outcome::Unknown => {}
            Outcome::Problem { http, code, retry_after } => self.on_problem(op, http, &code, retry_after, now),
            Outcome::Status { http, status } => {
                if identifier(&status.circle_id).is_err() {
                    self.provider().paused = Some("CircleStatus carries a noncanonical circleID".into());
                    return Ok(true);
                }
                match &self.circle_id {
                    Some(pinned) if *pinned != status.circle_id => {
                        self.halt("provider reported a different CircleID for this formation".into());
                        return Ok(true);
                    }
                    None if status.circle_id_taken => {
                        self.halt("provider CircleID is already pinned by another local formation".into());
                        return Ok(true);
                    }
                    _ => {}
                }
                let pinned = status.formation_id == self.formation_id
                    && r.as_deref() == Some(status.roster_commitment.as_str())
                    && status.roster_size == n
                    && status.expires_at == e
                    && status.confirmations_received <= n
                    && match (status.state.as_str(), status.formation_outcome.as_str()) {
                        ("pending", "pending") => status.confirmations_received < n,
                        ("active", "activated") => status.confirmations_received == n,
                        ("closed", "activated" | "aborted" | "expired") => true,
                        _ => false,
                    };
                if !pinned {
                    self.halt("provider status does not match the pinned formation".into());
                    return Ok(true);
                }
                if self.on_status(op, http, &status, now) && self.circle_id.is_none() {
                    self.circle_id = Some(status.circle_id);
                }
            }
        }
        Ok(true)
    }

    fn on_problem(&mut self, op: Op, http: u16, code: &str, retry_after: Option<u64>, now: u64) {
        let invitee = self.role == Role::Invitee;
        let p = self.provider();
        match (http, code) {
            (503, "circlepost.delivery_service_unavailable") | (429, "circlepost.rate_limited") => match retry_after {
                Some(seconds) => p.next_not_before = p.next_not_before.max(now.saturating_add(seconds)),
                None if http == 429 => p.paused = Some("429 without a valid Retry-After".into()),
                None => {}
            },
            // Early rendezvous: the creator may not have provisioned yet.
            (401, "circlepost.authentication_failed") if op == Op::Activate && invitee && p.observation == Observation::Unknown => {}
            (401 | 403 | 404, _) => p.paused = Some(format!("provider answered {http} {code}; explicit reconciliation needed")),
            (409, "circlepost.formation_already_active") if op == Op::Abort => p.observation = Observation::ActiveReported,
            (409, "circlepost.circle_conflict" | "circlepost.roster_commitment_conflict") => self.halt(format!("provider {code}")),
            (410, "circlepost.formation_aborted") => p.observation = Observation::Aborted,
            (410, "circlepost.formation_expired") => {
                p.observation = if op == Op::Provision && !p.provision_seen && p.observation == Observation::Unknown {
                    Observation::ExpiredHistoryUnknown
                } else {
                    Observation::Expired
                }
            }
            (410, "circlepost.circle_closed") => p.observation = Observation::Closed,
            _ => p.paused = Some(format!("unexpected provider answer {http} {code}")),
        }
    }

    /// Integrates a scope-validated status. Returns whether it was accepted
    /// as a provider observation (only then may its CircleID be pinned).
    fn on_status(&mut self, op: Op, http: u16, s: &Status, now: u64) -> bool {
        let observed = match (s.state.as_str(), s.formation_outcome.as_str()) {
            ("pending", _) => Observation::Pending,
            ("active", _) => Observation::Active,
            (_, "aborted") => Observation::Aborted,
            (_, "expired") => Observation::Expired,
            _ => Observation::Closed,
        };
        let expected = match (op, http, observed) {
            (Op::Provision, 200 | 201, Observation::Pending) | (Op::Provision, 200, Observation::Active) => true,
            (Op::Activate, 202, Observation::Pending) => s.confirmations_received >= 1,
            (Op::Activate, 200, Observation::Active) => true,
            (Op::Abort, 200, Observation::Aborted) => true,
            (_, 200, Observation::Aborted | Observation::Expired | Observation::Closed) => true,
            _ => false,
        };
        if !expected {
            self.provider().paused = Some(format!("unexpected {http} {} for {op:?}", s.state));
            return false;
        }
        let p = self.provider();
        if p.observation == Observation::Active && observed == Observation::Pending {
            self.halt("provider reported pending after active".into());
            return false;
        }
        if observed == Observation::Active && !p.a_exp {
            self.halt("provider reported active before the own confirmation escaped".into());
            return false;
        }
        if op == Op::Provision {
            p.provision_seen = true;
            // Progress to the own confirmation is not a retry: no delay.
            p.next_not_before = now;
        }
        p.observation = observed;
        let activate = observed == Observation::Active && self.stopped.is_none() && self.readiness_complete();
        if activate {
            self.finalization.as_mut().expect("finalization").activated = true;
        }
        true
    }
}
