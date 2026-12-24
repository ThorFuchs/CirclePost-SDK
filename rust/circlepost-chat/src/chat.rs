//! The chat of one active Circle: reads and stores what is new, sends, and
//! tries again what the server has not answered.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use circlepost::core::encoding::Id16;
use circlepost::core::rng::OsRng;
use circlepost::{CircleMember, CircleSession, CircleWatch, EventKind, IntentState, LeaveOutcome, Phase, SendOutcome, WatchUpdate, WatchWaker};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::history::{Change, Delivery, History, Message};
use crate::{payload, Error};

/// Attempts for one message when other members are writing too.
const ATTEMPTS: usize = 5;
/// Shortest and longest time between two looks for new messages. The app is
/// open, so this is less than a program in the background would use.
const PULL: (Duration, Duration) = (Duration::from_secs(2), Duration::from_secs(10));
/// Shortest and longest time until something unanswered is sent again.
const RETRY: (Duration, Duration) = (Duration::from_secs(5), Duration::from_secs(300));

#[derive(Default)]
pub(crate) struct Health {
    pub offline: bool,
    pub problem: Option<String>,
    /// When to ask again about an unanswered request, and how long the wait
    /// was.
    retry: Option<(Instant, Duration)>,
}

pub(crate) struct Chat {
    pub member: CircleMember,
    session: CircleSession,
    formation: String,
    history: History,
    /// One command at a time, and none while events are being stored.
    turn: tokio::sync::Mutex<()>,
    health: Mutex<Health>,
    revision: AtomicU64,
    waker: OnceLock<WatchWaker>,
    changed: Arc<Notify>,
}

impl Chat {
    pub async fn open(member: CircleMember, history: History, changed: Arc<Notify>) -> Result<Self, Error> {
        let session = member.session().await?;
        let formation = member.formation_id().text();
        let (turn, health, revision, waker) = Default::default();
        Ok(Chat { member, session, formation, history, turn, health, revision, waker, changed })
    }

    pub fn health(&self) -> MutexGuard<'_, Health> {
        self.health.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    /// Somebody looks at this chat: asks for new messages soon.
    pub fn wake(&self) {
        if let Some(waker) = self.waker.get() {
            waker.wake();
        }
    }

    /// Reads the log until the Circle is closed or blocked.
    pub async fn run(&self) {
        // What an earlier run of the program left behind is due at once.
        self.health().retry = Some((Instant::now(), RETRY.0));
        let mut watch = CircleWatch::new(self.session.clone()).intervals(PULL.0, PULL.1);
        let _ = self.waker.set(watch.waker());
        let mut pause = RETRY.0;
        loop {
            // The watch does not tell when a failure has passed.
            if self.health().problem.is_some() {
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(RETRY.1);
                let pulled = self.session.pull().await.map(drop).map_err(Error::from);
                let _turn = self.turn.lock().await;
                let done = self.stored(pulled).await;
                self.report(done);
                continue;
            }
            pause = RETRY.0;
            let update = tokio::select! {
                update = watch.next() => Some(update),
                () = tokio::time::sleep(Duration::from_secs(1)) => None,
            };
            let done = match update {
                Some(Ok(WatchUpdate::Event(_))) => self.store_events().await,
                Some(Ok(WatchUpdate::Interrupted(_))) => {
                    self.health().offline = true;
                    Ok(())
                }
                Some(Ok(WatchUpdate::Restored)) => {
                    self.health().offline = false;
                    self.settle().await
                }
                Some(Ok(WatchUpdate::Closed { .. })) => {
                    let stored = self.store_events().await;
                    self.report(stored);
                    return;
                }
                // The state of the engine says it, and nothing more comes.
                Some(Err(circlepost::Error::Blocked(_))) => {
                    self.changed.notify_one();
                    return;
                }
                Some(Err(e)) => Err(e.into()),
                None if self.health().retry.is_some_and(|(at, _)| at <= Instant::now()) => self.settle().await,
                None => continue,
            };
            self.report(done);
        }
    }

    fn report(&self, result: Result<(), Error>) {
        self.health().problem = result.err().map(|e| e.to_string());
        self.changed.notify_one();
    }

    /// Sends what is unresolved again, exactly as it was.
    async fn settle(&self) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        self.stored(self.settle_now().await).await
    }

    async fn settle_now(&self) -> Result<(), Error> {
        let status = self.session.status().await?;
        if status.phase != Phase::Closed && status.leaving {
            self.leave_now().await?;
        } else if status.pending.is_some() {
            let outcome = self.session.resume_pending().await?;
            self.answered(outcome.as_ref());
        } else {
            self.health().retry = None;
        }
        Ok(())
    }

    fn answered(&self, outcome: Option<&SendOutcome>) {
        match outcome {
            Some(SendOutcome::Pending { retry_after, .. }) => self.ask_again(*retry_after),
            _ => self.health().retry = None,
        }
    }

    /// Plans the next attempt, each time later.
    fn ask_again(&self, retry_after: Option<u64>) {
        let mut health = self.health();
        let wait = health.retry.map_or(RETRY.0, |(_, last)| (last * 2).min(RETRY.1));
        // More than a day would only be a mistake of the server.
        let wait_at_least = Duration::from_secs(retry_after.unwrap_or(0).min(86_400));
        health.retry = Some((Instant::now() + wait.max(wait_at_least), wait));
    }

    /// Stores the text, then sends it. After an error or an unanswered
    /// request the state of the message tells what became of it.
    pub async fn send(&self, text: &str) -> Result<(), Error> {
        let plaintext = payload::encode(text).ok_or(Error::TextLength)?;
        let _turn = self.turn.lock().await;
        let message = Message {
            id: Id16::random(&mut OsRng).text(),
            sequence: None,
            sender: Some(self.member.member_id().text()),
            own: true,
            text: Some(text.into()),
            delivery: Delivery::NotSent,
        };
        let id = message.id.clone();
        self.apply(vec![Change::Append(message)]).await?;
        self.stored(self.send_now(plaintext, &id).await).await
    }

    /// Sends an own message for which no attempt succeeded.
    pub async fn send_again(&self, id: &str) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        self.stored(Ok(())).await?;
        let message = self.history.message(&self.formation, id).await?.ok_or(Error::Unknown)?;
        let plaintext = message.text.as_deref().filter(|_| message.own).and_then(payload::encode).ok_or(Error::Unknown)?;
        match message.delivery {
            // An attempt may still succeed, or has.
            Delivery::Sending | Delivery::Stored => Ok(()),
            Delivery::NotSent | Delivery::Failed => self.stored(self.send_now(plaintext, id).await).await,
        }
    }

    async fn send_now(&self, plaintext: Vec<u8>, id: &str) -> Result<(), Error> {
        self.settle_now().await?;
        for _ in 0..ATTEMPTS {
            let outcome = self.session.send(plaintext.clone(), Some(id)).await?;
            self.answered(Some(&outcome));
            if !matches!(outcome, SendOutcome::NotAccepted { .. }) {
                break;
            }
            // Another member's message took the place.
        }
        Ok(())
    }

    pub async fn leave(&self) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        self.stored(self.leave_now().await).await
    }

    async fn leave_now(&self) -> Result<(), Error> {
        match self.member.leave().await? {
            LeaveOutcome::Left(_) => self.health().retry = None,
            LeaveOutcome::Pending { retry_after, .. } => self.ask_again(retry_after),
        }
        Ok(())
    }

    // MARK: History

    async fn store_events(&self) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        self.stored(Ok(())).await
    }

    /// Stores what a command brought, also when it failed. Its failure is the
    /// one that counts.
    async fn stored(&self, result: Result<(), Error>) -> Result<(), Error> {
        let stored = self.store_now().await;
        self.changed.notify_one();
        result.and(stored)
    }

    async fn store_now(&self) -> Result<(), Error> {
        let events = self.session.events().await?;
        let last = events.last().map(|e| e.sequence);
        let changes = events.into_iter().filter_map(|event| match event.kind {
            EventKind::Application => Some(Change::Append(Message {
                id: event.message_id.unwrap_or_else(|| format!("seq-{}", event.sequence)),
                sequence: Some(event.sequence),
                sender: event.sender_member_id,
                own: false,
                text: event.plaintext.as_deref().and_then(payload::decode),
                delivery: Delivery::Stored,
            })),
            EventKind::OwnEcho => event.intent_ref.map(|id| Change::OwnEcho { id, sequence: event.sequence }),
            EventKind::PeerCommit | EventKind::AttemptNotAccepted => None,
        });
        self.apply(changes.collect()).await?;
        // Only now: the engine deletes the plaintext.
        if let Some(sequence) = last {
            self.session.acknowledge(sequence).await?;
        }
        // The durable state of the engine decides about own messages, not the
        // way a request ended. So it is also right after a crash.
        let mut changes = Vec::new();
        for message in self.history.unsettled(&self.formation).await? {
            let id = message.id;
            changes.push(match self.session.intent_state(&id).await? {
                IntentState::Accepted { sequence, .. } => Change::OwnEcho { id, sequence },
                IntentState::NotSent => Change::SetDelivery { id, delivery: Delivery::NotSent },
                IntentState::Unresolved { .. } => Change::SetDelivery { id, delivery: Delivery::Sending },
                IntentState::NotAccepted { .. } => Change::SetDelivery { id, delivery: Delivery::Failed },
            });
        }
        self.apply(changes).await
    }

    async fn apply(&self, changes: Vec<Change>) -> Result<(), Error> {
        if !changes.is_empty() && self.history.apply(&self.formation, changes).await? {
            self.revision.fetch_add(1, Ordering::SeqCst);
            self.changed.notify_one();
        }
        Ok(())
    }
}
