//! Typed, sans-I/O CirclePost V1 client for one pinned delivery origin.
//!
//! Each call is prepared as a [`PreparedCall`]: the exact request (signed
//! with a fresh nonce for a protected operation) and the checks its answer
//! must pass. The caller sends the request with any transport and hands the
//! result back to [`PreparedCall::complete`]. The core never retries: after
//! an error with [`CirclePostError::outcome_unknown`] the caller retries
//! explicitly, and an Append retry MUST reuse the same MessageID, payload
//! and atHead (CP-AP-001 §9).

use sha2::{Digest, Sha256};

use crate::encoding::{base64url, CircleId, DeliveryOrigin, FormationId, Id16, KeyId, MemberId, MessageId, SignatureNonce};
use crate::http::{HttpRequest, HttpResponse, TransportFailure};
use crate::model::{
    AdmissionTokenResponse, AppendReceipt, AuthorizationKeyRotationStatus, Capabilities, CircleStatus, FormationState,
    LeaveReceipt, LogHead, MessagePage, PinnedOffer,
};
use crate::operation::{Operation, RequestContent};
use crate::response::{validate, CirclePostError};
use crate::rng::Rng;
use crate::signing::{sign_operation, AuthorizationSigner, SignatureParams, REQUEST_CACHE_CONTROL};

pub const ADMISSION_TOKEN_HEADER: &str = "CirclePost-Admission-Token";
const MAX_CONTROL_BODY: usize = 16_384;
const MAX_PAYLOAD: usize = 65_536;
const SEQUENCE_MAX: u64 = 18_446_744_073_709_551_614;

/// A Member's Circle-scoped authorization credential.
#[derive(Clone, Copy)]
pub struct Credential<'a> {
    pub member_id: MemberId,
    pub signer: &'a dyn AuthorizationSigner,
}

/// What a successful call returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Capabilities(Box<Capabilities>),
    /// Provision (201 created / 200 replay), activation (202 still pending /
    /// 200) or formation abort.
    CircleStatus { status: CircleStatus, http_status: u16 },
    Head(LogHead),
    /// `created` is true for 201, false for the replay of an identical Append.
    Appended { receipt: AppendReceipt, created: bool },
    Page(MessagePage),
    Left(LeaveReceipt),
    /// `created` is true for 201, false on replay (200).
    PushRegistered { created: bool },
    PushUnregistered,
    Rotation(AuthorizationKeyRotationStatus),
    AdmissionTokens(AdmissionTokenResponse),
}

/// The checks a response must pass beyond the wire contract.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Expect {
    Capabilities,
    CircleStatus { formation_id: FormationId, pinned: Option<CircleId>, activation: bool },
    Head { pinned_offer: Option<PinnedOffer> },
    Append { message_id: MessageId, payload_sha256: [u8; 32], at_head: u64 },
    Fetch { after: u64, limit: Option<u64> },
    Leave { circle_id: CircleId, member_id: MemberId },
    PushRegistered,
    PushUnregistered,
    Rotation { member_id: MemberId, new_key_id: KeyId },
    AdmissionTokens,
}

/// One prepared exchange: the request to send and how to read its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedCall {
    pub operation: Operation,
    pub request: HttpRequest,
    expect: Expect,
}

impl PreparedCall {
    /// Interprets the transport's result for this request.
    pub fn complete(&self, result: Result<HttpResponse, TransportFailure>) -> Result<Reply, CirclePostError> {
        let response = result.map_err(CirclePostError::Transport)?;
        let op = &self.operation;
        let validated = validate(&response, op)?;
        let inconsistent = |reason: &str| CirclePostError::InconsistentResponse(reason.to_string());
        match &self.expect {
            Expect::Capabilities => Ok(Reply::Capabilities(Box::new(validated.decode(op)?))),
            Expect::CircleStatus { formation_id, pinned, activation } => {
                let status: CircleStatus = validated.decode(op)?;
                if status.formation_id != *formation_id {
                    return Err(inconsistent("CircleStatus for another formation"));
                }
                if let Some(pinned) = pinned {
                    if status.circle_id != *pinned {
                        return Err(CirclePostError::CircleIdConflict { pinned: *pinned, received: status.circle_id });
                    }
                }
                if *activation && validated.status == 202 && status.state != FormationState::Pending {
                    return Err(inconsistent("202 for a Circle that is not pending"));
                }
                Ok(Reply::CircleStatus { status, http_status: validated.status })
            }
            Expect::Head { pinned_offer } => {
                let head: LogHead = validated.decode(op)?;
                if pinned_offer.is_some_and(|p| p.retention_seconds != head.minimum_retention_seconds) {
                    return Err(inconsistent("retention differs from the pinned offer"));
                }
                Ok(Reply::Head(head))
            }
            Expect::Append { message_id, payload_sha256, at_head } => {
                let receipt: AppendReceipt = validated.decode(op)?;
                if receipt.message_id != *message_id {
                    return Err(inconsistent("receipt for another MessageID"));
                }
                if receipt.payload_sha256 != *payload_sha256 {
                    return Err(inconsistent("receipt digest does not match the payload"));
                }
                if receipt.sequence != at_head + 1 {
                    return Err(inconsistent("receipt sequence is not atHead + 1"));
                }
                Ok(Reply::Appended { receipt, created: validated.status == 201 })
            }
            Expect::Fetch { after, limit } => {
                let page: MessagePage = validated.decode(op)?;
                check_page(&page, *after, *limit)?;
                Ok(Reply::Page(page))
            }
            Expect::Leave { circle_id, member_id } => {
                let receipt: LeaveReceipt = validated.decode(op)?;
                if receipt.circle_id != *circle_id || receipt.member_id != *member_id {
                    return Err(inconsistent("LeaveReceipt for another Circle or Member"));
                }
                Ok(Reply::Left(receipt))
            }
            Expect::PushRegistered => Ok(Reply::PushRegistered { created: validated.status == 201 }),
            Expect::PushUnregistered => Ok(Reply::PushUnregistered),
            Expect::Rotation { member_id, new_key_id } => {
                let status: AuthorizationKeyRotationStatus = validated.decode(op)?;
                if status.member_id != *member_id || status.new_key_id != *new_key_id {
                    return Err(inconsistent("rotation status for another Member or key"));
                }
                Ok(Reply::Rotation(status))
            }
            Expect::AdmissionTokens => Ok(Reply::AdmissionTokens(validated.decode(op)?)),
        }
    }
}

/// Checks a page against the request it answers (CP-0001 §6.2, G.2).
pub fn check_page(page: &MessagePage, after: u64, limit: Option<u64>) -> Result<(), CirclePostError> {
    let fail = |reason: &str| Err(CirclePostError::InconsistentResponse(format!("MessagePage: {reason}")));
    if after > page.head_at_read {
        return fail("after beyond headAtRead");
    }
    if page.retention_floor_at_read > after.saturating_add(1) {
        return fail("floor beyond cursor");
    }
    if page.retention_floor_at_read > page.head_at_read.saturating_add(1) {
        return fail("floor beyond head + 1");
    }
    let row_limit = limit.unwrap_or(100).min(100) as usize;
    if page.messages.len() > row_limit {
        return fail("more rows than requested");
    }
    match (page.messages.first(), page.messages.last()) {
        (Some(first), Some(last)) => {
            if first.sequence != after + 1 {
                return fail("does not start at after + 1");
            }
            if last.sequence > page.head_at_read {
                return fail("row beyond headAtRead");
            }
        }
        _ => {
            if page.next_cursor != after {
                return fail("empty page cursor");
            }
            if after != page.head_at_read {
                return fail("empty page before head");
            }
        }
    }
    if page.has_more != (page.next_cursor < page.head_at_read) {
        return fail("hasMore");
    }
    if page.messages.iter().map(|m| m.payload.len()).sum::<usize>() > 524_288 {
        return fail("payload bytes");
    }
    if page.messages.windows(2).any(|w| w[1].stored_at < w[0].stored_at) {
        return fail("storedAt decreases");
    }
    Ok(())
}

/// The client for one pinned origin. Holds no state between calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CirclePostClient {
    pub origin: DeliveryOrigin,
    /// Signature lifetime in seconds, 1..=300.
    pub signature_lifetime: u64,
}

impl CirclePostClient {
    pub fn new(origin: DeliveryOrigin) -> Self {
        CirclePostClient { origin, signature_lifetime: 300 }
    }

    /// Prepares the exact request for an operation: unsigned discovery or
    /// issuance, or a protected request signed at `now` with a fresh nonce.
    /// `admission_token` is a CP-CA-001 type 2 token for provision or
    /// activation, sent outside the signature (CP-CA-001 §3).
    pub fn prepare(
        &self,
        operation: &Operation,
        credential: Option<Credential<'_>>,
        admission_token: Option<&str>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<HttpRequest, CirclePostError> {
        check_request_bounds(operation)?;
        let invalid = |e: String| CirclePostError::InvalidRequest(e);
        let mut request = if operation.is_protected() {
            let credential =
                credential.ok_or_else(|| invalid(format!("{} requires a credential", operation.operation_id())))?;
            let params = SignatureParams {
                created: now,
                expires: now + self.signature_lifetime,
                nonce: SignatureNonce::random(rng),
            };
            sign_operation(operation, &self.origin, &credential.member_id, credential.signer, params)
                .map_err(|e| invalid(e.to_string()))?
        } else {
            let target = operation.target().map_err(|e| invalid(e.to_string()))?;
            let content = operation.content();
            let mut headers = vec![("Cache-Control".to_string(), REQUEST_CACHE_CONTROL.to_string())];
            if let Some(media) = content.media_type() {
                headers.push(("Content-Type".into(), media.into()));
            }
            HttpRequest {
                method: operation.method().into(),
                target_uri: target.uri(&self.origin),
                headers,
                body: content.bytes().map(<[u8]>::to_vec),
                response_limit: operation.response_limit(),
                signature_base: String::new(),
            }
        };
        if let Some(token) = admission_token {
            if !operation.accepts_admission_token() {
                return Err(invalid(format!("{} carries no admission token", operation.operation_id())));
            }
            let ok = token.len() == 472 && base64url::decode_len(token, 354).is_some_and(|t| t[..2] == [0, 2]);
            if !ok {
                return Err(invalid("not a type 2 admission token".into()));
            }
            request.headers.push((ADMISSION_TOKEN_HEADER.into(), token.into()));
        }
        Ok(request)
    }

    fn call(
        &self,
        operation: Operation,
        expect: Expect,
        credential: Option<Credential<'_>>,
        admission_token: Option<&str>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<PreparedCall, CirclePostError> {
        let request = self.prepare(&operation, credential, admission_token, now, rng)?;
        Ok(PreparedCall { operation, request, expect })
    }

    /// Public discovery. Completion fails unless the Delivery Service is
    /// compatible with this core's edition (CP-0001 G.3).
    pub fn capabilities(&self, now: u64, rng: &mut dyn Rng) -> Result<PreparedCall, CirclePostError> {
        self.call(Operation::GetCapabilities, Expect::Capabilities, None, None, now, rng)
    }

    /// `PUT /v1/formations/{formationID}` (CP-FP-001 §6.1). With `pinned`,
    /// a different CircleID in the answer is a sticky conflict.
    #[allow(clippy::too_many_arguments)]
    pub fn provision_circle(
        &self,
        formation_id: FormationId,
        body: Vec<u8>,
        credential: Credential<'_>,
        pinned: Option<CircleId>,
        admission_token: Option<&str>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<PreparedCall, CirclePostError> {
        let expect = Expect::CircleStatus { formation_id, pinned, activation: false };
        self.call(Operation::ProvisionCircle { formation_id, body }, expect, Some(credential), admission_token, now, rng)
    }

    /// `POST /v1/formations/{formationID}/activation`.
    #[allow(clippy::too_many_arguments)]
    pub fn confirm_activation(
        &self,
        formation_id: FormationId,
        body: Vec<u8>,
        credential: Credential<'_>,
        pinned: Option<CircleId>,
        admission_token: Option<&str>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<PreparedCall, CirclePostError> {
        let expect = Expect::CircleStatus { formation_id, pinned, activation: true };
        let op = Operation::ConfirmCircleActivation { formation_id, body };
        self.call(op, expect, Some(credential), admission_token, now, rng)
    }

    /// `POST /v1/formations/{formationID}/formation-abort`.
    pub fn abort_formation(
        &self,
        formation_id: FormationId,
        body: Vec<u8>,
        credential: Credential<'_>,
        pinned: Option<CircleId>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<PreparedCall, CirclePostError> {
        let expect = Expect::CircleStatus { formation_id, pinned, activation: false };
        self.call(Operation::AbortCircleFormation { formation_id, body }, expect, Some(credential), None, now, rng)
    }

    /// `POST /v1/admission/tokens` (CP-CA-001 §4): `body` is the canonical
    /// issuance request.
    pub fn issue_admission_tokens(&self, body: Vec<u8>, now: u64, rng: &mut dyn Rng) -> Result<PreparedCall, CirclePostError> {
        self.call(Operation::IssueAdmissionTokens { body }, Expect::AdmissionTokens, None, None, now, rng)
    }

    /// Reads the log head. With `pinned_offer`, the head's retention must
    /// equal the pinned R (CP-0001 G.3).
    pub fn head(
        &self,
        circle_id: CircleId,
        credential: Credential<'_>,
        pinned_offer: Option<PinnedOffer>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<PreparedCall, CirclePostError> {
        self.call(Operation::GetCircleHead { circle_id }, Expect::Head { pinned_offer }, Some(credential), None, now, rng)
    }

    /// Conditional Append of one opaque record after `at_head`.
    #[allow(clippy::too_many_arguments)]
    pub fn append(
        &self,
        circle_id: CircleId,
        at_head: u64,
        message_id: MessageId,
        payload: Vec<u8>,
        credential: Credential<'_>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<PreparedCall, CirclePostError> {
        let payload_sha256: [u8; 32] = Sha256::digest(&payload).into();
        let expect = Expect::Append { message_id, payload_sha256, at_head };
        let op = Operation::AppendMessage { circle_id, at_head, message_id, payload };
        self.call(op, expect, Some(credential), None, now, rng)
    }

    /// Non-destructive Fetch after `after`; the page is checked against the
    /// request. A cursor behind the floor completes as a Problem with
    /// `circlepost.cursor_expired`.
    pub fn fetch(
        &self,
        circle_id: CircleId,
        after: u64,
        limit: Option<u64>,
        credential: Credential<'_>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<PreparedCall, CirclePostError> {
        let op = Operation::FetchMessages { circle_id, after, limit };
        self.call(op, Expect::Fetch { after, limit }, Some(credential), None, now, rng)
    }

    /// Leaves the Circle, closing it for all Members (CP-CL-001).
    pub fn leave(&self, circle_id: CircleId, credential: Credential<'_>, now: u64, rng: &mut dyn Rng) -> Result<PreparedCall, CirclePostError> {
        let expect = Expect::Leave { circle_id, member_id: credential.member_id };
        self.call(Operation::LeaveCircle { circle_id }, expect, Some(credential), None, now, rng)
    }

    pub fn register_push_subscription(
        &self,
        circle_id: CircleId,
        subscription_id: Id16,
        body: Vec<u8>,
        credential: Credential<'_>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<PreparedCall, CirclePostError> {
        let op = Operation::RegisterPushSubscription { circle_id, subscription_id, body };
        self.call(op, Expect::PushRegistered, Some(credential), None, now, rng)
    }

    pub fn unregister_push_subscription(
        &self,
        circle_id: CircleId,
        subscription_id: Id16,
        credential: Credential<'_>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<PreparedCall, CirclePostError> {
        let op = Operation::UnregisterPushSubscription { circle_id, subscription_id };
        self.call(op, Expect::PushUnregistered, Some(credential), None, now, rng)
    }

    /// Registers a replacement authorization key, signed with the current key.
    pub fn register_key_rotation(
        &self,
        circle_id: CircleId,
        new_key_id: KeyId,
        body: Vec<u8>,
        credential: Credential<'_>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<PreparedCall, CirclePostError> {
        let member_id = credential.member_id;
        let op = Operation::RegisterAuthorizationKeyRotation { circle_id, member_id, new_key_id, body };
        self.call(op, Expect::Rotation { member_id, new_key_id }, Some(credential), None, now, rng)
    }

    /// Confirms a rotation. `credential` carries the NEW key: the signed
    /// keyid must equal the path's newKeyID (CP-AP-001 §13).
    pub fn confirm_key_rotation(
        &self,
        circle_id: CircleId,
        credential: Credential<'_>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Result<PreparedCall, CirclePostError> {
        let member_id = credential.member_id;
        let new_key_id = credential.signer.key_id();
        let op = Operation::ConfirmAuthorizationKeyRotation { circle_id, member_id, new_key_id };
        self.call(op, Expect::Rotation { member_id, new_key_id }, Some(credential), None, now, rng)
    }
}

fn check_request_bounds(operation: &Operation) -> Result<(), CirclePostError> {
    let invalid = |m: &str| Err(CirclePostError::InvalidRequest(m.to_string()));
    match operation.content() {
        RequestContent::None => {}
        RequestContent::Json(b) if b.len() > MAX_CONTROL_BODY => return invalid("control body exceeds 16384 octets"),
        RequestContent::Json(_) => {}
        RequestContent::OctetStream(p) if !(1..=MAX_PAYLOAD).contains(&p.len()) => {
            return invalid("Append payload must be 1..65536 octets")
        }
        RequestContent::OctetStream(_) => {}
    }
    if let Operation::AppendMessage { at_head, .. } = operation {
        if *at_head >= SEQUENCE_MAX {
            return invalid("atHead leaves no assignable sequence");
        }
    }
    Ok(())
}
