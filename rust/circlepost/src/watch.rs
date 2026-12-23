use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use circlepost_core::rng::{OsRng, Rng};
use circlepost_core::session::PullResult;
use circlepost_core::CirclePostError;
use circlepost_mls::{CircleEvent, CircleMlsError, Phase};
use tokio::sync::Notify;
use tokio::task::JoinSet;
use tokio::time::{sleep_until, Instant};

use crate::error::Error;
use crate::session::CircleSession;

/// The least time between two Pulls, however often the watch is woken.
const SPACING: Duration = Duration::from_secs(1);
/// Longest wait a timer is set for.
const FAR: Duration = Duration::from_secs(365 * 86_400);

/// What a [`CircleWatch`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchUpdate {
    /// The next event. Store what it brings, then acknowledge it.
    Event(CircleEvent),
    /// A Pull failed in a way that may pass, for example without a network.
    /// The watch goes on trying; it reports this once until a Pull succeeds.
    Interrupted(Error),
    /// The first Pull that succeeded after [`WatchUpdate::Interrupted`]. A
    /// good moment for [`CircleSession::resume_pending`].
    Restored,
    /// The Circle is closed and nothing further comes. Every later call
    /// returns this again.
    Closed {
        final_head: Option<u64>,
        /// This member could not read every record.
        history_incomplete: bool,
    },
}

/// Wakes a [`CircleWatch`]. Clones wake the same watch.
#[derive(Clone, Debug)]
pub struct WatchWaker(Arc<Notify>);

impl WatchWaker {
    /// Asks for a Pull soon: after an own send, when the application comes to
    /// the foreground, or on a push hint. Calls during a Pull lead to one more
    /// Pull. The watch still keeps the time of a `Retry-After`.
    pub fn wake(&self) {
        self.0.notify_one();
    }
}

/// Pulls one Circle again and again and hands out its events in log order.
///
/// ```no_run
/// # use circlepost::{CircleSession, CircleWatch, Error, WatchUpdate};
/// # async fn watch(session: CircleSession) -> Result<(), Error> {
/// let mut watch = CircleWatch::new(session.clone());
/// loop {
///     match watch.next().await? {
///         // Store the event before it is acknowledged.
///         WatchUpdate::Event(event) => session.acknowledge(event.sequence).await?,
///         WatchUpdate::Interrupted(error) => eprintln!("offline: {error}"),
///         WatchUpdate::Restored => eprintln!("online"),
///         WatchUpdate::Closed { .. } => return Ok(()),
///     }
/// }
/// # }
/// ```
///
/// - It asks 2 seconds after something new, then after twice as long each
///   time, up to 60 seconds, plus up to a quarter at random.
/// - Events that were not acknowledged come again from a new watch, for
///   example after a restart. One watch hands out each event once.
/// - Several events can have the same sequence, and an acknowledgement covers
///   all of them: take what the application needs about its own sends from
///   the send's outcome or [`CircleSession::intent_state`].
/// - It only pulls. It sends no pending record and rotates no key.
pub struct CircleWatch {
    session: CircleSession,
    waker: WatchWaker,
    shortest: Duration,
    longest: Duration,
    interval: Duration,
    /// When the next Pull is due, and when a woken watch may pull at the
    /// earliest.
    due: Instant,
    earliest: Instant,
    woken: bool,
    interrupted: bool,
    /// The Pull that runs, if any. As a task it goes on when a caller drops
    /// `next`, for example in a `select!`; it ends with the watch.
    pull: JoinSet<Result<PullResult, Error>>,
    ready: VecDeque<WatchUpdate>,
    /// Handed out and not acknowledged yet.
    delivered: HashSet<EventKey>,
}

type EventKey = (u64, u8, Option<String>);

fn key(event: &CircleEvent) -> EventKey {
    (event.sequence, event.kind as u8, event.message_id.clone())
}

impl CircleWatch {
    /// Watches the Circle of `session`. The first Pull is due at once.
    pub fn new(session: CircleSession) -> Self {
        let now = Instant::now();
        let shortest = Duration::from_secs(2);
        CircleWatch {
            session,
            waker: WatchWaker(Arc::default()),
            shortest,
            longest: Duration::from_secs(60),
            interval: shortest,
            due: now,
            earliest: now,
            woken: false,
            interrupted: false,
            pull: JoinSet::new(),
            ready: VecDeque::new(),
            delivered: HashSet::new(),
        }
    }

    /// The shortest and longest time between two Pulls; 2 and 60 seconds by
    /// default, never less than one.
    pub fn intervals(mut self, shortest: Duration, longest: Duration) -> Self {
        self.shortest = shortest.clamp(SPACING, FAR);
        self.longest = longest.clamp(self.shortest, FAR);
        self.interval = self.shortest;
        self
    }

    pub fn waker(&self) -> WatchWaker {
        self.waker.clone()
    }

    pub fn session(&self) -> &CircleSession {
        &self.session
    }

    /// Goes on with another session of the same Circle, after a key rotation.
    pub fn set_session(&mut self, session: CircleSession) -> Result<(), Error> {
        if session.circle_id() != self.session.circle_id() {
            return Err(CircleMlsError::InvalidInput("the session is of another Circle".into()).into());
        }
        // A Pull with the old key could only fail now.
        self.pull = JoinSet::new();
        self.session = session;
        self.waker.wake();
        Ok(())
    }

    /// Waits for the next update. Dropping the future loses nothing, so this
    /// can stand in a `select!`.
    ///
    /// An error needs the application: a blocked Circle, a refused key, a
    /// failure of the engine. A further call tries again, at the usual pace.
    pub async fn next(&mut self) -> Result<WatchUpdate, Error> {
        loop {
            if let Some(update) = self.ready.pop_front() {
                if let WatchUpdate::Event(event) = &update {
                    self.delivered.insert(key(event));
                }
                return Ok(update);
            }
            // What the engine already has comes first, also without a network
            // and after a failed Pull that got some records.
            let events = self.session.events().await?;
            let stored: HashSet<EventKey> = events.iter().map(key).collect();
            self.delivered.retain(|k| stored.contains(k));
            self.ready.extend(events.into_iter().filter(|e| !self.delivered.contains(&key(e))).map(WatchUpdate::Event));
            if !self.ready.is_empty() {
                continue;
            }
            let status = self.session.status().await?;
            let read = status.final_head == Some(status.cursor) || status.history_incomplete;
            if status.phase == Phase::Erased || (status.phase == Phase::Closed && read) {
                return Ok(WatchUpdate::Closed { final_head: status.final_head, history_incomplete: status.history_incomplete });
            }
            if let Some(reason) = status.blocked {
                return Err(Error::Blocked(reason));
            }
            if self.pull.is_empty() {
                self.wait().await;
                self.woken = false;
                let session = self.session.clone();
                self.pull.spawn(async move { session.pull().await });
            }
            match self.pull.join_next().await {
                Some(Ok(result)) => self.pulled(result)?,
                Some(Err(e)) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
                _ => return Err(Error::RuntimeStopped),
            }
        }
    }

    /// Waits until a Pull is due or the watch was woken.
    async fn wait(&mut self) {
        if !self.woken {
            tokio::select! {
                () = self.waker.0.notified() => {
                    self.woken = true;
                    self.interval = self.shortest;
                }
                () = sleep_until(self.due) => {}
            }
        }
        sleep_until(self.earliest).await;
    }

    fn pulled(&mut self, result: Result<PullResult, Error>) -> Result<(), Error> {
        match result {
            Ok(pulled) => {
                if pulled.integrated > 0 {
                    self.interval = self.shortest;
                }
                self.schedule(Duration::ZERO);
                if std::mem::take(&mut self.interrupted) {
                    self.ready.push_back(WatchUpdate::Restored);
                }
                Ok(())
            }
            Err(error) => {
                if !self.interrupted {
                    self.interval = self.shortest;
                }
                self.schedule(retry_after(&error));
                if !may_pass(&error) {
                    return Err(error);
                }
                if !std::mem::replace(&mut self.interrupted, true) {
                    self.ready.push_back(WatchUpdate::Interrupted(error));
                }
                Ok(())
            }
        }
    }

    /// Plans the next Pull, `at_least` from now, and doubles the interval.
    fn schedule(&mut self, at_least: Duration) {
        let now = Instant::now();
        self.earliest = now + at_least.clamp(SPACING, FAR);
        self.due = self.earliest.max(now + jittered(self.interval));
        self.interval = (self.interval * 2).min(self.longest);
    }
}

/// Up to a quarter more, so that clients do not ask in step.
fn jittered(interval: Duration) -> Duration {
    let mut random = [0; 4];
    OsRng.fill(&mut random);
    interval + interval.mul_f64(f64::from(u32::from_le_bytes(random)) / f64::from(u32::MAX) / 4.0)
}

fn retry_after(error: &Error) -> Duration {
    match error {
        Error::CirclePost(CirclePostError::Problem { retry_after_seconds: Some(seconds), .. }) => Duration::from_secs(*seconds),
        _ => Duration::ZERO,
    }
}

/// Whether the same Pull can succeed later without the application's help.
fn may_pass(error: &Error) -> bool {
    match error {
        // Also what a captive portal or a proxy in front answers.
        Error::CirclePost(CirclePostError::Transport(_) | CirclePostError::UntrustedResponse(_)) => true,
        Error::CirclePost(CirclePostError::Problem { problem, .. }) => {
            matches!(problem.status, 429 | 503)
                // A device clock that is off, until the system corrects it.
                || matches!(problem.code.as_str(), "circlepost.signature_expired" | "circlepost.nonce_replayed")
        }
        _ => false,
    }
}
