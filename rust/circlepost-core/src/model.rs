//! Strict decoding of CirclePost wire objects: bounded duplicate-free JSON
//! first (Appendix G), then exact schema mapping with unknown members
//! rejected.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::contract::WireContract;
use crate::encoding::{
    base64url, decimal, utc_timestamp_seconds, CircleId, EncodingError, FormationId, KeyId, MemberId, MessageId,
    MAX_UNIX_SECOND,
};
use crate::json::JsonValue;

/// The CirclePost edition this core implements: F2 (`0.1.0-draft.23` with
/// CP-E02).
pub const EDITION: &str = "0.1.0-draft.23";
pub const FORMATION_PROFILE: &str = "circlepost-formation-async-v1";

/// A wire object decoded from a validated JSON value.
pub trait WireObject: Sized {
    fn from_json(json: &JsonValue) -> Result<Self, EncodingError>;

    fn decode(bytes: &[u8]) -> Result<Self, EncodingError> {
        Self::from_json(&JsonValue::parse(bytes)?)
    }
}

/// Field-level reader that enforces required, optional and unknown members.
pub(crate) struct Reader<'a> {
    pub members: &'a BTreeMap<String, JsonValue>,
    ty: &'static str,
}

impl<'a> Reader<'a> {
    pub fn new(json: &'a JsonValue, ty: &'static str, allowed: &[&str]) -> Result<Self, EncodingError> {
        let JsonValue::Object(members) = json else {
            return Err(EncodingError::InvalidJson(format!("{ty}: not an object")));
        };
        let unknown: Vec<&String> = members.keys().filter(|k| !allowed.contains(&k.as_str())).collect();
        if !unknown.is_empty() {
            return Err(EncodingError::InvalidJson(format!("{ty}: unknown members {unknown:?}")));
        }
        Ok(Reader { members, ty })
    }

    pub fn child(&self, key: &str, ty: &'static str, allowed: &[&str]) -> Result<Reader<'a>, EncodingError> {
        Reader::new(self.members.get(key).unwrap_or(&JsonValue::Null), ty, allowed)
    }

    pub fn fail(&self, key: &str) -> EncodingError {
        EncodingError::InvalidJson(format!("{}.{}", self.ty, key))
    }

    pub fn has(&self, key: &str) -> bool {
        self.members.contains_key(key)
    }

    pub fn string(&self, key: &str) -> Result<&'a str, EncodingError> {
        match self.members.get(key) {
            Some(JsonValue::String(s)) => Ok(s),
            _ => Err(self.fail(key)),
        }
    }

    pub fn optional_string(&self, key: &str) -> Result<Option<&'a str>, EncodingError> {
        if self.has(key) {
            self.string(key).map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn integer(&self, key: &str, max: u64) -> Result<u64, EncodingError> {
        match self.members.get(key) {
            Some(JsonValue::Integer(i)) if *i <= max => Ok(*i),
            _ => Err(self.fail(key)),
        }
    }

    pub fn int(&self, key: &str) -> Result<u64, EncodingError> {
        self.integer(key, JsonValue::MAX_SAFE_INTEGER)
    }

    pub fn optional_integer(&self, key: &str, max: u64) -> Result<Option<u64>, EncodingError> {
        if self.has(key) {
            self.integer(key, max).map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn bool(&self, key: &str) -> Result<bool, EncodingError> {
        match self.members.get(key) {
            Some(JsonValue::Bool(b)) => Ok(*b),
            _ => Err(self.fail(key)),
        }
    }

    pub fn decimal(&self, key: &str, positive: bool) -> Result<u64, EncodingError> {
        let v = decimal::parse(self.string(key)?).map_err(|_| self.fail(key))?;
        if positive && v == 0 {
            return Err(self.fail(key));
        }
        Ok(v)
    }

    /// A head: a decimal no larger than the last assignable sequence.
    pub fn head(&self, key: &str) -> Result<u64, EncodingError> {
        self.decimal(key, false).and_then(|v| if v <= decimal::MAX_SEQUENCE { Ok(v) } else { Err(self.fail(key)) })
    }

    /// The sequence of a record.
    pub fn sequence(&self, key: &str) -> Result<u64, EncodingError> {
        self.head(key).and_then(|v| if v > 0 { Ok(v) } else { Err(self.fail(key)) })
    }

    pub fn optional_decimal(&self, key: &str, positive: bool) -> Result<Option<u64>, EncodingError> {
        if self.has(key) {
            self.decimal(key, positive).map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn timestamp(&self, key: &str) -> Result<String, EncodingError> {
        let s = self.string(key)?;
        utc_timestamp_seconds(s).ok_or_else(|| self.fail(key))?;
        Ok(s.to_string())
    }

    pub fn id(&self, key: &str) -> Result<crate::encoding::Id16, EncodingError> {
        crate::encoding::Id16::parse(self.string(key)?).map_err(|_| self.fail(key))
    }

    pub fn array(&self, key: &str) -> Result<&'a [JsonValue], EncodingError> {
        match self.members.get(key) {
            Some(JsonValue::Array(items)) => Ok(items),
            _ => Err(self.fail(key)),
        }
    }

    pub fn strings(&self, key: &str) -> Result<Vec<&'a str>, EncodingError> {
        self.array(key)?.iter().map(|v| v.as_str().ok_or_else(|| self.fail(key))).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CircleState {
    Active,
    Closed,
}

fn circle_state(r: &Reader, key: &str) -> Result<CircleState, EncodingError> {
    match r.string(key)? {
        "active" => Ok(CircleState::Active),
        "closed" => Ok(CircleState::Closed),
        _ => Err(r.fail(key)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogHead {
    pub state: CircleState,
    pub head: u64,
    pub retention_floor: u64,
    pub minimum_retention_seconds: u64,
    pub closed_at: Option<u64>,
}

impl WireObject for LogHead {
    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let r =
            Reader::new(json, "LogHead", &["state", "head", "retentionFloor", "minimumRetentionSeconds", "closedAt"])?;
        let state = circle_state(&r, "state")?;
        let minimum_retention_seconds = r.integer("minimumRetentionSeconds", 7_776_000)?;
        if minimum_retention_seconds < 86_461 {
            return Err(r.fail("minimumRetentionSeconds"));
        }
        let closed_at = r.optional_integer("closedAt", MAX_UNIX_SECOND)?;
        if (state == CircleState::Closed) != closed_at.is_some() {
            return Err(r.fail("closedAt"));
        }
        Ok(LogHead {
            state,
            head: r.head("head")?,
            retention_floor: r.decimal("retentionFloor", true)?,
            minimum_retention_seconds,
            closed_at,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppendReceipt {
    pub message_id: MessageId,
    pub sequence: u64,
    /// Raw 32-octet SHA-256 of the payload.
    pub payload_sha256: [u8; 32],
    pub stored_at: String,
}

impl WireObject for AppendReceipt {
    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let r = Reader::new(json, "AppendReceipt", &["messageID", "sequence", "payloadDigest", "storedAt"])?;
        let d = r.child("payloadDigest", "AppendReceipt.payloadDigest", &["algorithm", "value"])?;
        if d.string("algorithm")? != "sha-256" {
            return Err(r.fail("payloadDigest"));
        }
        let digest = base64url::decode_len(d.string("value")?, 32).ok_or_else(|| r.fail("payloadDigest"))?;
        Ok(AppendReceipt {
            message_id: MessageId::parse(r.string("messageID")?).map_err(|_| r.fail("messageID"))?,
            sequence: r.sequence("sequence")?,
            payload_sha256: digest.try_into().unwrap(),
            stored_at: r.timestamp("storedAt")?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogMessage {
    pub message_id: MessageId,
    pub sender_member_id: MemberId,
    pub sequence: u64,
    pub stored_at: String,
    /// Exact opaque payload (one TLS-serialized MLS PrivateMessage for
    /// conforming clients).
    pub payload: Vec<u8>,
}

impl WireObject for LogMessage {
    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let r = Reader::new(json, "LogMessage", &["messageID", "senderMemberID", "sequence", "storedAt", "payload"])?;
        let payload = base64url::decode(r.string("payload")?)
            .filter(|b| (1..=65_536).contains(&b.len()))
            .ok_or_else(|| r.fail("payload"))?;
        Ok(LogMessage {
            message_id: MessageId::parse(r.string("messageID")?).map_err(|_| r.fail("messageID"))?,
            sender_member_id: r.id("senderMemberID")?,
            sequence: r.sequence("sequence")?,
            stored_at: r.timestamp("storedAt")?,
            payload,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessagePage {
    pub messages: Vec<LogMessage>,
    pub next_cursor: u64,
    pub head_at_read: u64,
    pub retention_floor_at_read: u64,
    pub has_more: bool,
    pub state_at_read: CircleState,
    pub closed_at: Option<u64>,
}

impl WireObject for MessagePage {
    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let r = Reader::new(
            json,
            "MessagePage",
            &["messages", "nextCursor", "headAtRead", "retentionFloorAtRead", "hasMore", "stateAtRead", "closedAt"],
        )?;
        let items = r.array("messages")?;
        if items.len() > 100 {
            return Err(r.fail("messages"));
        }
        let messages = items.iter().map(LogMessage::from_json).collect::<Result<Vec<_>, _>>()?;
        let next_cursor = r.decimal("nextCursor", false)?;
        let state_at_read = circle_state(&r, "stateAtRead")?;
        let closed_at = r.optional_integer("closedAt", MAX_UNIX_SECOND)?;
        if (state_at_read == CircleState::Closed) != closed_at.is_some() {
            return Err(r.fail("closedAt"));
        }
        // Returned entries are one contiguous run ending at nextCursor.
        if messages.windows(2).any(|w| w[1].sequence != w[0].sequence.wrapping_add(1)) {
            return Err(r.fail("messages.sequence"));
        }
        if messages.last().is_some_and(|m| m.sequence != next_cursor) {
            return Err(r.fail("nextCursor"));
        }
        Ok(MessagePage {
            messages,
            next_cursor,
            head_at_read: r.head("headAtRead")?,
            retention_floor_at_read: r.decimal("retentionFloorAtRead", true)?,
            has_more: r.bool("hasMore")?,
            state_at_read,
            closed_at,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaveReceipt {
    pub circle_id: CircleId,
    pub member_id: MemberId,
    pub closed_at: u64,
    pub final_head: u64,
    pub departed_at: u64,
    pub receipt_expires_at: u64,
}

impl WireObject for LeaveReceipt {
    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let r = Reader::new(
            json,
            "LeaveReceipt",
            &["circleID", "memberID", "state", "closedAt", "finalHead", "departedAt", "receiptExpiresAt"],
        )?;
        if r.string("state")? != "closed" {
            return Err(r.fail("state"));
        }
        let closed_at = r.integer("closedAt", MAX_UNIX_SECOND)?;
        let departed_at = r.integer("departedAt", MAX_UNIX_SECOND)?;
        let receipt_expires_at = r.integer("receiptExpiresAt", MAX_UNIX_SECOND)?;
        if departed_at < closed_at || receipt_expires_at != departed_at + 86_400 {
            return Err(r.fail("departedAt"));
        }
        Ok(LeaveReceipt {
            circle_id: r.id("circleID")?,
            member_id: r.id("memberID")?,
            closed_at,
            final_head: r.head("finalHead")?,
            departed_at,
            receipt_expires_at,
        })
    }
}

/// RFC 9457 problem details with the CirclePost extension members.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub problem_type: String,
    pub title: String,
    pub status: u16,
    pub code: String,
    pub detail: Option<String>,
    pub request_id: Option<String>,
    pub requested_cursor: Option<u64>,
    pub retention_floor: Option<u64>,
    pub head: Option<u64>,
}

impl Problem {
    pub fn is_cursor_expired(&self) -> bool {
        self.code == "circlepost.cursor_expired"
    }
}

impl WireObject for Problem {
    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let r = Reader::new(
            json,
            "Problem",
            &[
                "type",
                "title",
                "status",
                "detail",
                "instance",
                "code",
                "requestID",
                "requestedCursor",
                "retentionFloor",
                "head",
            ],
        )?;
        let len = |s: &str| s.chars().count();
        let problem_type = r.string("type")?;
        if !(1..=256).contains(&len(problem_type)) {
            return Err(r.fail("type"));
        }
        let title = r.string("title")?;
        if !(1..=256).contains(&len(title)) {
            return Err(r.fail("title"));
        }
        let status = r.integer("status", 599)?;
        if status < 400 {
            return Err(r.fail("status"));
        }
        let code = r.string("code")?;
        let code_ok = code.len() <= 64
            && code.strip_prefix("circlepost.").is_some_and(|rest| {
                rest.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                    && rest.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            });
        if !code_ok {
            return Err(r.fail("code"));
        }
        let detail = r.optional_string("detail")?;
        if detail.is_some_and(|d| len(d) > 1024) {
            return Err(r.fail("detail"));
        }
        if r.optional_string("instance")?.is_some_and(|i| len(i) > 256) {
            return Err(r.fail("instance"));
        }
        let request_id = r.optional_string("requestID")?;
        if request_id.is_some_and(|id| {
            !(1..=64).contains(&id.len()) || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        }) {
            return Err(r.fail("requestID"));
        }
        let requested_cursor = r.optional_decimal("requestedCursor", false)?;
        let retention_floor = r.optional_decimal("retentionFloor", true)?;
        let head = if r.has("head") { Some(r.head("head")?) } else { None };
        // Only cursor_expired carries the cursor fields, and then all three.
        let cursor_fields = [requested_cursor, retention_floor, head].iter().filter(|f| f.is_some()).count();
        let expected = if code == "circlepost.cursor_expired" { 3 } else { 0 };
        if cursor_fields != expected {
            return Err(r.fail("cursor fields"));
        }
        Ok(Problem {
            problem_type: problem_type.into(),
            title: title.into(),
            status: status as u16,
            code: code.into(),
            detail: detail.map(str::to_string),
            request_id: request_id.map(str::to_string),
            requested_cursor,
            retention_floor,
            head,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormationState {
    Pending,
    Active,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormationOutcome {
    Pending,
    Activated,
    Aborted,
    Expired,
}

/// Delivery Service view of a Circle's formation state (OpenAPI
/// `CircleStatus`, CP-FP-001): provision, activation and formation abort.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CircleStatus {
    pub circle_id: CircleId,
    pub state: FormationState,
    pub roster_commitment: [u8; 32],
    pub roster_size: u8,
    pub confirmations_received: u8,
    pub formation_id: FormationId,
    /// Immutable original finalization deadline E (UTC Unix seconds).
    pub expires_at: u64,
    pub formation_outcome: FormationOutcome,
}

impl WireObject for CircleStatus {
    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let r = Reader::new(
            json,
            "CircleStatus",
            &[
                "circleID",
                "state",
                "rosterCommitment",
                "rosterSize",
                "confirmationsReceived",
                "formationID",
                "expiresAt",
                "formationOutcome",
            ],
        )?;
        let state = match r.string("state")? {
            "pending" => FormationState::Pending,
            "active" => FormationState::Active,
            "closed" => FormationState::Closed,
            _ => return Err(r.fail("state")),
        };
        let roster_commitment =
            base64url::decode_len(r.string("rosterCommitment")?, 32).ok_or_else(|| r.fail("rosterCommitment"))?;
        let roster_size = r.integer("rosterSize", 8)?;
        if roster_size < 2 {
            return Err(r.fail("rosterSize"));
        }
        let confirmations_received = r.integer("confirmationsReceived", 8)?;
        if confirmations_received > roster_size {
            return Err(r.fail("confirmationsReceived"));
        }
        let formation_outcome = match r.string("formationOutcome")? {
            "pending" => FormationOutcome::Pending,
            "activated" => FormationOutcome::Activated,
            "aborted" => FormationOutcome::Aborted,
            "expired" => FormationOutcome::Expired,
            _ => return Err(r.fail("formationOutcome")),
        };
        let consistent = match state {
            FormationState::Pending => formation_outcome == FormationOutcome::Pending,
            FormationState::Active => formation_outcome == FormationOutcome::Activated,
            FormationState::Closed => formation_outcome != FormationOutcome::Pending,
        };
        if !consistent {
            return Err(r.fail("formationOutcome"));
        }
        Ok(CircleStatus {
            circle_id: r.id("circleID")?,
            state,
            roster_commitment: roster_commitment.try_into().unwrap(),
            roster_size: roster_size as u8,
            confirmations_received: confirmations_received as u8,
            formation_id: r.id("formationID")?,
            expires_at: r.integer("expiresAt", MAX_UNIX_SECOND)?,
            formation_outcome,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RotationState {
    Pending,
    Confirmed,
    Expired,
}

/// OpenAPI `AuthorizationKeyRotationStatus` (CP-KL-001).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorizationKeyRotationStatus {
    pub member_id: MemberId,
    pub old_key_id: KeyId,
    pub new_key_id: KeyId,
    pub state: RotationState,
    pub created_at: String,
    pub expires_at: String,
    pub confirmed_at: Option<String>,
}

impl WireObject for AuthorizationKeyRotationStatus {
    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let r = Reader::new(
            json,
            "AuthorizationKeyRotationStatus",
            &["memberID", "oldKeyID", "newKeyID", "state", "createdAt", "expiresAt", "confirmedAt"],
        )?;
        let old_key_id = r.id("oldKeyID")?;
        let new_key_id = r.id("newKeyID")?;
        if old_key_id == new_key_id {
            return Err(r.fail("newKeyID"));
        }
        let state = match r.string("state")? {
            "pending" => RotationState::Pending,
            "confirmed" => RotationState::Confirmed,
            "expired" => RotationState::Expired,
            _ => return Err(r.fail("state")),
        };
        let confirmed_at = if r.has("confirmedAt") { Some(r.timestamp("confirmedAt")?) } else { None };
        if (state == RotationState::Confirmed) != confirmed_at.is_some() {
            return Err(r.fail("confirmedAt"));
        }
        Ok(AuthorizationKeyRotationStatus {
            member_id: r.id("memberID")?,
            old_key_id,
            new_key_id,
            state,
            created_at: r.timestamp("createdAt")?,
            expires_at: r.timestamp("expiresAt")?,
            confirmed_at,
        })
    }
}

/// CP-CA-001 §4.2 issuance response: one 256-octet blind signature per
/// blinded message, in request order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmissionTokenResponse {
    pub token_key_id: [u8; 32],
    pub blind_signatures: Vec<Vec<u8>>,
}

impl WireObject for AdmissionTokenResponse {
    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let r = Reader::new(json, "AdmissionTokenResponse", &["tokenKeyID", "blindSignatures"])?;
        let id = base64url::decode_len(r.string("tokenKeyID")?, 32).ok_or_else(|| r.fail("tokenKeyID"))?;
        let items = r.array("blindSignatures")?;
        if !(1..=64).contains(&items.len()) {
            return Err(r.fail("blindSignatures"));
        }
        let blind_signatures = items
            .iter()
            .map(|v| v.as_str().and_then(|s| base64url::decode_len(s, 256)).ok_or_else(|| r.fail("blindSignatures")))
            .collect::<Result<_, _>>()?;
        Ok(AdmissionTokenResponse { token_key_id: id.try_into().unwrap(), blind_signatures })
    }
}

/// The eleven fixed bounds and six configured values of an offer (CP-RL-001 §1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityLimits {
    pub max_retained_messages: u64,
    pub max_retained_payload_bytes: u64,
    pub data_requests_per_member_per_minute: u64,
    pub control_requests_per_member_per_minute: u64,
    pub new_appends_per_member_per_day: u64,
    /// Configured logical retention R in seconds.
    pub minimum_retention_seconds: u64,
}

impl CapabilityLimits {
    /// Fixed protocol values; any other advertised value is incompatible.
    pub const FIXED: [(&'static str, u64); 11] = [
        ("maxMembers", 8),
        ("maxMessageBytes", 65_536),
        ("maxControlBodyBytes", 16_384),
        ("maxRequestTargetBytes", 4_096),
        ("maxRequestHeaderBytes", 16_384),
        ("maxPageSize", 100),
        ("maxPagePayloadBytes", 524_288),
        ("maxLifetimeKeysPerMember", 64),
        ("maxPushSubscriptionsPerMember", 1),
        ("maxPushTokenBytes", 4_096),
        ("pendingFormationSeconds", 86_400),
    ];
    const CONFIGURED: [&'static str; 6] = [
        "maxRetainedMessages",
        "maxRetainedPayloadBytes",
        "dataRequestsPerMemberPerMinute",
        "controlRequestsPerMemberPerMinute",
        "newAppendsPerMemberPerDay",
        "minimumRetentionSeconds",
    ];

    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let allowed: Vec<&str> = Self::FIXED.iter().map(|(k, _)| *k).chain(Self::CONFIGURED).collect();
        let r = Reader::new(json, "Capabilities.limits", &allowed)?;
        for (name, value) in Self::FIXED {
            if r.int(name)? != value {
                return Err(r.fail(name));
            }
        }
        let max_retained_messages = r.int("maxRetainedMessages")?;
        if max_retained_messages < 1 {
            return Err(r.fail("maxRetainedMessages"));
        }
        let max_retained_payload_bytes = r.int("maxRetainedPayloadBytes")?;
        if max_retained_payload_bytes < 65_536 {
            return Err(r.fail("maxRetainedPayloadBytes"));
        }
        let d = r.integer("dataRequestsPerMemberPerMinute", 187_649_984_473_769)?;
        let c = r.integer("controlRequestsPerMemberPerMinute", 187_649_984_473_769)?;
        let a = r.integer("newAppendsPerMemberPerDay", 1_125_899_906_842_623)?;
        if d < 1 || c < 1 || a < 1 {
            return Err(r.fail("rates"));
        }
        // 8*6*(D+C) and 8*A must stay safe integers.
        let envelope_ok = d
            .checked_add(c)
            .and_then(|s| s.checked_mul(48))
            .is_some_and(|n| n <= JsonValue::MAX_SAFE_INTEGER)
            && a.checked_mul(8).is_some_and(|n| n <= JsonValue::MAX_SAFE_INTEGER);
        if !envelope_ok {
            return Err(r.fail("rate envelope"));
        }
        let minimum_retention_seconds = r.integer("minimumRetentionSeconds", 7_776_000)?;
        if minimum_retention_seconds < 86_461 {
            return Err(r.fail("minimumRetentionSeconds"));
        }
        Ok(CapabilityLimits {
            max_retained_messages,
            max_retained_payload_bytes,
            data_requests_per_member_per_minute: d,
            control_requests_per_member_per_minute: c,
            new_appends_per_member_per_day: a,
            minimum_retention_seconds,
        })
    }
}

/// Optional Push advertisement (CP-PM-001, CP-PT-001).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushCapability {
    pub platforms: BTreeSet<String>,
    pub modes: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssuerKey {
    /// Raw 32-octet SHA-256 of the DER SubjectPublicKeyInfo.
    pub token_key_id: [u8; 32],
    /// DER SubjectPublicKeyInfo (RSASSA-PSS 2048), not interpreted here.
    pub public_key: Vec<u8>,
    pub not_after: u64,
}

/// Optional client-admission advertisement (CP-CA-001 §2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientAdmissionCapability {
    /// Exactly `["provision"]` or `["provision", "activation"]`.
    pub required: Vec<String>,
    pub attesters: BTreeSet<String>,
    pub issuer_keys: Vec<IssuerKey>,
    pub max_tokens_per_request: u64,
    pub tokens_per_credential_per_day: u64,
    pub requests_per_minute: u64,
    pub new_circles_per_hour: u64,
}

impl ClientAdmissionCapability {
    pub const PROFILE: &'static str = "circlepost-client-admission-v1";

    pub fn required_for_activation(&self) -> bool {
        self.required.iter().any(|r| r == "activation")
    }

    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let r = Reader::new(
            json,
            "Capabilities.clientAdmission",
            &["profile", "required", "attesters", "tokenType", "issuerKeys", "issuance", "newCirclesPerHour"],
        )?;
        if r.string("profile")? != Self::PROFILE {
            return Err(r.fail("profile"));
        }
        let required = r.strings("required")?;
        if required != ["provision"] && required != ["provision", "activation"] {
            return Err(r.fail("required"));
        }
        let attesters = r.strings("attesters")?;
        let set: BTreeSet<String> = attesters.iter().map(|s| s.to_string()).collect();
        let known = ["apple-app-attest", "android-key-attestation", "enrollment-token"];
        if !(1..=3).contains(&attesters.len())
            || set.len() != attesters.len()
            || !attesters.iter().all(|a| known.contains(a))
        {
            return Err(r.fail("attesters"));
        }
        if r.int("tokenType")? != 2 {
            return Err(r.fail("tokenType"));
        }
        let keys = r.array("issuerKeys")?;
        if !(1..=2).contains(&keys.len()) {
            return Err(r.fail("issuerKeys"));
        }
        let issuer_keys = keys
            .iter()
            .map(|key| {
                let k =
                    Reader::new(key, "Capabilities.clientAdmission.issuerKeys", &["tokenKeyID", "publicKey", "notAfter"])?;
                let id = base64url::decode_len(k.string("tokenKeyID")?, 32).ok_or_else(|| k.fail("tokenKeyID"))?;
                let pk_text = k.string("publicKey")?;
                let pk = base64url::decode(pk_text)
                    .filter(|pk| (1..=1024).contains(&pk_text.len()) && !pk.is_empty())
                    .ok_or_else(|| k.fail("publicKey"))?;
                // tokenKeyID = SHA-256(DER SPKI) (CP-CA-001 §2, RFC 9578 §6.5).
                if Sha256::digest(&pk).as_slice() != id.as_slice() {
                    return Err(k.fail("tokenKeyID"));
                }
                Ok(IssuerKey {
                    token_key_id: id.try_into().unwrap(),
                    public_key: pk,
                    not_after: k.integer("notAfter", MAX_UNIX_SECOND)?,
                })
            })
            .collect::<Result<Vec<_>, EncodingError>>()?;
        if issuer_keys.windows(2).any(|w| w[0].not_after > w[1].not_after) {
            return Err(r.fail("issuerKeys"));
        }
        let issuance = r.child(
            "issuance",
            "Capabilities.clientAdmission.issuance",
            &["maxTokensPerRequest", "tokensPerCredentialPerDay", "requestsPerMinute"],
        )?;
        let max_tokens_per_request = issuance.int("maxTokensPerRequest")?;
        let tokens_per_credential_per_day = issuance.int("tokensPerCredentialPerDay")?;
        let requests_per_minute = issuance.int("requestsPerMinute")?;
        if max_tokens_per_request < 1 || tokens_per_credential_per_day < 1 || requests_per_minute < 1 {
            return Err(issuance.fail("positive"));
        }
        let new_circles_per_hour = r.int("newCirclesPerHour")?;
        if new_circles_per_hour < 1 {
            return Err(r.fail("newCirclesPerHour"));
        }
        Ok(ClientAdmissionCapability {
            required: required.iter().map(|s| s.to_string()).collect(),
            attesters: set,
            issuer_keys,
            max_tokens_per_request,
            tokens_per_credential_per_day,
            requests_per_minute,
            new_circles_per_hour,
        })
    }
}

/// Strictly validated discovery document (OpenAPI `Capabilities`, CP-0001
/// G.3). Decoding succeeds only for a Delivery Service compatible with this
/// core's edition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub limits: CapabilityLimits,
    pub supported_optional_features: BTreeSet<String>,
    /// `None` when Push is absent or advertised as unsupported.
    pub push: Option<PushCapability>,
    pub max_live_circles: u64,
    /// Present exactly when `supported_optional_features` contains
    /// `client-admission`.
    pub client_admission: Option<ClientAdmissionCapability>,
}

impl Capabilities {
    const PROHIBITED_FEATURES: [&'static str; 8] = [
        "welcome-delivery",
        "delivery-receipts",
        "delivery-receipt",
        "read-receipts",
        "read-receipt",
        "endpoint-receipts",
        "acknowledgements",
        "cursors",
    ];

    /// The part of the offer pinned per Circle before first provision.
    pub fn pinned_offer(&self) -> PinnedOffer {
        let l = &self.limits;
        PinnedOffer {
            max_retained_messages: l.max_retained_messages,
            max_retained_payload_bytes: l.max_retained_payload_bytes,
            data_requests_per_member_per_minute: l.data_requests_per_member_per_minute,
            control_requests_per_member_per_minute: l.control_requests_per_member_per_minute,
            new_appends_per_member_per_day: l.new_appends_per_member_per_day,
            retention_seconds: l.minimum_retention_seconds,
        }
    }
}

impl WireObject for Capabilities {
    fn from_json(json: &JsonValue) -> Result<Self, EncodingError> {
        let r = Reader::new(
            json,
            "Capabilities",
            &[
                "protocol",
                "version",
                "limits",
                "retention",
                "welcomeDelivery",
                "push",
                "supportedCoreFeatures",
                "supportedOptionalFeatures",
                "formationProfiles",
                "namespaceCapacity",
                "clientAdmission",
            ],
        )?;
        if r.string("protocol")? != "CirclePost" {
            return Err(r.fail("protocol"));
        }
        if r.string("version")? != EDITION {
            return Err(r.fail("version"));
        }
        let limits = CapabilityLimits::from_json(r.members.get("limits").unwrap_or(&JsonValue::Null))?;

        let retention = r.child(
            "retention",
            "Capabilities.retention",
            &["policy", "minimumSeconds", "maximumSeconds", "firstAdmissionSeconds", "maximumFutureIssuedSeconds"],
        )?;
        if retention.string("policy")? != "time-based" {
            return Err(retention.fail("policy"));
        }
        if retention.int("minimumSeconds")? != limits.minimum_retention_seconds
            || retention.int("maximumSeconds")? != limits.minimum_retention_seconds
        {
            return Err(retention.fail("minimumSeconds"));
        }
        if retention.int("firstAdmissionSeconds")? != 86_400 {
            return Err(retention.fail("firstAdmissionSeconds"));
        }
        if retention.int("maximumFutureIssuedSeconds")? != 60 {
            return Err(retention.fail("maximumFutureIssuedSeconds"));
        }
        let welcome = r.child("welcomeDelivery", "Capabilities.welcomeDelivery", &["supported"])?;
        if welcome.bool("supported")? {
            return Err(welcome.fail("supported"));
        }

        let feature_list = |key: &str, max: usize| -> Result<Vec<String>, EncodingError> {
            let names = r.strings(key)?;
            let valid_name = |s: &&str| {
                let b = s.as_bytes();
                (1..=64).contains(&b.len())
                    && b[0].is_ascii_lowercase()
                    && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
            };
            let unique: BTreeSet<&str> = names.iter().copied().collect();
            if names.len() > max
                || !names.iter().all(valid_name)
                || unique.len() != names.len()
                || names.iter().any(|n| Self::PROHIBITED_FEATURES.contains(n))
            {
                return Err(r.fail(key));
            }
            Ok(names.iter().map(|s| s.to_string()).collect())
        };
        let core: BTreeSet<String> = feature_list("supportedCoreFeatures", 10)?.into_iter().collect();
        let required: BTreeSet<String> = WireContract::get().required_core_features.iter().cloned().collect();
        if core != required {
            return Err(r.fail("supportedCoreFeatures"));
        }
        let optional: BTreeSet<String> = feature_list("supportedOptionalFeatures", 32)?.into_iter().collect();
        if !optional.is_disjoint(&core) {
            return Err(r.fail("supportedOptionalFeatures"));
        }
        if feature_list("formationProfiles", 1)? != [FORMATION_PROFILE] {
            return Err(r.fail("formationProfiles"));
        }

        let mut push = None;
        if r.has("push") {
            let p = r.child(
                "push",
                "Capabilities.push",
                &["supported", "platforms", "modes", "tokenProtectionProfile", "targetProfile"],
            )?;
            if p.bool("supported")? {
                let set = |key: &str, allowed: &[&str]| -> Result<BTreeSet<String>, EncodingError> {
                    let values = p.strings(key)?;
                    let s: BTreeSet<String> = values.iter().map(|v| v.to_string()).collect();
                    if !(1..=2).contains(&values.len()) || !values.iter().all(|v| allowed.contains(v)) || s.len() != values.len()
                    {
                        return Err(p.fail(key));
                    }
                    Ok(s)
                };
                let platforms = set("platforms", &["apns", "fcm"])?;
                let modes = set("modes", &["generic-alert", "background-wakeup"])?;
                if p.string("tokenProtectionProfile")? != "circlepost-push-token-v1" {
                    return Err(p.fail("tokenProtectionProfile"));
                }
                if p.string("targetProfile")? != "circlepost-native-target-v1" {
                    return Err(p.fail("targetProfile"));
                }
                push = Some(PushCapability { platforms, modes });
            } else if p.members.len() != 1 {
                return Err(p.fail("supported"));
            }
        }
        // Positive Push requires the optional `push` name; negative or absent forbids it.
        if push.is_some() != optional.contains("push") {
            return Err(r.fail("push"));
        }

        let ns = r.child("namespaceCapacity", "Capabilities.namespaceCapacity", &["maxLiveCircles"])?;
        let max_live_circles = ns.int("maxLiveCircles")?;
        if max_live_circles < 1 {
            return Err(ns.fail("maxLiveCircles"));
        }

        let client_admission = match r.members.get("clientAdmission") {
            Some(json) => Some(ClientAdmissionCapability::from_json(json)?),
            None => None,
        };
        if client_admission.is_some() != optional.contains("client-admission") {
            return Err(r.fail("clientAdmission"));
        }
        Ok(Capabilities { limits, supported_optional_features: optional, push, max_live_circles, client_admission })
    }
}

/// Offer pinned for a Circle at first provision. Every later discovery for
/// that Circle must match exactly; a mismatch is incompatible.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PinnedOffer {
    pub max_retained_messages: u64,
    pub max_retained_payload_bytes: u64,
    pub data_requests_per_member_per_minute: u64,
    pub control_requests_per_member_per_minute: u64,
    pub new_appends_per_member_per_day: u64,
    pub retention_seconds: u64,
}
