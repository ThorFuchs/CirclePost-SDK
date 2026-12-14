//! The core's Core/Pull session machine over the FFI (SDK-D21 §3, S16b-2).
//!
//! A platform driver holds one [`CoreSession`] per active Circle. It starts
//! a [`SessionCommand`] and gets a [`SessionStep`]: a request to send, or the
//! finished [`SessionCompletion`]. It sends the request exactly once with its
//! own transport (URLSession, OkHttp) and passes the answer to
//! [`CoreSession::on_response`]. There is no async across the boundary.
//!
//! Signing stays on the platform (owner decision 2026-12-14): the core
//! builds the RFC 9421 signature base and calls the platform's
//! [`AuthorizationSigner`], so the private key never enters Rust memory.

// UniFFI passes errors by value (no Box), and the CirclePost case carries the
// whole problem record.
#![allow(clippy::result_large_err)]

use std::sync::{Arc, Mutex};

use circlepost_core::encoding::Id16;
use circlepost_core::http::{HttpRequest, HttpResponse, TransportFailure};
use circlepost_core::rng::OsRng;
use circlepost_core::session::{Command, Completion, Keys, LeaveOutcome, SendOutcome, Session, SessionError, Step};
use circlepost_core::signing::SigningError;
use circlepost_core::{CirclePostClient, CirclePostError, Credential, DeliveryOrigin, KeyId, RequestId};
use circlepost_mls::session_engine::SessionEngine;
use circlepost_mls::CircleMls;

// MARK: Signing

/// Why the platform could not sign.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum SignerError {
    /// The key store refused or failed (locked device, missing key, …).
    #[error("key store: {detail}")]
    KeyStore { detail: String },
}

/// A Circle-membership authorization key held by the platform (Keychain,
/// Android Keystore). Implemented in Swift or Kotlin.
#[uniffi::export(with_foreign)]
pub trait AuthorizationSigner: Send + Sync {
    /// The keyID registered for this key (16 octets, base64url).
    fn key_id(&self) -> String;
    /// The 64-octet Ed25519 signature over `message`.
    fn sign(&self, message: Vec<u8>) -> Result<Vec<u8>, SignerError>;
}

pub(crate) struct Foreign {
    key_id: KeyId,
    signer: Arc<dyn AuthorizationSigner>,
}

impl Foreign {
    pub(crate) fn new(signer: Arc<dyn AuthorizationSigner>) -> Result<Self, &'static str> {
        let key_id = Id16::parse(&signer.key_id()).map_err(|_| "keyID is not 16 octets of base64url")?;
        Ok(Self { key_id, signer })
    }
}

impl circlepost_core::AuthorizationSigner for Foreign {
    fn key_id(&self) -> KeyId {
        self.key_id
    }

    fn sign(&self, message: &[u8]) -> Result<[u8; 64], SigningError> {
        let signature = self.signer.sign(message.to_vec()).map_err(|e| SigningError::KeyStore(e.to_string()))?;
        signature.try_into().map_err(|_| SigningError::KeyStore("signature is not 64 octets".into()))
    }
}

// MARK: HTTP values

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreHttpHeader {
    pub name: String,
    pub value: String,
}

/// A ready-to-send request. Send it exactly once: no redirects, caches,
/// cookies, added credentials, retries or content decoding; stop reading
/// once the body exceeds `response_limit` octets.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreHttpRequest {
    pub method: String,
    pub target_uri: String,
    pub headers: Vec<CoreHttpHeader>,
    pub body: Option<Vec<u8>>,
    pub response_limit: u64,
}

impl From<HttpRequest> for CoreHttpRequest {
    fn from(r: HttpRequest) -> Self {
        CoreHttpRequest {
            method: r.method,
            target_uri: r.target_uri,
            headers: r.headers.into_iter().map(|(name, value)| CoreHttpHeader { name, value }).collect(),
            body: r.body,
            response_limit: r.response_limit as u64,
        }
    }
}

/// A raw response as received; repeated fields may be passed separately.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreHttpResponse {
    pub status: u16,
    pub headers: Vec<CoreHttpHeader>,
    pub body: Vec<u8>,
}

/// Failures below CirclePost. None of them says whether a mutating request
/// was applied.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CoreTransportFailure {
    Network { message: String },
    ResponseTooLarge { limit: u64 },
    ResponseHeadersTooLarge,
    InvalidRequest { message: String },
}

/// What the transport made of one request.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CoreHttpResult {
    Response { response: CoreHttpResponse },
    Failure { failure: CoreTransportFailure },
}

impl From<CoreHttpResult> for Result<HttpResponse, TransportFailure> {
    fn from(r: CoreHttpResult) -> Self {
        match r {
            CoreHttpResult::Response { response } => {
                Ok(HttpResponse::new(response.status, response.headers.into_iter().map(|h| (h.name, h.value)), response.body))
            }
            CoreHttpResult::Failure { failure } => Err(match failure {
                CoreTransportFailure::Network { message } => TransportFailure::Network(message),
                CoreTransportFailure::ResponseTooLarge { limit } => {
                    TransportFailure::ResponseTooLarge { limit: usize::try_from(limit).unwrap_or(usize::MAX) }
                }
                CoreTransportFailure::ResponseHeadersTooLarge => TransportFailure::ResponseHeadersTooLarge,
                CoreTransportFailure::InvalidRequest { message } => TransportFailure::InvalidRequest(message),
            }),
        }
    }
}

// MARK: Commands, steps, completions

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SessionCommand {
    /// Fetch every entry after the cursor up to the observed head and
    /// integrate them in order.
    Pull,
    /// Pull to the head, prepare one application record there, send it once.
    Send { plaintext: Vec<u8>, intent_ref: Option<String> },
    /// Pull to the head, prepare an empty-proposal self-update Commit, send it once.
    SelfUpdate,
    /// Send the unresolved prepared record again, exactly as prepared.
    ResumePending,
    /// Leave the Circle, closing it for every Member.
    Leave,
    /// Rotate the authorization key; pass the retained new key as `next`.
    RotateKey { new_public_key: Vec<u8> },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SessionSendOutcome {
    /// Stored at `sequence`; the own echo is integrated.
    Accepted { message_id: String, sequence: u64 },
    /// Another record took the slot; this record is void.
    NotAccepted { message_id: String },
    /// Unknown outcome or echo not integrated yet; `ResumePending` sends the
    /// same record again.
    Pending { message_id: String, reason: String, retry_after: Option<u64> },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SessionCompletion {
    Pulled { integrated: u64, cursor: u64, head_at_read: u64, blocked: Option<String>, closed_at: Option<u64> },
    Sent { outcome: SessionSendOutcome },
    NothingPending,
    /// The Circle is closed; the engine is closed at `final_head`.
    Left { closed_at: u64, final_head: u64, departed_at: u64, receipt_expires_at: u64 },
    /// Leave outcome unknown; the intent stays durable: start `Leave` again.
    LeavePending { reason: String, retry_after: Option<u64> },
    /// The rotation is confirmed: sign with the new key from now on.
    Rotated { new_key_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SessionStep {
    /// Send `request` exactly once; pass the answer with the same `id`.
    Send { id: u64, request: CoreHttpRequest },
    Done { completion: SessionCompletion },
    /// An answer to a request that is not in flight (duplicate or stale).
    Ignored,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum SessionException {
    #[error("a prepared record is pending: {message_id}")]
    PendingRecord { message_id: String },
    #[error("refused: {http_status} {code}")]
    Refused { http_status: u16, code: String },
    #[error("blocked: {reason}")]
    Blocked { reason: String },
    #[error("closed at {final_head:?}")]
    Closed { final_head: Option<u64> },
    #[error("leaving")]
    Leaving,
    #[error("rotation to {new_key_id} expired")]
    RotationExpired { new_key_id: String },
    #[error("another command is in progress")]
    Busy,
    #[error("no new key for the rotation")]
    MissingNewKey,
    #[error("engine: {detail}")]
    Engine { detail: String },
    /// A CirclePost error, as the core's `CirclePostError`; `outcome_unknown`
    /// says whether a mutating request may have been applied.
    #[error("CirclePost: {detail}")]
    CirclePost { detail: String, error: CirclePostFailure, outcome_unknown: bool },
    #[error("invalid input: {detail}")]
    InvalidInput { detail: String },
}

/// RFC 9457 problem details with the CirclePost extension members.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CoreProblem {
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

/// The core's `CirclePostError`, case by case.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CirclePostFailure {
    Problem { problem: CoreProblem, retry_after_seconds: Option<u64> },
    UntrustedResponse { reason: String },
    Transport { failure: CoreTransportFailure },
    InconsistentResponse { reason: String },
    InvalidRequest { reason: String },
    CircleIdConflict { pinned: String, received: String },
}

fn transport_failure(f: TransportFailure) -> CoreTransportFailure {
    match f {
        TransportFailure::Network(message) => CoreTransportFailure::Network { message },
        TransportFailure::ResponseTooLarge { limit } => CoreTransportFailure::ResponseTooLarge { limit: limit as u64 },
        TransportFailure::ResponseHeadersTooLarge => CoreTransportFailure::ResponseHeadersTooLarge,
        TransportFailure::InvalidRequest(message) => CoreTransportFailure::InvalidRequest { message },
    }
}

fn invalid(message: &str) -> SessionException {
    SessionException::InvalidInput { detail: message.into() }
}

impl From<SessionError> for SessionException {
    fn from(e: SessionError) -> Self {
        match e {
            SessionError::PendingRecord { message_id } => SessionException::PendingRecord { message_id },
            SessionError::Refused { http_status, code } => SessionException::Refused { http_status, code },
            SessionError::Blocked(reason) => SessionException::Blocked { reason },
            SessionError::Closed { final_head } => SessionException::Closed { final_head },
            SessionError::Leaving => SessionException::Leaving,
            SessionError::RotationExpired { new_key_id } => SessionException::RotationExpired { new_key_id: new_key_id.text() },
            SessionError::Busy => SessionException::Busy,
            SessionError::MissingNewKey => SessionException::MissingNewKey,
            SessionError::Engine(e) => SessionException::Engine { detail: e.to_string() },
            SessionError::CirclePost(e) => circlepost(e),
        }
    }
}

/// The core's error, case by case, with its text and whether a mutating
/// request may have been applied.
pub(crate) fn failure(e: CirclePostError) -> (String, CirclePostFailure, bool) {
    let detail = e.to_string();
    let outcome_unknown = e.outcome_unknown();
    let error = match e {
        CirclePostError::Problem { problem, retry_after_seconds } => {
            let p = *problem;
            CirclePostFailure::Problem {
                problem: CoreProblem {
                    problem_type: p.problem_type,
                    title: p.title,
                    status: p.status,
                    code: p.code,
                    detail: p.detail,
                    request_id: p.request_id,
                    requested_cursor: p.requested_cursor,
                    retention_floor: p.retention_floor,
                    head: p.head,
                },
                retry_after_seconds,
            }
        }
        CirclePostError::UntrustedResponse(reason) => CirclePostFailure::UntrustedResponse { reason },
        CirclePostError::Transport(f) => CirclePostFailure::Transport { failure: transport_failure(f) },
        CirclePostError::InconsistentResponse(reason) => CirclePostFailure::InconsistentResponse { reason },
        CirclePostError::InvalidRequest(reason) => CirclePostFailure::InvalidRequest { reason },
        CirclePostError::CircleIdConflict { pinned, received } => {
            CirclePostFailure::CircleIdConflict { pinned: pinned.text(), received: received.text() }
        }
    };
    (detail, error, outcome_unknown)
}

fn circlepost(e: CirclePostError) -> SessionException {
    let (detail, error, outcome_unknown) = failure(e);
    SessionException::CirclePost { detail, error, outcome_unknown }
}

fn completion(c: Completion) -> SessionCompletion {
    match c {
        Completion::Pulled(p) => SessionCompletion::Pulled {
            integrated: p.integrated,
            cursor: p.cursor,
            head_at_read: p.head_at_read,
            blocked: p.blocked,
            closed_at: p.closed_at,
        },
        Completion::Sent(o) => SessionCompletion::Sent {
            outcome: match o {
                SendOutcome::Accepted { message_id, sequence } => SessionSendOutcome::Accepted { message_id, sequence },
                SendOutcome::NotAccepted { message_id } => SessionSendOutcome::NotAccepted { message_id },
                SendOutcome::Pending { message_id, reason, retry_after } => {
                    SessionSendOutcome::Pending { message_id, reason, retry_after }
                }
            },
        },
        Completion::NothingPending => SessionCompletion::NothingPending,
        Completion::Leave(LeaveOutcome::Left(r)) => SessionCompletion::Left {
            closed_at: r.closed_at,
            final_head: r.final_head,
            departed_at: r.departed_at,
            receipt_expires_at: r.receipt_expires_at,
        },
        Completion::Leave(LeaveOutcome::Pending { reason, retry_after }) => SessionCompletion::LeavePending { reason, retry_after },
        Completion::Rotated { new_key_id } => SessionCompletion::Rotated { new_key_id: new_key_id.text() },
    }
}

fn step(s: Step) -> SessionStep {
    match s {
        Step::Send { id, request } => SessionStep::Send { id: id.0, request: request.into() },
        Step::Done(c) => SessionStep::Done { completion: completion(c) },
        Step::Ignored => SessionStep::Ignored,
    }
}

fn command(c: SessionCommand) -> Result<Command, SessionException> {
    Ok(match c {
        SessionCommand::Pull => Command::Pull,
        SessionCommand::Send { plaintext, intent_ref } => Command::Send { plaintext, intent_ref },
        SessionCommand::SelfUpdate => Command::SelfUpdate,
        SessionCommand::ResumePending => Command::ResumePending,
        SessionCommand::Leave => Command::Leave,
        SessionCommand::RotateKey { new_public_key } => Command::RotateKey {
            new_public_key: new_public_key.try_into().map_err(|_| invalid("new public key is not 32 octets"))?,
        },
    })
}

// MARK: The session

/// One Member's Core/Pull session for one active Circle, over the engine
/// that holds this membership. One command runs at a time.
#[derive(uniffi::Object)]
pub struct CoreSession {
    engine: Arc<CircleMls>,
    member_id: Id16,
    circle_id: String,
    session: Mutex<Session>,
}

#[uniffi::export]
impl CoreSession {
    /// The session of `member_id` in the Circle pinned as `circle_id` on
    /// `engine`, against the participant-approved `delivery_origin`.
    #[uniffi::constructor]
    pub fn new(engine: Arc<CircleMls>, delivery_origin: String, circle_id: String, member_id: String) -> Result<Arc<Self>, SessionException> {
        let origin = DeliveryOrigin::parse(&delivery_origin).map_err(|_| invalid("delivery origin"))?;
        let circle = Id16::parse(&circle_id).map_err(|_| invalid("CircleID"))?;
        let member = Id16::parse(&member_id).map_err(|_| invalid("MemberID"))?;
        Ok(Arc::new(Self {
            engine,
            member_id: member,
            circle_id,
            session: Mutex::new(Session::new(CirclePostClient::new(origin), circle)),
        }))
    }

    /// Whether a command is waiting for an answer.
    pub fn in_progress(&self) -> bool {
        self.session.lock().map(|s| s.in_progress()).unwrap_or(false)
    }

    /// Starts a command. `signer` is the current authorization key; `next`
    /// the retained new key of a rotation.
    pub fn start(
        &self,
        command: SessionCommand,
        signer: Arc<dyn AuthorizationSigner>,
        next: Option<Arc<dyn AuthorizationSigner>>,
        now: u64,
    ) -> Result<SessionStep, SessionException> {
        let command = self::command(command)?;
        self.with(signer, next, |session, engine, keys| session.start(command, engine, keys, now, &mut OsRng))
    }

    /// Passes the answer to the request `id`.
    pub fn on_response(
        &self,
        id: u64,
        result: CoreHttpResult,
        signer: Arc<dyn AuthorizationSigner>,
        next: Option<Arc<dyn AuthorizationSigner>>,
        now: u64,
    ) -> Result<SessionStep, SessionException> {
        self.with(signer, next, |session, engine, keys| session.on_response(RequestId(id), result.into(), engine, keys, now, &mut OsRng))
    }
}

impl CoreSession {
    fn with(
        &self,
        signer: Arc<dyn AuthorizationSigner>,
        next: Option<Arc<dyn AuthorizationSigner>>,
        f: impl FnOnce(&mut Session, &mut SessionEngine<'_>, Keys<'_>) -> Result<Step, SessionError>,
    ) -> Result<SessionStep, SessionException> {
        let current = Foreign::new(signer).map_err(invalid)?;
        let next = next.map(Foreign::new).transpose().map_err(invalid)?;
        let keys = Keys {
            current: Credential { member_id: self.member_id, signer: &current },
            next: next.as_ref().map(|n| Credential { member_id: self.member_id, signer: n }),
        };
        let mut session = self.session.lock().map_err(|_| SessionException::Engine { detail: "session lock poisoned".into() })?;
        let mut engine = SessionEngine::new(&self.engine, self.circle_id.clone());
        Ok(step(f(&mut session, &mut engine, keys)?))
    }
}
