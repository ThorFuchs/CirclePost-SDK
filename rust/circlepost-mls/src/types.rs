//! Plain data types of the facade API (FFI-friendly: bytes, strings, u64).

use serde::{Deserialize, Serialize};

use crate::error::{CircleMlsError, Result};

/// A pinned roster entry: raw-MemberID identity bound to the locally verified
/// MLS signature public key (CP-MLS-001 §2, CP-FP-001).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct RosterEntry {
    /// Canonical base64url MemberID (22 characters).
    pub member_id: String,
    /// Raw Ed25519 MLS signature public key (32 octets).
    pub signature_key: Vec<u8>,
}

/// Verified formation result at epoch 1.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RecordKind {
    Application,
    SelfUpdate,
}

impl RecordKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            RecordKind::Application => "application",
            RecordKind::SelfUpdate => "self_update",
        }
    }
    pub(crate) fn parse(s: &str) -> Result<Self> {
        match s {
            "application" => Ok(RecordKind::Application),
            "self_update" => Ok(RecordKind::SelfUpdate),
            _ => Err(CircleMlsError::Storage(format!("record kind {s}"))),
        }
    }
}

/// The single unresolved prepared outbound record of a Circle. Its bytes,
/// MessageID and atHead are immutable: retransmission sends exactly these.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PreparedRecord {
    pub message_id: String,
    pub at_head: u64,
    pub kind: RecordKind,
    pub bytes: Vec<u8>,
    /// Opaque reference to the app's local intent.
    pub intent_ref: Option<String>,
    /// User cancelled: never transmit again; kept for Pull reconciliation.
    pub cancelled: bool,
}

/// One retained CirclePost log entry, already validated by the transport layer.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct LogEntry {
    pub sequence: u64,
    pub sender_member_id: String,
    pub message_id: String,
    pub payload: Vec<u8>,
}

/// Why processing stopped. A block is sticky: the cursor stays at the prior
/// durable value and sends are refused (CP-MLS-001 §5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BlockReason {
    /// Not exactly one complete MLSMessage, wrong version or wire format.
    BadFraming,
    /// Record of an earlier epoch: protocol deviation in a conditional log.
    StaleEpoch,
    /// Record of a later epoch than the verified local state.
    FutureEpoch,
    /// Current-epoch authentication, decryption or engine validation failed.
    InvalidRecord,
    /// Verified MLS sender differs from the log sender or the pinned roster.
    SenderMismatch,
    /// authenticated_data differs from the exact expected bytes.
    AadMismatch,
    /// Content type or Commit shape outside CP-MLS-001 §4.
    PolicyViolation,
    /// A record attributed to this Member that matches no local attempt.
    UnwitnessedOwnRecord,
    /// A known receipt contradicts the log.
    ReceiptConflict,
}

impl BlockReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            BlockReason::BadFraming => "bad_framing",
            BlockReason::StaleEpoch => "stale_epoch",
            BlockReason::FutureEpoch => "future_epoch",
            BlockReason::InvalidRecord => "invalid_record",
            BlockReason::SenderMismatch => "sender_mismatch",
            BlockReason::AadMismatch => "aad_mismatch",
            BlockReason::PolicyViolation => "policy_violation",
            BlockReason::UnwitnessedOwnRecord => "unwitnessed_own_record",
            BlockReason::ReceiptConflict => "receipt_conflict",
        }
    }
}

/// Result of processing the next log entry.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ReceiveOutcome {
    /// A peer application record was integrated.
    Application { sender_member_id: String, plaintext: Vec<u8>, not_accepted_message_id: Option<String> },
    /// A peer self-update Commit was merged; the Circle is at `epoch`.
    PeerCommit { sender_member_id: String, epoch: u64, not_accepted_message_id: Option<String> },
    /// The exact own echo of the prepared record was integrated.
    OwnEcho { message_id: String, kind: RecordKind, epoch: u64 },
    /// Processing is blocked; nothing was integrated.
    Blocked { reason: BlockReason, detail: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Phase {
    Forming,
    Active,
    Closed,
    Erased,
}

impl Phase {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Phase::Forming => "forming",
            Phase::Active => "active",
            Phase::Closed => "closed",
            Phase::Erased => "erased",
        }
    }
    pub(crate) fn parse(s: &str) -> Result<Self> {
        match s {
            "forming" => Ok(Phase::Forming),
            "active" => Ok(Phase::Active),
            "closed" => Ok(Phase::Closed),
            "erased" => Ok(Phase::Erased),
            _ => Err(CircleMlsError::Storage(format!("phase {s}"))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct EngineStatus {
    pub phase: Phase,
    pub cursor: u64,
    pub epoch: u64,
    pub final_head: Option<u64>,
    pub blocked: Option<String>,
    pub pending: Option<PreparedRecord>,
    /// A durable leave intent exists: no new record may be prepared.
    pub leaving: bool,
    /// Records of this Circle cannot be processed completely: `blocked` is
    /// set (a retention gap included), or this Member left, or erased the
    /// Circle, before it had read through `final_head`. Show it as an
    /// incomplete history, also when the Circle is closed (CP-MLS-001 §9).
    pub history_incomplete: bool,
}

/// What became of one send intent, from durable state (CP-MLS-001 §9). A
/// client must not show one of these states as another. The fifth state, an
/// incomplete history, belongs to the Circle:
/// [`EngineStatus::history_incomplete`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum IntentState {
    /// No attempt was prepared: the intent exists only in the app.
    NotSent,
    /// An attempt was prepared, and neither its acceptance nor its
    /// nonacceptance is proven. It may be in the log.
    Unresolved { message_id: String },
    /// The exact own echo is integrated at `sequence`. This says nothing
    /// about receipt or reading by others.
    Accepted { message_id: String, sequence: u64 },
    /// Nonacceptance of the latest attempt is proven, and no attempt is
    /// unresolved or accepted.
    NotAccepted { message_id: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum EventKind {
    /// Peer application plaintext to integrate into the app.
    Application,
    /// Own prepared record accepted at this sequence.
    OwnEcho,
    /// Epoch advanced by a peer Commit.
    PeerCommit,
    /// The prepared attempt was conclusively not accepted (peer won the slot);
    /// the app may prepare a new attempt for the same intent.
    AttemptNotAccepted,
}

impl EventKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            EventKind::Application => "application",
            EventKind::OwnEcho => "own_echo",
            EventKind::PeerCommit => "peer_commit",
            EventKind::AttemptNotAccepted => "attempt_not_accepted",
        }
    }
    pub(crate) fn parse(s: &str) -> Result<Self> {
        match s {
            "application" => Ok(EventKind::Application),
            "own_echo" => Ok(EventKind::OwnEcho),
            "peer_commit" => Ok(EventKind::PeerCommit),
            "attempt_not_accepted" => Ok(EventKind::AttemptNotAccepted),
            _ => Err(CircleMlsError::Storage(format!("event kind {s}"))),
        }
    }
}

/// App-visible effect, written atomically with the cursor advance. The app
/// integrates events and then acknowledges them.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CircleEvent {
    pub sequence: u64,
    pub kind: EventKind,
    pub sender_member_id: Option<String>,
    pub message_id: Option<String>,
    pub plaintext: Option<Vec<u8>>,
    pub intent_ref: Option<String>,
    pub epoch: u64,
}

impl From<circlepost_core::engine::RosterEntry> for RosterEntry {
    fn from(e: circlepost_core::engine::RosterEntry) -> Self {
        Self { member_id: e.member_id, signature_key: e.signature_key }
    }
}

impl From<RosterEntry> for circlepost_core::engine::RosterEntry {
    fn from(e: RosterEntry) -> Self {
        Self { member_id: e.member_id, signature_key: e.signature_key }
    }
}

impl From<FormationResult> for circlepost_core::engine::FormationResult {
    fn from(r: FormationResult) -> Self {
        Self { welcome: r.welcome, epoch: r.epoch, epoch_authenticator: r.epoch_authenticator, group_context: r.group_context }
    }
}
