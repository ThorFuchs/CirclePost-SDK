//! The core's typed CirclePost client over the FFI (SDK-D21 §3.7).
//!
//! [`CoreClient`] prepares one operation as a [`CoreCall`]: the exact
//! request, signed through the platform's [`AuthorizationSigner`] for a
//! protected operation, and the checks its answer must pass. The platform
//! sends [`CoreCall::request`] once and passes the raw answer to
//! [`CoreCall::complete`], which returns the validated [`CoreReply`]. The
//! platform keeps no CirclePost signing, wire contract or response checks of
//! its own.

// UniFFI passes errors by value; the CirclePost case carries the whole
// problem record.
#![allow(clippy::result_large_err)]

use std::sync::Arc;

use circlepost_core::encoding::Id16;
use circlepost_core::model::{
    AppendReceipt, AuthorizationKeyRotationStatus, Capabilities, CircleState, CircleStatus, FormationOutcome,
    FormationState, LogHead, LogMessage, MessagePage, PinnedOffer, RotationState,
};
use circlepost_core::rng::OsRng;
use circlepost_core::{CirclePostClient, CirclePostError, Credential, DeliveryOrigin, MessageId, PreparedCall, Reply};

use crate::session::{failure, CirclePostFailure, CoreHttpRequest, CoreHttpResult, Foreign};
use crate::AuthorizationSigner;

/// Why the core could not prepare or accept a call.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum CoreClientError {
    /// A CirclePost error; `outcome_unknown` says whether a mutating request
    /// may have been applied.
    #[error("CirclePost: {detail}")]
    CirclePost { detail: String, error: CirclePostFailure, outcome_unknown: bool },
    /// An identifier or value the core cannot read.
    #[error("invalid input: {detail}")]
    InvalidInput { detail: String },
}

fn invalid(detail: impl Into<String>) -> CoreClientError {
    CoreClientError::InvalidInput { detail: detail.into() }
}

impl From<CirclePostError> for CoreClientError {
    fn from(e: CirclePostError) -> Self {
        let (detail, error, outcome_unknown) = failure(e);
        CoreClientError::CirclePost { detail, error, outcome_unknown }
    }
}

fn id(text: &str, what: &str) -> Result<Id16, CoreClientError> {
    Id16::parse(text).map_err(|_| invalid(format!("{what} is not 16 octets of base64url")))
}

// MARK: Replies

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CoreCircleState {
    Active,
    Closed,
}

impl From<CircleState> for CoreCircleState {
    fn from(s: CircleState) -> Self {
        match s {
            CircleState::Active => CoreCircleState::Active,
            CircleState::Closed => CoreCircleState::Closed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CoreFormationState {
    Pending,
    Active,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CoreFormationOutcome {
    Pending,
    Activated,
    Aborted,
    Expired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CoreRotationState {
    Pending,
    Confirmed,
    Expired,
}

/// The Delivery Service's view of a formation (OpenAPI `CircleStatus`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreCircleStatus {
    pub circle_id: String,
    pub state: CoreFormationState,
    pub roster_commitment: Vec<u8>,
    pub roster_size: u8,
    pub confirmations_received: u8,
    pub formation_id: String,
    pub expires_at: u64,
    pub formation_outcome: CoreFormationOutcome,
}

impl From<CircleStatus> for CoreCircleStatus {
    fn from(s: CircleStatus) -> Self {
        CoreCircleStatus {
            circle_id: s.circle_id.text(),
            state: match s.state {
                FormationState::Pending => CoreFormationState::Pending,
                FormationState::Active => CoreFormationState::Active,
                FormationState::Closed => CoreFormationState::Closed,
            },
            roster_commitment: s.roster_commitment.to_vec(),
            roster_size: s.roster_size,
            confirmations_received: s.confirmations_received,
            formation_id: s.formation_id.text(),
            expires_at: s.expires_at,
            formation_outcome: match s.formation_outcome {
                FormationOutcome::Pending => CoreFormationOutcome::Pending,
                FormationOutcome::Activated => CoreFormationOutcome::Activated,
                FormationOutcome::Aborted => CoreFormationOutcome::Aborted,
                FormationOutcome::Expired => CoreFormationOutcome::Expired,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreLogHead {
    pub state: CoreCircleState,
    pub head: u64,
    pub retention_floor: u64,
    pub minimum_retention_seconds: u64,
    pub closed_at: Option<u64>,
}

impl From<LogHead> for CoreLogHead {
    fn from(h: LogHead) -> Self {
        CoreLogHead {
            state: h.state.into(),
            head: h.head,
            retention_floor: h.retention_floor,
            minimum_retention_seconds: h.minimum_retention_seconds,
            closed_at: h.closed_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreAppendReceipt {
    pub message_id: String,
    pub sequence: u64,
    pub payload_sha256: Vec<u8>,
    pub stored_at: String,
}

impl From<AppendReceipt> for CoreAppendReceipt {
    fn from(r: AppendReceipt) -> Self {
        CoreAppendReceipt {
            message_id: r.message_id.text(),
            sequence: r.sequence,
            payload_sha256: r.payload_sha256.to_vec(),
            stored_at: r.stored_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreLogMessage {
    pub message_id: String,
    pub sender_member_id: String,
    pub sequence: u64,
    pub stored_at: String,
    pub payload: Vec<u8>,
}

impl From<LogMessage> for CoreLogMessage {
    fn from(m: LogMessage) -> Self {
        CoreLogMessage {
            message_id: m.message_id.text(),
            sender_member_id: m.sender_member_id.text(),
            sequence: m.sequence,
            stored_at: m.stored_at,
            payload: m.payload,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreMessagePage {
    pub messages: Vec<CoreLogMessage>,
    pub next_cursor: u64,
    pub head_at_read: u64,
    pub retention_floor_at_read: u64,
    pub has_more: bool,
    pub state_at_read: CoreCircleState,
    pub closed_at: Option<u64>,
}

impl From<MessagePage> for CoreMessagePage {
    fn from(p: MessagePage) -> Self {
        CoreMessagePage {
            messages: p.messages.into_iter().map(Into::into).collect(),
            next_cursor: p.next_cursor,
            head_at_read: p.head_at_read,
            retention_floor_at_read: p.retention_floor_at_read,
            has_more: p.has_more,
            state_at_read: p.state_at_read.into(),
            closed_at: p.closed_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreLeaveReceipt {
    pub circle_id: String,
    pub member_id: String,
    pub closed_at: u64,
    pub final_head: u64,
    pub departed_at: u64,
    pub receipt_expires_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreRotationStatus {
    pub member_id: String,
    pub old_key_id: String,
    pub new_key_id: String,
    pub state: CoreRotationState,
    pub created_at: String,
    pub expires_at: String,
    pub confirmed_at: Option<String>,
}

impl From<AuthorizationKeyRotationStatus> for CoreRotationStatus {
    fn from(s: AuthorizationKeyRotationStatus) -> Self {
        CoreRotationStatus {
            member_id: s.member_id.text(),
            old_key_id: s.old_key_id.text(),
            new_key_id: s.new_key_id.text(),
            state: match s.state {
                RotationState::Pending => CoreRotationState::Pending,
                RotationState::Confirmed => CoreRotationState::Confirmed,
                RotationState::Expired => CoreRotationState::Expired,
            },
            created_at: s.created_at,
            expires_at: s.expires_at,
            confirmed_at: s.confirmed_at,
        }
    }
}

/// The values of an offer a Circle pins (CP-0001 G.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CorePinnedOffer {
    pub max_retained_messages: u64,
    pub max_retained_payload_bytes: u64,
    pub data_requests_per_member_per_minute: u64,
    pub control_requests_per_member_per_minute: u64,
    pub new_appends_per_member_per_day: u64,
    pub retention_seconds: u64,
}

impl From<PinnedOffer> for CorePinnedOffer {
    fn from(o: PinnedOffer) -> Self {
        CorePinnedOffer {
            max_retained_messages: o.max_retained_messages,
            max_retained_payload_bytes: o.max_retained_payload_bytes,
            data_requests_per_member_per_minute: o.data_requests_per_member_per_minute,
            control_requests_per_member_per_minute: o.control_requests_per_member_per_minute,
            new_appends_per_member_per_day: o.new_appends_per_member_per_day,
            retention_seconds: o.retention_seconds,
        }
    }
}

impl From<CorePinnedOffer> for PinnedOffer {
    fn from(o: CorePinnedOffer) -> Self {
        PinnedOffer {
            max_retained_messages: o.max_retained_messages,
            max_retained_payload_bytes: o.max_retained_payload_bytes,
            data_requests_per_member_per_minute: o.data_requests_per_member_per_minute,
            control_requests_per_member_per_minute: o.control_requests_per_member_per_minute,
            new_appends_per_member_per_day: o.new_appends_per_member_per_day,
            retention_seconds: o.retention_seconds,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreCapabilityLimits {
    pub max_retained_messages: u64,
    pub max_retained_payload_bytes: u64,
    pub data_requests_per_member_per_minute: u64,
    pub control_requests_per_member_per_minute: u64,
    pub new_appends_per_member_per_day: u64,
    pub minimum_retention_seconds: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CorePushCapability {
    pub platforms: Vec<String>,
    pub modes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreIssuerKey {
    pub token_key_id: Vec<u8>,
    pub public_key: Vec<u8>,
    pub not_after: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreClientAdmission {
    pub required: Vec<String>,
    pub attesters: Vec<String>,
    pub issuer_keys: Vec<CoreIssuerKey>,
    pub max_tokens_per_request: u64,
    pub tokens_per_credential_per_day: u64,
    pub requests_per_minute: u64,
    pub new_circles_per_hour: u64,
}

/// A compatible Delivery Service's advertisement (checked against this
/// core's edition).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreCapabilities {
    pub limits: CoreCapabilityLimits,
    pub supported_optional_features: Vec<String>,
    pub push: Option<CorePushCapability>,
    pub max_live_circles: u64,
    pub client_admission: Option<CoreClientAdmission>,
    pub pinned_offer: CorePinnedOffer,
}

impl From<Capabilities> for CoreCapabilities {
    fn from(c: Capabilities) -> Self {
        let pinned_offer = c.pinned_offer().into();
        let l = c.limits;
        CoreCapabilities {
            limits: CoreCapabilityLimits {
                max_retained_messages: l.max_retained_messages,
                max_retained_payload_bytes: l.max_retained_payload_bytes,
                data_requests_per_member_per_minute: l.data_requests_per_member_per_minute,
                control_requests_per_member_per_minute: l.control_requests_per_member_per_minute,
                new_appends_per_member_per_day: l.new_appends_per_member_per_day,
                minimum_retention_seconds: l.minimum_retention_seconds,
            },
            supported_optional_features: c.supported_optional_features.into_iter().collect(),
            push: c.push.map(|p| CorePushCapability {
                platforms: p.platforms.into_iter().collect(),
                modes: p.modes.into_iter().collect(),
            }),
            max_live_circles: c.max_live_circles,
            client_admission: c.client_admission.map(|a| CoreClientAdmission {
                required: a.required,
                attesters: a.attesters.into_iter().collect(),
                issuer_keys: a
                    .issuer_keys
                    .into_iter()
                    .map(|k| CoreIssuerKey { token_key_id: k.token_key_id.to_vec(), public_key: k.public_key, not_after: k.not_after })
                    .collect(),
                max_tokens_per_request: a.max_tokens_per_request,
                tokens_per_credential_per_day: a.tokens_per_credential_per_day,
                requests_per_minute: a.requests_per_minute,
                new_circles_per_hour: a.new_circles_per_hour,
            }),
            pinned_offer,
        }
    }
}

/// What a successful call returns.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CoreReply {
    Capabilities { capabilities: CoreCapabilities },
    /// Provision (201/200), activation (202/200) or formation abort.
    CircleStatus { status: CoreCircleStatus, http_status: u16 },
    Head { head: CoreLogHead },
    /// `created` is true for 201, false for the replay of an identical Append.
    Appended { receipt: CoreAppendReceipt, created: bool },
    Page { page: CoreMessagePage },
    Left { receipt: CoreLeaveReceipt },
    PushRegistered { created: bool },
    PushUnregistered,
    Rotation { status: CoreRotationStatus },
    AdmissionTokens { token_key_id: Vec<u8>, blind_signatures: Vec<Vec<u8>> },
}

impl From<Reply> for CoreReply {
    fn from(r: Reply) -> Self {
        match r {
            Reply::Capabilities(c) => CoreReply::Capabilities { capabilities: (*c).into() },
            Reply::CircleStatus { status, http_status } => CoreReply::CircleStatus { status: status.into(), http_status },
            Reply::Head(h) => CoreReply::Head { head: h.into() },
            Reply::Appended { receipt, created } => CoreReply::Appended { receipt: receipt.into(), created },
            Reply::Page(p) => CoreReply::Page { page: p.into() },
            Reply::Left(r) => CoreReply::Left {
                receipt: CoreLeaveReceipt {
                    circle_id: r.circle_id.text(),
                    member_id: r.member_id.text(),
                    closed_at: r.closed_at,
                    final_head: r.final_head,
                    departed_at: r.departed_at,
                    receipt_expires_at: r.receipt_expires_at,
                },
            },
            Reply::PushRegistered { created } => CoreReply::PushRegistered { created },
            Reply::PushUnregistered => CoreReply::PushUnregistered,
            Reply::Rotation(s) => CoreReply::Rotation { status: s.into() },
            Reply::AdmissionTokens(t) => {
                CoreReply::AdmissionTokens { token_key_id: t.token_key_id.to_vec(), blind_signatures: t.blind_signatures }
            }
        }
    }
}

// MARK: Calls

/// One prepared exchange. Send [`CoreCall::request`] exactly once; a retry
/// is a new call (fresh nonce), except an Append, whose retry reuses the
/// same MessageID, payload and atHead.
#[derive(uniffi::Object)]
pub struct CoreCall {
    call: PreparedCall,
}

#[uniffi::export]
impl CoreCall {
    /// The OpenAPI operationId, e.g. `appendMessage`.
    pub fn operation_id(&self) -> String {
        self.call.operation.operation_id().to_string()
    }

    pub fn request(&self) -> CoreHttpRequest {
        self.call.request.clone().into()
    }

    /// The exact RFC 9421 signature base; empty for an unsigned request.
    /// Diagnostics and tests only.
    pub fn signature_base(&self) -> String {
        self.call.request.signature_base.clone()
    }

    /// Checks the answer against the wire contract and this request.
    pub fn complete(&self, result: CoreHttpResult) -> Result<CoreReply, CoreClientError> {
        Ok(self.call.complete(result.into())?.into())
    }
}

/// The core's CirclePost client for one participant-approved delivery
/// origin. `now` is the signing time in Unix seconds.
#[derive(uniffi::Object)]
pub struct CoreClient {
    client: CirclePostClient,
}

fn call(c: Result<PreparedCall, CirclePostError>) -> Result<Arc<CoreCall>, CoreClientError> {
    Ok(Arc::new(CoreCall { call: c? }))
}

/// Runs `f` with a credential over the platform's signer.
fn with_credential<T>(
    member_id: &str,
    signer: Arc<dyn AuthorizationSigner>,
    f: impl FnOnce(Credential<'_>) -> Result<T, CoreClientError>,
) -> Result<T, CoreClientError> {
    let member_id = id(member_id, "MemberID")?;
    let signer = Foreign::new(signer).map_err(invalid)?;
    f(Credential { member_id, signer: &signer })
}

#[uniffi::export]
impl CoreClient {
    #[uniffi::constructor]
    pub fn new(delivery_origin: String) -> Result<Arc<Self>, CoreClientError> {
        let origin = DeliveryOrigin::parse(&delivery_origin).map_err(|_| invalid("delivery origin"))?;
        Ok(Arc::new(Self { client: CirclePostClient::new(origin) }))
    }

    /// Public discovery; completion fails unless compatible with this core's edition.
    pub fn capabilities(&self, now: u64) -> Result<Arc<CoreCall>, CoreClientError> {
        call(self.client.capabilities(now, &mut OsRng))
    }

    /// `PUT /v1/formations/{formationID}` (CP-FP-001 §6.1).
    #[allow(clippy::too_many_arguments)]
    pub fn provision_circle(
        &self,
        formation_id: String,
        body: Vec<u8>,
        member_id: String,
        signer: Arc<dyn AuthorizationSigner>,
        pinned_circle_id: Option<String>,
        admission_token: Option<String>,
        now: u64,
    ) -> Result<Arc<CoreCall>, CoreClientError> {
        let formation = id(&formation_id, "FormationID")?;
        let pinned = pinned_circle_id.map(|c| id(&c, "CircleID")).transpose()?;
        with_credential(&member_id, signer, |c| {
            call(self.client.provision_circle(formation, body, c, pinned, admission_token.as_deref(), now, &mut OsRng))
        })
    }

    /// `POST /v1/formations/{formationID}/activation`.
    #[allow(clippy::too_many_arguments)]
    pub fn confirm_activation(
        &self,
        formation_id: String,
        body: Vec<u8>,
        member_id: String,
        signer: Arc<dyn AuthorizationSigner>,
        pinned_circle_id: Option<String>,
        admission_token: Option<String>,
        now: u64,
    ) -> Result<Arc<CoreCall>, CoreClientError> {
        let formation = id(&formation_id, "FormationID")?;
        let pinned = pinned_circle_id.map(|c| id(&c, "CircleID")).transpose()?;
        with_credential(&member_id, signer, |c| {
            call(self.client.confirm_activation(formation, body, c, pinned, admission_token.as_deref(), now, &mut OsRng))
        })
    }

    /// `POST /v1/formations/{formationID}/formation-abort`.
    pub fn abort_formation(
        &self,
        formation_id: String,
        body: Vec<u8>,
        member_id: String,
        signer: Arc<dyn AuthorizationSigner>,
        pinned_circle_id: Option<String>,
        now: u64,
    ) -> Result<Arc<CoreCall>, CoreClientError> {
        let formation = id(&formation_id, "FormationID")?;
        let pinned = pinned_circle_id.map(|c| id(&c, "CircleID")).transpose()?;
        with_credential(&member_id, signer, |c| call(self.client.abort_formation(formation, body, c, pinned, now, &mut OsRng)))
    }

    /// `POST /v1/admission/tokens` (CP-CA-001 §4), unsigned.
    pub fn issue_admission_tokens(&self, body: Vec<u8>, now: u64) -> Result<Arc<CoreCall>, CoreClientError> {
        call(self.client.issue_admission_tokens(body, now, &mut OsRng))
    }

    /// Reads the log head; with `pinned_offer` its retention must match.
    pub fn head(
        &self,
        circle_id: String,
        member_id: String,
        signer: Arc<dyn AuthorizationSigner>,
        pinned_offer: Option<CorePinnedOffer>,
        now: u64,
    ) -> Result<Arc<CoreCall>, CoreClientError> {
        let circle = id(&circle_id, "CircleID")?;
        with_credential(&member_id, signer, |c| call(self.client.head(circle, c, pinned_offer.map(Into::into), now, &mut OsRng)))
    }

    /// Conditional Append of one opaque record after `at_head`.
    #[allow(clippy::too_many_arguments)]
    pub fn append(
        &self,
        circle_id: String,
        at_head: u64,
        message_id: String,
        payload: Vec<u8>,
        member_id: String,
        signer: Arc<dyn AuthorizationSigner>,
        now: u64,
    ) -> Result<Arc<CoreCall>, CoreClientError> {
        let circle = id(&circle_id, "CircleID")?;
        let message = MessageId::parse(&message_id).map_err(|_| invalid("MessageID"))?;
        with_credential(&member_id, signer, |c| call(self.client.append(circle, at_head, message, payload, c, now, &mut OsRng)))
    }

    /// Non-destructive Fetch after `after`.
    pub fn fetch(
        &self,
        circle_id: String,
        after: u64,
        limit: Option<u64>,
        member_id: String,
        signer: Arc<dyn AuthorizationSigner>,
        now: u64,
    ) -> Result<Arc<CoreCall>, CoreClientError> {
        let circle = id(&circle_id, "CircleID")?;
        with_credential(&member_id, signer, |c| call(self.client.fetch(circle, after, limit, c, now, &mut OsRng)))
    }

    /// Leaves the Circle, closing it for all Members (CP-CL-001).
    pub fn leave(&self, circle_id: String, member_id: String, signer: Arc<dyn AuthorizationSigner>, now: u64) -> Result<Arc<CoreCall>, CoreClientError> {
        let circle = id(&circle_id, "CircleID")?;
        with_credential(&member_id, signer, |c| call(self.client.leave(circle, c, now, &mut OsRng)))
    }

    pub fn register_push_subscription(
        &self,
        circle_id: String,
        subscription_id: String,
        body: Vec<u8>,
        member_id: String,
        signer: Arc<dyn AuthorizationSigner>,
        now: u64,
    ) -> Result<Arc<CoreCall>, CoreClientError> {
        let circle = id(&circle_id, "CircleID")?;
        let subscription = id(&subscription_id, "subscription ID")?;
        with_credential(&member_id, signer, |c| {
            call(self.client.register_push_subscription(circle, subscription, body, c, now, &mut OsRng))
        })
    }

    pub fn unregister_push_subscription(
        &self,
        circle_id: String,
        subscription_id: String,
        member_id: String,
        signer: Arc<dyn AuthorizationSigner>,
        now: u64,
    ) -> Result<Arc<CoreCall>, CoreClientError> {
        let circle = id(&circle_id, "CircleID")?;
        let subscription = id(&subscription_id, "subscription ID")?;
        with_credential(&member_id, signer, |c| call(self.client.unregister_push_subscription(circle, subscription, c, now, &mut OsRng)))
    }

    /// Registers a replacement key, signed with the current key (`signer`).
    pub fn register_key_rotation(
        &self,
        circle_id: String,
        new_key_id: String,
        body: Vec<u8>,
        member_id: String,
        signer: Arc<dyn AuthorizationSigner>,
        now: u64,
    ) -> Result<Arc<CoreCall>, CoreClientError> {
        let circle = id(&circle_id, "CircleID")?;
        let new_key = id(&new_key_id, "keyID")?;
        with_credential(&member_id, signer, |c| call(self.client.register_key_rotation(circle, new_key, body, c, now, &mut OsRng)))
    }

    /// Confirms a rotation; `signer` is the NEW key.
    pub fn confirm_key_rotation(
        &self,
        circle_id: String,
        member_id: String,
        signer: Arc<dyn AuthorizationSigner>,
        now: u64,
    ) -> Result<Arc<CoreCall>, CoreClientError> {
        let circle = id(&circle_id, "CircleID")?;
        with_credential(&member_id, signer, |c| call(self.client.confirm_key_rotation(circle, c, now, &mut OsRng)))
    }
}
