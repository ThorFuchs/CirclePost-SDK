//! The CirclePost response contract of one operation (CP-0001 §8, G.2, G.4;
//! CP-AP-001 §14), applied to a raw HTTP response.

use crate::encoding::{decimal, CircleId};
use crate::http::{HttpResponse, TransportFailure};
use crate::json::JsonValue;
use crate::model::{Problem, WireObject};
use crate::operation::Operation;

/// The only `WWW-Authenticate` challenge a 401 may carry.
pub const CHALLENGE: &str = "CirclePost-Signature realm=\"circlepost-v1\"";
/// The only response `Cache-Control` value (compared case-insensitively).
pub const RESPONSE_CACHE_CONTROL: &str = "no-store";

/// Errors of a CirclePost exchange. Only [`CirclePostError::Problem`] is a
/// trusted CirclePost answer; every other case is untrusted and, for a
/// mutating operation, leaves the delivery-side outcome unknown (stop and
/// reconcile, CP-0001 G.4).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CirclePostError {
    /// A conforming Problem Details response from the pinned origin.
    #[error("{} {}", .problem.status, .problem.code)]
    Problem { problem: Box<Problem>, retry_after_seconds: Option<u64> },
    /// The response does not satisfy the wire contract (intermediary,
    /// redirect, cache artifact, unknown status or code, invalid body).
    #[error("untrusted response: {0}")]
    UntrustedResponse(String),
    /// The request did not complete; no response was interpreted.
    #[error("transport: {0}")]
    Transport(TransportFailure),
    /// A success response contradicts the request it answers.
    #[error("inconsistent response: {0}")]
    InconsistentResponse(String),
    /// The request violates a client-side bound and was not sent.
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// A formation response carries a CircleID different from the one
    /// pinned for this formation: a sticky safety conflict, handled like
    /// `409 circlepost.circle_conflict` (CP-FP-001 §6.4).
    #[error("CircleID conflict: pinned {pinned}, received {received}")]
    CircleIdConflict { pinned: CircleId, received: CircleId },
}

impl CirclePostError {
    /// Whether the Delivery Service may or may not have applied a mutating request.
    pub fn outcome_unknown(&self) -> bool {
        match self {
            CirclePostError::Problem { .. } | CirclePostError::InvalidRequest(_) | CirclePostError::CircleIdConflict { .. } => {
                false
            }
            CirclePostError::UntrustedResponse(_)
            | CirclePostError::Transport(_)
            | CirclePostError::InconsistentResponse(_) => true,
        }
    }

    pub fn problem(&self) -> Option<&Problem> {
        match self {
            CirclePostError::Problem { problem, .. } => Some(problem),
            _ => None,
        }
    }
}

/// A response that passed the operation's wire contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedResponse {
    pub status: u16,
    /// Parsed JSON body, or `None` for a bodyless success.
    pub body: Option<JsonValue>,
}

impl ValidatedResponse {
    pub fn decode<T: WireObject>(&self, operation: &Operation) -> Result<T, CirclePostError> {
        let body = self
            .body
            .as_ref()
            .ok_or_else(|| CirclePostError::UntrustedResponse(format!("{}: missing body", operation.operation_id())))?;
        T::from_json(body).map_err(|e| {
            CirclePostError::UntrustedResponse(format!("{} {}: {e}", operation.operation_id(), self.status))
        })
    }
}

/// Returns the validated success, or `Problem` for a conforming problem and
/// `UntrustedResponse` otherwise.
pub fn validate(response: &HttpResponse, operation: &Operation) -> Result<ValidatedResponse, CirclePostError> {
    let contract = operation.contract();
    let untrusted = |reason: &str| CirclePostError::UntrustedResponse(format!("{} {}: {reason}", contract.id, response.status));

    let Some(expected) = contract.responses.get(&response.status) else {
        if (300..=399).contains(&response.status) {
            return Err(untrusted("redirect refused"));
        }
        return Err(untrusted("status not in contract"));
    };
    match response.header("cache-control") {
        Some(v) if v.trim().eq_ignore_ascii_case(RESPONSE_CACHE_CONTROL) => {}
        _ => return Err(untrusted("missing or invalid Cache-Control")),
    }
    if response.header("content-encoding").is_some() {
        return Err(untrusted("content coding"));
    }
    if response.body.len() > operation.response_limit() {
        return Err(untrusted("body exceeds bound"));
    }
    let challenge = response.header("www-authenticate");
    if response.status == 401 {
        if !challenge.is_some_and(is_expected_challenge) {
            return Err(untrusted("invalid challenge"));
        }
    } else if challenge.is_some() {
        return Err(untrusted("unexpected challenge"));
    }

    let Some(media) = &expected.media else {
        if !response.body.is_empty() {
            return Err(untrusted("body on bodyless status"));
        }
        return Ok(ValidatedResponse { status: response.status, body: None });
    };
    match response.header("content-type") {
        Some(v) if v.trim().eq_ignore_ascii_case(media) => {}
        _ => return Err(untrusted("content type")),
    }
    let json = JsonValue::parse(&response.body).map_err(|_| untrusted("invalid JSON"))?;

    if matches!(expected.schema.as_deref(), Some("Problem" | "CursorExpiredProblem")) {
        let problem = Problem::from_json(&json).map_err(|_| untrusted("invalid Problem"))?;
        if problem.status != response.status {
            return Err(untrusted("Problem status mismatch"));
        }
        if !expected.codes.contains(&problem.code) {
            return Err(untrusted(&format!("code {} not allowed", problem.code)));
        }
        let retry_after_seconds = retry_after(response).map_err(|_| untrusted("Retry-After"))?;
        return Err(CirclePostError::Problem { problem: Box::new(problem), retry_after_seconds });
    }
    Ok(ValidatedResponse { status: response.status, body: Some(json) })
}

fn is_expected_challenge(value: &str) -> bool {
    // The scheme token is case-insensitive; the realm parameter is fixed.
    let prefix = "circlepost-signature ";
    value.len() > prefix.len()
        && value.is_char_boundary(prefix.len())
        && value[..prefix.len()].eq_ignore_ascii_case(prefix)
        && &value[prefix.len()..] == "realm=\"circlepost-v1\""
}

/// 429 requires a positive canonical decimal Retry-After; 503 may carry one.
fn retry_after(response: &HttpResponse) -> Result<Option<u64>, ()> {
    let raw = response.header("retry-after");
    let positive = |s: &str| decimal::parse(s).ok().filter(|v| *v > 0).ok_or(());
    match response.status {
        429 => positive(raw.ok_or(())?).map(Some),
        503 => raw.map(positive).transpose(),
        _ => Ok(None),
    }
}
