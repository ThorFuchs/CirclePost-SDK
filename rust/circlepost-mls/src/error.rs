/// Errors of the circlepost-mls facade. None of them changes durable state: every
/// operation runs in one SQLite transaction that is rolled back on error.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum CircleMlsError {
    /// An argument violates a CirclePost or CP-MLS-001 domain rule.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// The Circle is not in a state that permits the operation (for example a
    /// second unresolved attempt, a send while behind the head, or closure).
    #[error("not permitted in current state: {0}")]
    NotPermitted(String),
    /// Formation material failed verification (KeyPackage, Welcome, roster).
    #[error("formation verification failed: {0}")]
    Formation(String),
    /// No Circle with this ID is stored: for ordinary operations no local
    /// membership has pinned this provider-assigned CircleID; for formation
    /// operations no membership exists for this FormationID.
    #[error("unknown circle")]
    UnknownCircle,
    /// The MLS engine reported an error.
    #[error("engine: {0}")]
    Engine(String),
    /// The durable store failed; the transaction was rolled back.
    #[error("storage: {0}")]
    Storage(String),
}

pub type Result<T> = std::result::Result<T, CircleMlsError>;

impl From<rusqlite::Error> for CircleMlsError {
    fn from(e: rusqlite::Error) -> Self {
        CircleMlsError::Storage(e.to_string())
    }
}

pub(crate) fn engine<E: std::fmt::Debug>(e: E) -> CircleMlsError {
    CircleMlsError::Engine(format!("{e:?}"))
}

impl From<circlepost_core::engine::EngineError> for CircleMlsError {
    fn from(e: circlepost_core::engine::EngineError) -> Self {
        use circlepost_core::engine::EngineError as E;
        match e {
            E::InvalidInput(s) => CircleMlsError::InvalidInput(s),
            E::NotPermitted(s) => CircleMlsError::NotPermitted(s),
            E::Formation(s) => CircleMlsError::Formation(s),
            E::UnknownCircle => CircleMlsError::UnknownCircle,
            E::Engine(s) => CircleMlsError::Engine(s),
            E::Storage(s) => CircleMlsError::Storage(s),
        }
    }
}

impl From<CircleMlsError> for circlepost_core::engine::EngineError {
    fn from(e: CircleMlsError) -> Self {
        use circlepost_core::engine::EngineError as E;
        match e {
            CircleMlsError::InvalidInput(s) => E::InvalidInput(s),
            CircleMlsError::NotPermitted(s) => E::NotPermitted(s),
            CircleMlsError::Formation(s) => E::Formation(s),
            CircleMlsError::UnknownCircle => E::UnknownCircle,
            CircleMlsError::Engine(s) => E::Engine(s),
            CircleMlsError::Storage(s) => E::Storage(s),
        }
    }
}
