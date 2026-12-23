use circlepost_core::session::SessionError;
use circlepost_core::{CirclePostError, KeyId};
use circlepost_mls::CircleMlsError;

use crate::admission::AdmissionError;
use crate::keys::KeyStoreError;

/// Why an operation on a Circle or a formation failed.
///
/// An error does not say that nothing was sent: a record may have been
/// prepared before it. [`crate::CircleSession::intent_state`] tells.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// A pending record exists; resolve it first
    /// ([`crate::CircleSession::resume_pending`] or a Pull).
    #[error("a prepared record is pending: {message_id}")]
    PendingRecord { message_id: String },
    /// The Delivery Service answered a send with a problem that is neither
    /// retryable nor a head change.
    #[error("refused: {http_status} {code}")]
    Refused { http_status: u16, code: String },
    /// The engine is blocked; no further records are processed or sent.
    #[error("blocked: {0}")]
    Blocked(String),
    /// The Circle is closed (CP-CL-001): no record can be stored any more.
    #[error("closed at {final_head:?}")]
    Closed { final_head: Option<u64> },
    /// A leave intent is durable: sends and key rotation stay suspended.
    #[error("leaving")]
    Leaving,
    /// The pending rotation to this key expired before confirmation
    /// (CP-KL-001). The old key stays active; the new one is spent.
    #[error("rotation to {new_key_id} expired")]
    RotationExpired { new_key_id: KeyId },
    /// The Delivery Service has not assigned a CircleID to this formation yet.
    #[error("no CircleID for formation {formation_id}")]
    CircleIdNotAssigned { formation_id: String },
    /// No active authorization key is stored for this formation.
    #[error("no active authorization key for formation {formation_id}")]
    NoAuthorizationKey { formation_id: String },
    /// The formation asks for a request signed by a member or key other than
    /// the driver's credential. Nothing was sent.
    #[error("the credential is not the one bound in this formation")]
    CredentialMismatch,
    #[error(transparent)]
    CirclePost(CirclePostError),
    #[error(transparent)]
    Engine(#[from] CircleMlsError),
    #[error(transparent)]
    KeyStore(#[from] KeyStoreError),
    #[error(transparent)]
    Admission(#[from] AdmissionError),
    /// The tokio runtime is shutting down.
    #[error("the runtime stopped before the operation finished")]
    RuntimeStopped,
    /// The crate used its core wrongly; please report it.
    #[error("internal: {0}")]
    Internal(String),
}

impl From<CirclePostError> for Error {
    fn from(e: CirclePostError) -> Self {
        Error::CirclePost(e)
    }
}

impl From<SessionError> for Error {
    fn from(e: SessionError) -> Self {
        match e {
            SessionError::PendingRecord { message_id } => Error::PendingRecord { message_id },
            SessionError::Refused { http_status, code } => Error::Refused { http_status, code },
            SessionError::Blocked(reason) => Error::Blocked(reason),
            SessionError::Closed { final_head } => Error::Closed { final_head },
            SessionError::Leaving => Error::Leaving,
            SessionError::RotationExpired { new_key_id } => Error::RotationExpired { new_key_id },
            SessionError::Engine(e) => Error::Engine(e.into()),
            SessionError::CirclePost(e) => Error::CirclePost(e),
            e @ (SessionError::Busy | SessionError::MissingNewKey) => Error::Internal(e.to_string()),
        }
    }
}
