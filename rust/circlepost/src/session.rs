use circlepost_core::rng::OsRng;
use circlepost_core::session::{Command, Completion, Keys, LeaveOutcome, PullResult, SendOutcome, Session, Step};
use circlepost_core::{HttpResponse, RequestId, TransportFailure};
use circlepost_mls::session_engine::SessionEngine;
use circlepost_mls::{CircleEvent, EngineStatus, IntentState, Phase};

use crate::client::CirclePostClient;
use crate::engine::{blocking, CircleEngine};
use crate::error::Error;
use crate::keys::{AuthorizationKey, KeyStoreError, MemberCredential};
use crate::CircleId;

/// One member's session for one Circle (CP-0001 §6, CP-MLS-001).
///
/// The log is authoritative: an own record counts as accepted only once its
/// echo was read from the log. The session never changes a prepared record
/// and never sends it for another position.
///
/// The session holds no state of its own, so clones and several sessions of
/// one Circle over the same [`CircleEngine`] are fine; their commands run one
/// after another.
#[derive(Clone)]
pub struct CircleSession {
    engine: CircleEngine,
    client: CirclePostClient,
    credential: MemberCredential,
    circle_id: CircleId,
}

/// What the core gets next.
enum Input {
    Start(Command),
    Response(RequestId, Result<HttpResponse, TransportFailure>),
}

impl CircleSession {
    /// `circle_id` is the CircleID the Delivery Service assigned, never the
    /// FormationID.
    pub fn new(engine: CircleEngine, client: CirclePostClient, credential: MemberCredential, circle_id: CircleId) -> Self {
        CircleSession { engine, client, credential, circle_id }
    }

    /// The session of the Circle that `formation_id` formed. Fails with
    /// [`Error::CircleIdNotAssigned`] before the Circle is provisioned.
    pub async fn for_formation(
        engine: CircleEngine,
        client: CirclePostClient,
        credential: MemberCredential,
        formation_id: &str,
    ) -> Result<Self, Error> {
        let circle_id = engine.pinned_circle_id(formation_id).await?;
        let circle_id = circle_id.ok_or_else(|| Error::CircleIdNotAssigned { formation_id: formation_id.to_string() })?;
        Ok(Self::new(engine, client, credential, circle_id))
    }

    pub fn engine(&self) -> &CircleEngine {
        &self.engine
    }

    pub fn client(&self) -> &CirclePostClient {
        &self.client
    }

    pub fn credential(&self) -> &MemberCredential {
        &self.credential
    }

    pub fn circle_id(&self) -> CircleId {
        self.circle_id
    }

    /// The same session with another key, after a rotation.
    pub fn with_credential(&self, credential: MemberCredential) -> Self {
        CircleSession { credential, ..self.clone() }
    }

    /// Runs one command in the core. The core session keeps nothing between
    /// commands (the engine is durable), so each command gets a fresh one.
    async fn run(&self, command: Command, next: Option<AuthorizationKey>) -> Result<Completion, Error> {
        let turn = self.engine.turn(format!("circle/{}", self.circle_id)).await?;
        let mut session = Session::new(self.client.core.clone(), self.circle_id);
        let mut input = Input::Start(command);
        loop {
            let (engine, credential, next, turn) = (self.engine.clone(), self.credential.clone(), next.clone(), turn.clone());
            let now = self.client.clock.now();
            let (step, returned) = blocking(move || {
                let _turn = turn;
                let next = next.map(|key| MemberCredential::new(credential.member_id, key));
                let keys = Keys { current: credential.core(), next: next.as_ref().map(MemberCredential::core) };
                let mut mls = SessionEngine::new(engine.mls(), session.circle_id().text());
                let step = match input {
                    Input::Start(command) => session.start(command, &mut mls, keys, now, &mut OsRng),
                    Input::Response(id, result) => session.on_response(id, result, &mut mls, keys, now, &mut OsRng),
                };
                (step, session)
            })
            .await?;
            session = returned;
            match step? {
                Step::Send { id, request } => input = Input::Response(id, self.client.transport.send(&request).await),
                Step::Done(completion) => return Ok(completion),
                Step::Ignored => return Err(Error::Internal("the core ignored the answer to its own request".into())),
            }
        }
    }

    /// Reads every record up to the current head and integrates them in
    /// order. New messages are then in [`CircleSession::events`]. Look at
    /// [`PullResult::blocked`]: a blocked Circle, for example after a
    /// retention gap, reads nothing further.
    pub async fn pull(&self) -> Result<PullResult, Error> {
        match self.run(Command::Pull, None).await? {
            Completion::Pulled(result) => Ok(result),
            other => Err(unexpected(other)),
        }
    }

    /// Pulls to the head, prepares one record there and sends it once.
    /// `intent_ref` is the application's name for this message, for
    /// [`CircleSession::intent_state`].
    pub async fn send(&self, plaintext: impl Into<Vec<u8>>, intent_ref: Option<&str>) -> Result<SendOutcome, Error> {
        let command = Command::Send { plaintext: plaintext.into(), intent_ref: intent_ref.map(str::to_string) };
        sent(self.run(command, None).await?)
    }

    /// Renews this member's MLS keys with a Commit. The new epoch applies
    /// once the Commit was read back from the log.
    pub async fn self_update(&self) -> Result<SendOutcome, Error> {
        sent(self.run(Command::SelfUpdate, None).await?)
    }

    /// Sends the unresolved record again, exactly as prepared. `None` when
    /// there is nothing to send.
    pub async fn resume_pending(&self) -> Result<Option<SendOutcome>, Error> {
        match self.run(Command::ResumePending, None).await? {
            Completion::NothingPending => Ok(None),
            other => sent(other).map(Some),
        }
    }

    /// Leaves the Circle, which closes it for every member (CP-CL-001). The
    /// intent is durable first; after [`LeaveOutcome::Pending`], an error or
    /// a dropped future call this again. It returns the original receipt.
    pub async fn leave(&self) -> Result<LeaveOutcome, Error> {
        match self.run(Command::Leave, None).await? {
            Completion::Leave(outcome) => Ok(outcome),
            other => Err(unexpected(other)),
        }
    }

    /// Replaces this member's authorization key in two phases (CP-KL-001).
    /// `retain` must store the new key durably; it runs on the blocking pool
    /// before the first request. After a crash, an error or a dropped future
    /// call this again with the retained key. Use the returned credential
    /// from then on. [`crate::CircleMember`] does all this with a key store.
    pub async fn rotate_authorization_key(
        &self,
        new_key: AuthorizationKey,
        retain: impl FnOnce(&AuthorizationKey) -> Result<(), KeyStoreError> + Send + 'static,
    ) -> Result<MemberCredential, Error> {
        let (circle, key) = (self.circle_id.text(), new_key.clone());
        self.engine
            .call(move |mls| {
                let status = mls.status(&circle)?;
                if status.leaving {
                    return Err(Error::Leaving);
                }
                if status.phase == Phase::Closed {
                    return Err(Error::Closed { final_head: status.final_head });
                }
                Ok(retain(&key)?)
            })
            .await?;
        match self.run(Command::RotateKey { new_public_key: new_key.public_key() }, Some(new_key.clone())).await? {
            Completion::Rotated { new_key_id } if new_key_id == new_key.key_id() => {
                Ok(MemberCredential::new(self.credential.member_id, new_key))
            }
            other => Err(unexpected(other)),
        }
    }

    /// The events that are not acknowledged yet, in log order.
    pub async fn events(&self) -> Result<Vec<CircleEvent>, Error> {
        let circle = self.circle_id.text();
        self.engine.call(move |mls| mls.events(&circle)).await
    }

    /// Confirms that the application has stored every event through
    /// `sequence`. They are not reported again.
    pub async fn acknowledge(&self, sequence: u64) -> Result<(), Error> {
        let circle = self.circle_id.text();
        self.engine.call(move |mls| mls.acknowledge_events(&circle, sequence)).await
    }

    /// What became of the message sent with `intent_ref`. Ask this after
    /// [`CircleSession::send`] failed or its future was dropped.
    pub async fn intent_state(&self, intent_ref: &str) -> Result<IntentState, Error> {
        let (circle, intent) = (self.circle_id.text(), intent_ref.to_string());
        self.engine.call(move |mls| mls.intent_state(&circle, &intent)).await
    }

    /// The durable state of the Circle on this device.
    pub async fn status(&self) -> Result<EngineStatus, Error> {
        let circle = self.circle_id.text();
        self.engine.call(move |mls| mls.status(&circle)).await
    }

    /// Erases the MLS state of a closed Circle that was read to its end, or,
    /// with `abandon`, of any Circle. Events that are not acknowledged stay.
    pub async fn erase(&self, abandon: bool) -> Result<(), Error> {
        let circle = self.circle_id.text();
        let turn = self.engine.turn(format!("circle/{circle}")).await?;
        self.engine
            .call(move |mls| {
                let _turn = turn;
                mls.erase(&circle, abandon)
            })
            .await
    }
}

fn sent(completion: Completion) -> Result<SendOutcome, Error> {
    match completion {
        Completion::Sent(outcome) => Ok(outcome),
        other => Err(unexpected(other)),
    }
}

fn unexpected(completion: Completion) -> Error {
    Error::Internal(format!("unexpected completion {completion:?}"))
}
