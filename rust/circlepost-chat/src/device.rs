//! A chat app without its interface.

use std::collections::{HashMap, HashSet};
use std::fs::{File, TryLockError};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use circlepost::mls::{FormationRole, FormationSlot, FormationStage, FormationStatus, SlotState};
use circlepost::{
    AuthorizationKeySlot, AuthorizationKeyStore, CircleEngine, CircleMember, CirclePostClient, CircleStorage, Clock, DeliveryOrigin,
    FormationDeliveryDriver, FormationDeliveryRun, FormationId, MemberCredential, MemberId, Phase, SystemClock,
};
use tokio::sync::{watch, Notify};
use tokio::task::JoinSet;

use crate::api::{Circle, CodeEntry, Command, Formation, Member, Person, Reply, SlotPairing, Stage, State};
use crate::chat::Chat;
use crate::history::History;
use crate::{Carrier, CodeEntryState, Error, FormationHub, HubEvent};

/// Time between two looks for messages of formations.
const TICK: Duration = Duration::from_millis(200);
/// Wait before the server is asked again after a failure on this device.
const PAUSE: Duration = Duration::from_secs(10);

/// Makes the client for the server of a Circle. Whoever invites chooses the
/// server, so this may also refuse one.
pub type ClientFactory = Arc<dyn Fn(DeliveryOrigin) -> Result<CirclePostClient, circlepost::Error> + Send + Sync>;

/// One person's chat on this computer: formations, Circles and messages.
///
/// It works on its own from [`ChatDevice::open`] on, takes commands with
/// [`ChatDevice::run`] and publishes its [`State`]. It asks no questions:
/// where a person must decide, the state says so and it waits for a command.
///
/// Call [`ChatDevice::close`] before the program ends. A dropped device stops
/// at once, as after a crash: nothing is lost, but others may not get the last
/// message of a formation until the next start.
pub struct ChatDevice {
    shared: Arc<Shared>,
}

/// What lives only as long as the program.
#[derive(Default)]
struct Volatile {
    /// Creator: the codes by slot.
    pairings: HashMap<String, SlotPairing>,
    /// Invitee: the digits to compare, or `None` after an invitation text.
    joined: HashMap<String, Option<String>>,
    code_entry: Option<CodeEntry>,
    nobody_found: bool,
    network_failed: bool,
    /// Formations that are being registered.
    registering: HashSet<String>,
    problems: HashMap<String, String>,
}

struct Shared {
    engine: CircleEngine,
    keys: Arc<dyn AuthorizationKeyStore>,
    history: History,
    client: ClientFactory,
    /// `None` once closed.
    hub: tokio::sync::Mutex<Option<FormationHub>>,
    chats: tokio::sync::Mutex<HashMap<String, Arc<Chat>>>,
    volatile: Mutex<Volatile>,
    changed: Arc<Notify>,
    state: watch::Sender<State>,
    refreshing: tokio::sync::Mutex<()>,
    tasks: Mutex<JoinSet<()>>,
    /// Held while the directory is in use.
    _lock: File,
}

fn now() -> u64 {
    SystemClock.now()
}

fn is_over(status: &FormationStatus) -> bool {
    status.stopped.is_some() || status.stage == FormationStage::Activated
}

impl ChatDevice {
    /// Opens the chat in `directory`, or starts a new one. The directory
    /// belongs to one running program at a time ([`Error::AlreadyOpen`]) and
    /// must not be part of a backup.
    pub async fn open(
        directory: impl AsRef<Path>,
        keys: Arc<dyn AuthorizationKeyStore>,
        carrier: Carrier,
        client: ClientFactory,
    ) -> Result<Self, Error> {
        let directory = directory.as_ref();
        // First, because it creates the directory for the user only.
        let engine = CircleStorage::open_engine(directory).await?;
        let lock = File::options().write(true).create(true).truncate(false).open(directory.join("chat.lock"))?;
        lock.try_lock().map_err(|e| match e {
            TryLockError::WouldBlock => Error::AlreadyOpen,
            TryLockError::Error(e) => e.into(),
        })?;
        let shared = Arc::new(Shared {
            history: History::open(&directory.join("chat.sqlite"))?,
            hub: tokio::sync::Mutex::new(Some(FormationHub::new(engine.clone(), keys.clone(), carrier))),
            engine,
            keys,
            client,
            chats: Default::default(),
            volatile: Default::default(),
            changed: Default::default(),
            state: watch::Sender::new(State::default()),
            refreshing: Default::default(),
            tasks: Default::default(),
            _lock: lock,
        });
        let device = ChatDevice { shared: shared.clone() };
        shared.resume().await?;
        shared.refresh().await?;
        let (polling, publishing) = (shared.clone(), shared.clone());
        shared.spawn(async move { polling.poll().await });
        shared.spawn(async move {
            loop {
                publishing.changed.notified().await;
                let failed = publishing.refresh().await.is_err();
                if failed {
                    tokio::time::sleep(PAUSE).await;
                    publishing.changed.notify_one();
                }
            }
        });
        Ok(device)
    }

    /// The state now and each time it changes.
    pub fn state(&self) -> watch::Receiver<State> {
        self.shared.state.subscribe()
    }

    /// Runs one command. The state already contains its effect when this
    /// returns. A send returns once the server answered or is not reached;
    /// other commands can run meanwhile.
    pub async fn run(&self, command: Command) -> Result<Reply, Error> {
        let result = self.shared.run(command).await;
        self.shared.refresh().await?;
        result
    }

    /// Ends the work in the background and sends what is queued for others.
    /// Nothing can be done with the device any more.
    pub async fn close(&self) {
        loop {
            // A task may have started another one meanwhile.
            let mut tasks = std::mem::take(&mut *self.shared.tasks());
            if tasks.is_empty() {
                break;
            }
            tasks.shutdown().await;
        }
        let hub = self.shared.hub.lock().await.take();
        if let Some(hub) = hub {
            hub.close().await;
        }
    }
}

impl Drop for ChatDevice {
    fn drop(&mut self) {
        // The tasks keep `shared` alive.
        self.shared.tasks().abort_all();
    }
}

fn closed() -> Error {
    circlepost::Error::RuntimeStopped.into()
}

impl Shared {
    fn tasks(&self) -> MutexGuard<'_, JoinSet<()>> {
        self.tasks.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn volatile(&self) -> MutexGuard<'_, Volatile> {
        self.volatile.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn spawn(&self, work: impl std::future::Future<Output = ()> + Send + 'static) {
        let mut tasks = self.tasks();
        while tasks.try_join_next().is_some() {}
        tasks.spawn(work);
    }

    /// The formations that the person has not removed.
    async fn formations(&self) -> Result<Vec<FormationStatus>, Error> {
        let removed = self.history.removed().await?;
        let mut found = Vec::new();
        for id in self.engine.formation_ids().await? {
            if !removed.contains(&id) {
                found.push(self.engine.formation_status(&id).await?);
            }
        }
        Ok(found)
    }

    async fn resume(&self) -> Result<(), Error> {
        let formations = self.formations().await?;
        let mut hub = self.hub.lock().await;
        let hub = hub.as_mut().ok_or_else(closed)?;
        for status in formations.iter().filter(|s| !is_over(s)) {
            if status.stage == FormationStage::ReadinessComplete {
                self.resume_delivery(&status.formation_id).await?;
            }
            hub.resume(&status.formation_id).await?;
        }
        Ok(())
    }

    /// Lets a paused registration go on; the engine refuses it otherwise.
    async fn resume_delivery(&self, id: &str) -> Result<(), Error> {
        let id = id.to_string();
        match self.engine.call(move |mls| mls.formation_delivery_resume(id, now())).await.map_err(Error::from) {
            Err(e) if e.refusal().is_none() => Err(e),
            _ => Ok(()),
        }
    }

    // MARK: Background

    /// Moves the messages of formations.
    async fn poll(self: &Arc<Self>) {
        loop {
            tokio::time::sleep(TICK).await;
            let failed = {
                // Locked until the events are taken in, so that nobody sees
                // the hub without them.
                let mut hub = self.hub.lock().await;
                let Some(hub) = hub.as_mut() else { return };
                let polled = hub.poll().await;
                let failed = polled.is_err();
                let mut volatile = self.volatile();
                volatile.network_failed = failed;
                for event in polled.unwrap_or_default() {
                    volatile.take(event);
                }
                failed
            };
            // An error while publishing is met again by the next refresh.
            let _ = self.refresh().await;
            if failed {
                tokio::time::sleep(PAUSE).await;
            }
        }
    }

    /// Asks the server to set up the Circle until it is active, or until only
    /// the person can go on.
    async fn register(&self, status: FormationStatus) {
        let id = status.formation_id.clone();
        loop {
            match self.register_once(&status).await {
                Ok(FormationDeliveryRun::Deferred { not_before, .. }) => {
                    tokio::time::sleep(Duration::from_secs(not_before.saturating_sub(now()).clamp(1, 60))).await;
                }
                Ok(FormationDeliveryRun::Idle { reason, status }) => {
                    let mut volatile = self.volatile();
                    volatile.registering.remove(&id);
                    if !is_over(&status) {
                        volatile.problems.insert(id, reason);
                    }
                    break;
                }
                Err(e) => {
                    self.volatile().problems.insert(id.clone(), e.to_string());
                    self.changed.notify_one();
                    tokio::time::sleep(PAUSE).await;
                    self.volatile().problems.remove(&id);
                }
            }
        }
        self.changed.notify_one();
    }

    async fn register_once(&self, status: &FormationStatus) -> Result<FormationDeliveryRun, Error> {
        let id = formation_id(status)?;
        let keys = self.keys.clone();
        let key = tokio::task::spawn_blocking(move || keys.load(id, AuthorizationKeySlot::Active)).await.map_err(|_| closed())?;
        let key = key.map_err(circlepost::Error::from)?;
        let key = key.ok_or_else(|| circlepost::Error::NoAuthorizationKey { formation_id: status.formation_id.clone() })?;
        let member = MemberId::parse(&status.member_id).map_err(|e| circlepost::Error::Internal(e.to_string()))?;
        let driver = FormationDeliveryDriver::new(self.engine.clone(), self.client(status)?, MemberCredential::new(member, key));
        Ok(driver.max_wait(5).run(&status.formation_id).await?)
    }

    fn client(&self, status: &FormationStatus) -> Result<CirclePostClient, Error> {
        self.client_for(status.delivery_origin.as_deref().unwrap_or_default())
    }

    fn client_for(&self, server: &str) -> Result<CirclePostClient, Error> {
        let origin = DeliveryOrigin::parse(server).map_err(|e| circlepost::mls::CircleMlsError::InvalidInput(e.to_string()))?;
        Ok((self.client)(origin)?)
    }

    // MARK: State

    /// Reads the state anew, starts what is due and publishes the state.
    async fn refresh(self: &Arc<Self>) -> Result<(), Error> {
        let _one = self.refreshing.lock().await;
        let mut state = State::default();
        for status in self.formations().await? {
            let id = &status.formation_id;
            if is_over(&status) {
                self.volatile().joined.remove(id);
                if let Some(hub) = self.hub.lock().await.as_mut() {
                    hub.forget(id);
                }
            }
            if status.stage == FormationStage::Activated {
                state.circles.push(self.circle(&status).await?);
            } else {
                self.advance(&status).await?;
                state.formations.push(self.volatile().formation(status));
            }
        }
        if let Some(hub) = self.hub.lock().await.as_ref() {
            state.network.peers = hub.peers();
            let mut volatile = self.volatile();
            volatile.code_entry = match (hub.code_entry(), volatile.code_entry) {
                (Some(CodeEntryState::Waiting), _) => Some(CodeEntry::Waiting),
                (Some(CodeEntryState::Running), _) => Some(CodeEntry::Running),
                (None, Some(CodeEntry::Waiting | CodeEntry::Running)) => Some(CodeEntry::Refused),
                (None, ended) => ended,
            };
            state.code_entry = volatile.code_entry;
            volatile.nobody_found &= state.network.peers == 0 && hub.is_looking();
            state.network.nobody_found = volatile.nobody_found;
            state.network.failed = volatile.network_failed;
        }
        self.state.send_if_modified(|old| {
            let new = *old != state;
            *old = state;
            new
        });
        Ok(())
    }

    /// The steps that need no person.
    async fn advance(self: &Arc<Self>, status: &FormationStatus) -> Result<(), Error> {
        let id = &status.formation_id;
        if status.stopped.is_some() || self.volatile().problems.contains_key(id) {
            return Ok(());
        }
        if status.stage == FormationStage::AllBound {
            let finalized = match self.hub.lock().await.as_mut() {
                Some(hub) => hub.finalize(id).await.map(drop),
                None => Ok(()),
            };
            if let Err(e) = finalized {
                self.volatile().problems.insert(id.clone(), e.to_string());
            }
        } else if status.stage == FormationStage::ReadinessComplete && self.volatile().registering.insert(id.clone()) {
            let (shared, status) = (self.clone(), status.clone());
            self.spawn(async move { shared.register(status).await });
        }
        Ok(())
    }

    async fn circle(self: &Arc<Self>, status: &FormationStatus) -> Result<Circle, Error> {
        let circle = status.circle_id.clone().ok_or(Error::Unknown)?;
        let engine = self.engine.call(move |mls| mls.status(&circle)).await?;
        let mut view = Circle {
            id: status.formation_id.clone(),
            server: status.delivery_origin.clone(),
            members: status.slots.iter().filter_map(member).collect(),
            closed: matches!(engine.phase, Phase::Closed | Phase::Erased),
            leaving: engine.leaving && engine.phase != Phase::Closed,
            blocked: engine.blocked,
            history_incomplete: engine.history_incomplete,
            offline: false,
            problem: None,
            revision: 0,
        };
        // One Circle without its key must not hide the others.
        match self.chat(status).await {
            Ok(chat) => {
                let health = chat.health();
                view.offline = health.offline;
                view.problem = health.problem.clone();
                view.revision = chat.revision();
            }
            Err(e) => view.problem = Some(e.to_string()),
        }
        Ok(view)
    }

    /// The chat of an active Circle. Its first use starts it.
    async fn chat(self: &Arc<Self>, status: &FormationStatus) -> Result<Arc<Chat>, Error> {
        let mut chats = self.chats.lock().await;
        if let Some(chat) = chats.get(&status.formation_id) {
            return Ok(chat.clone());
        }
        let id = formation_id(status)?;
        let member = CircleMember::open(self.engine.clone(), self.client(status)?, id, self.keys.clone()).await?;
        let chat = Arc::new(Chat::open(member, self.history.clone(), self.changed.clone()).await?);
        chats.insert(status.formation_id.clone(), chat.clone());
        let running = chat.clone();
        self.spawn(async move { running.run().await });
        Ok(chat)
    }

    // MARK: Commands

    async fn known(&self, id: &str) -> Result<FormationStatus, Error> {
        self.formations().await?.into_iter().find(|s| s.formation_id == id).ok_or(Error::Unknown)
    }

    async fn active(self: &Arc<Self>, id: &str) -> Result<Arc<Chat>, Error> {
        let status = self.known(id).await?;
        if status.stage != FormationStage::Activated {
            return Err(Error::Unknown);
        }
        self.chat(&status).await
    }

    async fn run(self: &Arc<Self>, command: Command) -> Result<Reply, Error> {
        // The chat needs no hub: a slow server must not hold up a formation.
        match command {
            Command::Messages { formation } => {
                self.known(&formation).await?;
                if let Some(chat) = self.chats.lock().await.get(&formation) {
                    chat.wake();
                }
                return Ok(Reply::Messages(self.history.messages(&formation).await?));
            }
            Command::Send { formation, text } => self.active(&formation).await?.send(&text).await?,
            Command::SendAgain { formation, message } => self.active(&formation).await?.send_again(&message).await?,
            Command::Leave { formation } => self.active(&formation).await?.leave().await?,
            Command::Remove { formation } => self.remove(&formation).await?,
            Command::Retry { formation } => {
                self.known(&formation).await?;
                self.resume_delivery(&formation).await?;
                self.volatile().problems.remove(&formation);
            }
            command => {
                let mut hub = self.hub.lock().await;
                return self.form(hub.as_mut().ok_or_else(closed)?, command).await;
            }
        }
        Ok(Reply::Done)
    }

    async fn form(&self, hub: &mut FormationHub, command: Command) -> Result<Reply, Error> {
        match command {
            Command::Create { name, others, server } => {
                // Not in the middle of the formation.
                self.client_for(&server)?;
                return Ok(Reply::Formation(hub.create(&server, &name, others).await?.formation_id));
            }
            Command::OfferCode { formation, slot } => self.offer_code(hub, &formation, slot).await?,
            Command::ContinueCodePairing { formation, slot } => {
                hub.continue_code_pairing(&formation, &slot).await?;
                self.offer_code(hub, &formation, slot).await?;
            }
            Command::ConfirmCode { slot } => {
                hub.confirm_code(&slot).await?;
                self.volatile().pairings.remove(&slot);
            }
            Command::RejectCode { slot } => {
                let failures = hub.reject_code(&slot).await?;
                self.volatile().pairings.insert(slot, SlotPairing::Failed { failures });
            }
            Command::Invitation { formation, slot } => {
                let text = hub.invitation(&formation, &slot).await?;
                self.volatile().pairings.remove(&slot);
                return Ok(Reply::Text(text));
            }
            Command::AcceptAnswer { formation, answer } => drop(hub.accept_answer(&formation, &answer).await?),
            Command::AcceptInvitation { invitation } => {
                let (status, answer) = hub.accept_invitation(&invitation).await?;
                self.volatile().joined.insert(status.formation_id.clone(), None);
                return Ok(Reply::Answer { formation: status.formation_id, answer });
            }
            Command::EnterCode { code } => {
                if !hub.enter_code(&code) {
                    return Err(Error::NotACode);
                }
                self.volatile().code_entry = Some(CodeEntry::Waiting);
            }
            Command::CancelCode => {
                hub.cancel_code();
                self.volatile().code_entry = None;
            }
            Command::Consent { formation } => drop(hub.consent(&formation).await?),
            Command::Decline { formation } => {
                hub.decline(&formation).await?;
                self.history.remove(&formation).await?;
            }
            Command::Stop { formation } => {
                for person in self.known(&formation).await?.slots {
                    hub.end_code(&person.slot_id);
                    self.volatile().pairings.remove(&person.slot_id);
                }
                hub.stop(&formation).await?;
                self.history.remove(&formation).await?;
            }
            Command::Messages { .. }
            | Command::Send { .. }
            | Command::SendAgain { .. }
            | Command::Leave { .. }
            | Command::Remove { .. }
            | Command::Retry { .. } => unreachable!("handled by run"),
        }
        Ok(Reply::Done)
    }

    async fn offer_code(&self, hub: &mut FormationHub, formation: &str, slot: String) -> Result<(), Error> {
        let pairing = match hub.offer_code(formation, &slot).await {
            Ok(offer) => SlotPairing::Code { code: offer.code, expires_at: offer.expires_at },
            Err(Error::CodePairingStopped) => SlotPairing::Stopped,
            Err(e) => return Err(e),
        };
        self.volatile().pairings.insert(slot, pairing);
        Ok(())
    }

    async fn remove(self: &Arc<Self>, id: &str) -> Result<(), Error> {
        let status = self.known(id).await?;
        if status.stage == FormationStage::Activated {
            let circle = status.circle_id.clone().ok_or(Error::Unknown)?;
            let phase = self.engine.call(move |mls| mls.status(&circle)).await?.phase;
            if !matches!(phase, Phase::Closed | Phase::Erased) {
                return Err(Error::NotClosed);
            }
            let member = CircleMember::open(self.engine.clone(), self.client(&status)?, formation_id(&status)?, self.keys.clone()).await?;
            // The person gives up what may not have been read.
            member.erase(true).await?;
        } else if status.stopped.is_some() {
            self.hub.lock().await.as_mut().ok_or_else(closed)?.discard(id).await?;
        } else {
            return Err(Error::NotClosed);
        }
        self.history.remove(id).await?;
        self.chats.lock().await.remove(id);
        Ok(())
    }
}

impl Volatile {
    fn take(&mut self, event: HubEvent) {
        match event {
            HubEvent::Joined { status, digits } => {
                self.code_entry = None;
                self.joined.insert(status.formation_id, Some(digits));
            }
            HubEvent::WrongCode => self.code_entry = Some(CodeEntry::Wrong),
            HubEvent::Verified { slot_id, digits } => drop(self.pairings.insert(slot_id, SlotPairing::Compare { digits })),
            HubEvent::WrongCodeUsed { slot_id, failures } => drop(self.pairings.insert(slot_id, SlotPairing::Failed { failures })),
            HubEvent::NobodyFound => self.nobody_found = true,
            // Anybody in the network can cause it, and nothing follows from it.
            HubEvent::Ignored { .. } => {}
        }
    }

    fn formation(&mut self, status: FormationStatus) -> Formation {
        let creator = status.role == FormationRole::Creator;
        let live = status.stopped.is_none();
        let people = status.slots.into_iter().map(|slot| {
            let over = matches!(self.pairings.get(&slot.slot_id), Some(SlotPairing::Code { expires_at, .. }) if *expires_at <= now());
            if over || !live || slot.state == SlotState::Bound {
                self.pairings.remove(&slot.slot_id);
            }
            Person {
                pairing: self.pairings.get(&slot.slot_id).cloned(),
                slot: slot.slot_id,
                name: slot.display_label,
                own: slot.own,
                joined: slot.state == SlotState::Bound,
            }
        });
        let people = people.collect();
        let joined = self.joined.get(&status.formation_id);
        Formation {
            creator,
            stage: match status.stage {
                FormationStage::Pairing => Stage::Pairing,
                FormationStage::AwaitingChallenge | FormationStage::AwaitingConfirm => Stage::Checking,
                FormationStage::AwaitingConsent => Stage::Consent,
                FormationStage::AwaitingAttestation | FormationStage::Bound => Stage::WaitingForOthers,
                FormationStage::AllBound | FormationStage::Finalizing | FormationStage::OfferSent | FormationStage::GroupEstablished => {
                    Stage::SettingUp
                }
                FormationStage::ReadinessComplete | FormationStage::Activated => Stage::Registering,
            },
            server: status.delivery_origin,
            people,
            digits: joined.cloned().flatten(),
            by_text: matches!(joined, Some(None)),
            stopped: status.stopped,
            problem: self.problems.get(&status.formation_id).cloned(),
            id: status.formation_id,
        }
    }
}

fn member(slot: &FormationSlot) -> Option<Member> {
    Some(Member { id: slot.member_id.clone()?, name: slot.display_label.clone(), own: slot.own })
}

fn formation_id(status: &FormationStatus) -> Result<FormationId, Error> {
    FormationId::parse(&status.formation_id).map_err(|e| circlepost::Error::Internal(e.to_string()).into())
}
