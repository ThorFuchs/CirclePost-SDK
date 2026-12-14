//! The CirclePost exchange of the formation delivery lifecycle (SDK-D18 §2).
//!
//! [`super::delivery`] decides which request is due ([`Step::Send`]) and how
//! a correlated [`Outcome`] changes the attempt. This module connects it to
//! the sans-I/O CirclePost client: it turns a due step into a fully signed
//! [`PreparedCall`] and the completed call into an [`Outcome`]. It replaces
//! the request building and the outcome mapping of the Swift
//! `FormationProviderDriver` and its Kotlin counterpart, which keep only the
//! transport and the admission wallet (CP-CA-001) until S16/S17.
//!
//! No CircleID is pinned in the call: the delivery machine compares every
//! status with its own pin and halts on a different CircleID itself (sticky
//! conflict, CP-FP-001 §6.4).

use super::delivery::{Op, Outcome, Status, Step};
use super::util::encode_b64url;
use crate::client::{CirclePostClient, Credential, PreparedCall, Reply};
use crate::encoding::FormationId;
use crate::model::{CircleStatus, FormationOutcome, FormationState};
use crate::response::CirclePostError;
use crate::rng::Rng;

/// A due delivery request, signed and ready for the driver.
pub struct DeliveryCall {
    /// Correlates the answer with the step (`provider_outcome`).
    pub dispatch: u64,
    pub op: Op,
    pub call: PreparedCall,
}

/// Prepares the exact request of a [`Step::Send`]. `None` for a wait or an
/// idle step. `admission_token` goes only with provision and activation
/// (CP-CA-001); the abort carries none.
#[allow(clippy::too_many_arguments)]
pub fn prepare(
    client: &CirclePostClient,
    step: &Step,
    formation_id: FormationId,
    credential: Credential<'_>,
    admission_token: Option<&str>,
    now: u64,
    rng: &mut dyn Rng,
) -> Result<Option<DeliveryCall>, CirclePostError> {
    let Step::Send { dispatch, op, body } = step else {
        return Ok(None);
    };
    let body = body.clone();
    let call = match op {
        Op::Provision => client.provision_circle(formation_id, body, credential, None, admission_token, now, rng)?,
        Op::Activate => client.confirm_activation(formation_id, body, credential, None, admission_token, now, rng)?,
        Op::Abort => client.abort_formation(formation_id, body, credential, None, now, rng)?,
    };
    Ok(Some(DeliveryCall { dispatch: *dispatch, op: *op, call }))
}

/// The correlated outcome of a completed delivery call. A validated
/// CircleStatus and a conforming Problem are trusted answers; everything
/// else leaves the provider outcome unknown. `circle_id_taken` tells whether
/// the CircleID of a status is already pinned locally by another formation.
pub fn outcome(result: Result<Reply, CirclePostError>, circle_id_taken: impl FnOnce(&str) -> bool) -> Outcome {
    match result {
        Ok(Reply::CircleStatus { status, http_status }) => {
            let status = status_of(&status, circle_id_taken);
            Outcome::Status { http: http_status, status }
        }
        Ok(_) => Outcome::Unknown,
        Err(CirclePostError::Problem { problem, retry_after_seconds }) => {
            Outcome::Problem { http: problem.status, code: problem.code.clone(), retry_after: retry_after_seconds }
        }
        Err(_) => Outcome::Unknown,
    }
}

fn status_of(s: &CircleStatus, circle_id_taken: impl FnOnce(&str) -> bool) -> Status {
    let circle_id = s.circle_id.text();
    Status {
        circle_id_taken: circle_id_taken(&circle_id),
        circle_id,
        formation_id: s.formation_id.text(),
        roster_commitment: encode_b64url(&s.roster_commitment),
        roster_size: u64::from(s.roster_size),
        confirmations_received: u64::from(s.confirmations_received),
        expires_at: s.expires_at,
        state: match s.state {
            FormationState::Pending => "pending",
            FormationState::Active => "active",
            FormationState::Closed => "closed",
        }
        .to_string(),
        formation_outcome: match s.formation_outcome {
            FormationOutcome::Pending => "pending",
            FormationOutcome::Activated => "activated",
            FormationOutcome::Aborted => "aborted",
            FormationOutcome::Expired => "expired",
        }
        .to_string(),
    }
}
