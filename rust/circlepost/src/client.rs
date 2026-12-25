use std::sync::Arc;

use circlepost_core::client::{PreparedCall, Reply};
use circlepost_core::encoding::{base64url, Id16};
use circlepost_core::model::{
    AdmissionTokenResponse, AppendReceipt, AuthorizationKeyRotationStatus, Capabilities, CircleStatus, LeaveReceipt, LogHead, MessagePage,
    PinnedOffer,
};
use circlepost_core::rng::OsRng;
use circlepost_core::{CircleId, CirclePostClient as CoreClient, CirclePostError, DeliveryOrigin, FormationId, MessageId};

use crate::clock::{Clock, SystemClock};
use crate::keys::{AuthorizationKey, MemberCredential};
use crate::transport::Transport;

/// The typed CirclePost client for one pinned origin.
///
/// Every call sends one request. After an error with
/// [`CirclePostError::outcome_unknown`] a changing request may have taken
/// effect. Applications normally use [`crate::CircleSession`], which settles
/// that.
#[derive(Clone)]
pub struct CirclePostClient {
    pub(crate) core: CoreClient,
    pub(crate) transport: Arc<dyn Transport>,
    pub(crate) clock: Arc<dyn Clock>,
}

fn unexpected(reply: Reply) -> CirclePostError {
    CirclePostError::InconsistentResponse(format!("unexpected reply {reply:?}"))
}

/// Unwraps the one reply an operation has.
macro_rules! reply {
    ($reply:expr, $pattern:pat => $value:expr) => {
        match $reply {
            $pattern => Ok($value),
            other => Err(unexpected(other)),
        }
    };
}

impl CirclePostClient {
    pub fn new(origin: DeliveryOrigin, transport: impl Transport + 'static) -> Self {
        Self::with_clock(origin, transport, SystemClock)
    }

    /// `clock` dates the requests. Forming a Circle also needs the clock of
    /// the computer: OpenMLS checks the lifetime of a KeyPackage against it.
    pub fn with_clock(origin: DeliveryOrigin, transport: impl Transport + 'static, clock: impl Clock + 'static) -> Self {
        CirclePostClient { core: CoreClient::new(origin), transport: Arc::new(transport), clock: Arc::new(clock) }
    }

    pub fn origin(&self) -> &DeliveryOrigin {
        &self.core.origin
    }

    async fn exchange(&self, call: Result<PreparedCall, CirclePostError>) -> Result<Reply, CirclePostError> {
        let call = call?;
        call.complete(self.transport.send(&call.request).await)
    }

    /// Public discovery. Fails unless the Delivery Service speaks this
    /// edition of CirclePost.
    pub async fn capabilities(&self) -> Result<Capabilities, CirclePostError> {
        let call = self.core.capabilities(self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::Capabilities(c) => *c)
    }

    /// Creates the Circle of a formation, or replays it. Returns the HTTP
    /// status (201 created, 200 replay) with the state.
    pub async fn provision_circle(
        &self,
        formation_id: FormationId,
        body: Vec<u8>,
        credential: &MemberCredential,
        admission_token: Option<&str>,
    ) -> Result<(u16, CircleStatus), CirclePostError> {
        let call = self.core.provision_circle(formation_id, body, credential.core(), None, admission_token, self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::CircleStatus { status, http_status } => (http_status, status))
    }

    /// Confirms this member's activation (202 others are missing, 200 active).
    pub async fn confirm_activation(
        &self,
        formation_id: FormationId,
        body: Vec<u8>,
        credential: &MemberCredential,
        admission_token: Option<&str>,
    ) -> Result<(u16, CircleStatus), CirclePostError> {
        let call = self.core.confirm_activation(formation_id, body, credential.core(), None, admission_token, self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::CircleStatus { status, http_status } => (http_status, status))
    }

    /// Aborts a formation that is not active yet.
    pub async fn abort_formation(
        &self,
        formation_id: FormationId,
        body: Vec<u8>,
        credential: &MemberCredential,
    ) -> Result<(u16, CircleStatus), CirclePostError> {
        let call = self.core.abort_formation(formation_id, body, credential.core(), None, self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::CircleStatus { status, http_status } => (http_status, status))
    }

    /// Asks for client admission tokens (CP-CA-001 §4).
    pub async fn issue_admission_tokens(&self, body: Vec<u8>) -> Result<AdmissionTokenResponse, CirclePostError> {
        let call = self.core.issue_admission_tokens(body, self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::AdmissionTokens(t) => t)
    }

    /// Reads the head of the log. With `pinned_offer`, a different retention
    /// is an error.
    pub async fn head(
        &self,
        circle_id: CircleId,
        credential: &MemberCredential,
        pinned_offer: Option<PinnedOffer>,
    ) -> Result<LogHead, CirclePostError> {
        let call = self.core.head(circle_id, credential.core(), pinned_offer, self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::Head(head) => head)
    }

    /// Appends one record after `at_head`. The flag is false for the replay
    /// of an identical Append. A retry must reuse MessageID, payload and
    /// `at_head`.
    pub async fn append(
        &self,
        circle_id: CircleId,
        at_head: u64,
        message_id: MessageId,
        payload: Vec<u8>,
        credential: &MemberCredential,
    ) -> Result<(AppendReceipt, bool), CirclePostError> {
        let call = self.core.append(circle_id, at_head, message_id, payload, credential.core(), self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::Appended { receipt, created } => (receipt, created))
    }

    /// Reads up to `limit` records (100 by default) after `after`.
    pub async fn fetch(
        &self,
        circle_id: CircleId,
        after: u64,
        limit: Option<u64>,
        credential: &MemberCredential,
    ) -> Result<MessagePage, CirclePostError> {
        let call = self.core.fetch(circle_id, after, limit, credential.core(), self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::Page(page) => page)
    }

    /// Leaves the Circle, closing it for all members (CP-CL-001).
    pub async fn leave(&self, circle_id: CircleId, credential: &MemberCredential) -> Result<LeaveReceipt, CirclePostError> {
        let call = self.core.leave(circle_id, credential.core(), self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::Left(receipt) => receipt)
    }

    /// Registers a push subscription; false if it existed already.
    pub async fn register_push_subscription(
        &self,
        circle_id: CircleId,
        subscription_id: Id16,
        body: Vec<u8>,
        credential: &MemberCredential,
    ) -> Result<bool, CirclePostError> {
        let call = self.core.register_push_subscription(circle_id, subscription_id, body, credential.core(), self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::PushRegistered { created } => created)
    }

    pub async fn unregister_push_subscription(
        &self,
        circle_id: CircleId,
        subscription_id: Id16,
        credential: &MemberCredential,
    ) -> Result<(), CirclePostError> {
        let call = self.core.unregister_push_subscription(circle_id, subscription_id, credential.core(), self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::PushUnregistered => ())
    }

    /// Registers a replacement key, signed with the current one (CP-KL-001).
    pub async fn register_key_rotation(
        &self,
        circle_id: CircleId,
        new_key: &AuthorizationKey,
        credential: &MemberCredential,
    ) -> Result<AuthorizationKeyRotationStatus, CirclePostError> {
        let body = format!(r#"{{"algorithm":"ed25519","publicKey":"{}"}}"#, base64url::encode(&new_key.public_key()));
        let call =
            self.core.register_key_rotation(circle_id, new_key.key_id(), body.into_bytes(), credential.core(), self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::Rotation(status) => status)
    }

    /// Confirms a rotation. `credential` carries the new key.
    pub async fn confirm_key_rotation(
        &self,
        circle_id: CircleId,
        credential: &MemberCredential,
    ) -> Result<AuthorizationKeyRotationStatus, CirclePostError> {
        let call = self.core.confirm_key_rotation(circle_id, credential.core(), self.clock.now(), &mut OsRng);
        reply!(self.exchange(call).await?, Reply::Rotation(status) => status)
    }
}
