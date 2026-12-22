//! The contract between the protocol state machines of this crate and an
//! MLS engine (SDK-D18 §1).
//!
//! `circlepost-core` does not depend on OpenMLS. Formation (CP-FP-001) and,
//! later, the session machine call the engine through [`MlsEngine`].
//! `circlepost-mls` implements it over OpenMLS, bound to the caller's SQLite
//! transaction, so formation state and MLS state still change in one
//! transaction (SDK-D02).

use serde::{Deserialize, Serialize};

/// Errors of the state machines and of the engine they drive. None of them
/// changes durable state: the caller rolls its transaction back on error.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EngineError {
    /// An argument violates a CirclePost or CP-MLS-001 domain rule.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// The state does not permit the operation.
    #[error("not permitted in current state: {0}")]
    NotPermitted(String),
    /// Formation material failed verification (KeyPackage, Welcome, roster).
    #[error("formation verification failed: {0}")]
    Formation(String),
    /// No Circle or formation with this ID is stored.
    #[error("unknown circle")]
    UnknownCircle,
    /// The MLS engine reported an error.
    #[error("engine: {0}")]
    Engine(String),
    /// The durable store failed.
    #[error("storage: {0}")]
    Storage(String),
}

pub type Result<T> = std::result::Result<T, EngineError>;

/// A pinned roster entry: raw-MemberID identity bound to the locally
/// verified MLS signature public key (CP-MLS-001 §2, CP-FP-001).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterEntry {
    /// Canonical base64url MemberID (22 characters).
    pub member_id: String,
    /// Raw Ed25519 MLS signature public key (32 octets).
    pub signature_key: Vec<u8>,
}

/// Verified formation result at epoch 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormationResult {
    /// Complete TLS MLSMessage (mls_welcome) with ratchet_tree; creator only.
    pub welcome: Option<Vec<u8>>,
    pub epoch: u64,
    /// Actual 32-octet epoch authenticator (formation transcript only; never
    /// sent to CirclePost or logged).
    pub epoch_authenticator: Vec<u8>,
    /// Exact TLS serialization of the verified GroupContext.
    pub group_context: Vec<u8>,
}

/// MLS engine operations on one formation attempt's Circle, inside the
/// caller's transaction.
pub trait MlsEngine {
    fn key_package(&mut self, not_before: u64, not_after: u64) -> Result<Vec<u8>>;
    /// Creator: an admissible KeyPackage of exactly this member and bound MLS
    /// signature key, ending by `max_not_after`.
    fn check_key_package(&mut self, key_package: &[u8], member_id: &str, signature_key: &[u8], max_not_after: u64) -> Result<()>;
    fn create_group(&mut self, roster: Vec<RosterEntry>, key_packages: Vec<Vec<u8>>, max_not_after: u64) -> Result<FormationResult>;
    fn join_group(&mut self, roster: Vec<RosterEntry>, welcome: Vec<u8>) -> Result<FormationResult>;
    fn exporter(&mut self, context: &[u8]) -> Result<Vec<u8>>;
}

/// The single unresolved prepared outbound record of a Circle. Its bytes,
/// MessageID and atHead are immutable: retransmission sends exactly these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedRecord {
    pub message_id: String,
    pub at_head: u64,
    pub bytes: Vec<u8>,
    /// User cancelled: never transmit again; kept for Pull reconciliation.
    pub cancelled: bool,
}

/// One retained CirclePost log entry, already validated by the client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub sequence: u64,
    pub sender_member_id: String,
    pub message_id: String,
    pub payload: Vec<u8>,
}

/// What the session machine needs to know about one Circle's engine state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineStatus {
    /// The Circle is closed (CP-CL-001).
    pub closed: bool,
    /// Highest integrated sequence.
    pub cursor: u64,
    pub final_head: Option<u64>,
    /// A sticky block (CP-MLS-001 §5), a retention gap included.
    pub blocked: Option<String>,
    pub pending: Option<PreparedRecord>,
    /// A durable leave intent exists: no new record may be prepared.
    pub leaving: bool,
}

/// How a prepared record was durably settled (CP-MLS-001 §9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    /// Its exact own echo is integrated at `sequence`.
    Accepted { sequence: u64 },
    /// Its nonacceptance is proven.
    NotAccepted,
}

/// MLS engine operations on one active Circle, used by
/// [`crate::session::Session`]. Each call is one durable step of the engine.
pub trait SessionEngine {
    fn status(&mut self) -> Result<EngineStatus>;
    /// Integrates the next log entry. `Some(reason)` when processing is
    /// blocked and nothing was integrated.
    fn receive(&mut self, entry: LogEntry) -> Result<Option<String>>;
    /// Records a retention gap: the engine blocks at its durable cursor.
    fn mark_gap(&mut self, retention_floor: u64) -> Result<()>;
    /// Closes the engine at `final_head` (idempotent for the same value).
    fn mark_closed(&mut self, final_head: u64) -> Result<()>;
    fn prepare_application(&mut self, at_head: u64, message_id: &str, plaintext: &[u8], intent_ref: Option<&str>) -> Result<PreparedRecord>;
    fn prepare_self_update(&mut self, at_head: u64, message_id: &str) -> Result<PreparedRecord>;
    fn pending_record(&mut self) -> Result<Option<PreparedRecord>>;
    /// The durable disposition of a record prepared earlier; `None` while it
    /// is unresolved (or unknown).
    fn settled(&mut self, message_id: &str) -> Result<Option<Settled>>;
    fn record_receipt(&mut self, message_id: &str, sequence: u64, payload_sha256: &[u8; 32]) -> Result<()>;
    /// Settles the pending attempt as not accepted on closed-admission-window
    /// evidence (CP-MLS-001 §9): an exact retry was answered with
    /// `message_id_expired`, and a later active head equals its `at_head`.
    /// `false`, with nothing changed, when durable state contradicts that
    /// (a known receipt, or another cursor).
    fn release_expired(&mut self, message_id: &str) -> Result<bool>;
    /// Makes the leave intent durable.
    fn begin_leave(&mut self) -> Result<()>;
}
