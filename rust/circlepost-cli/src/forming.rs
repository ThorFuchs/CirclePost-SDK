//! Forms a Circle with the questions and answers of a terminal, on
//! [`FormationHub`]. `circle resume` goes on after an interruption.

use std::time::{Duration, Instant};

use circlepost::core::formation::records::PAIR_WINDOW;
use circlepost::mls::{CircleMlsError, FormationRole, FormationSlot, FormationStage, FormationStatus, SlotState};
use circlepost::{Clock, FormationDeliveryDriver, FormationDeliveryRun, SystemClock};
use circlepost_chat::{Carrier, CodeEntryState, CodeOffer, FormationHub, HubEvent, Way};

use crate::console::{print, visible, Console};
use crate::profile::Profile;
use crate::Failure;

/// Time between two looks for messages.
const TICK: Duration = Duration::from_millis(200);
/// Longest time to look for the others when a formation goes on or ends.
const LOOK: Duration = Duration::from_secs(10);
/// How texts for pairing by hand begin.
const INVITATION: &str = "CP1:";

/// The creator's pairing with the person of one slot.
struct Pairing {
    slot_id: String,
    expires_at: u64,
}

pub struct Forming<'a> {
    profile: &'a Profile,
    console: &'a mut Console,
    hub: FormationHub,
    /// Creator: show an invitation text instead of a code.
    by_text: bool,
    pairing: Option<Pairing>,
    /// Invitee: the four digits to compare before consent.
    digits: Option<String>,
    said: String,
}

fn now() -> u64 {
    SystemClock.now()
}

fn names<'s>(slots: impl Iterator<Item = &'s FormationSlot>) -> String {
    slots.map(|s| visible(&s.display_label)).collect::<Vec<_>>().join(", ")
}

impl<'a> Forming<'a> {
    pub fn new(profile: &'a Profile, console: &'a mut Console, way: Way<'_>, by_text: bool) -> Result<Self, Failure> {
        let place = match &way {
            Way::Directory(path) => path.display().to_string(),
            Way::Lan => "the local network".into(),
        };
        let carrier = Carrier::open(way).map_err(|e| Failure::new(format!("{place}: {e}")))?;
        let hub = FormationHub::new(profile.engine.clone(), profile.keys.clone(), carrier);
        Ok(Forming { profile, console, hub, by_text, pairing: None, digits: None, said: String::new() })
    }

    /// Creates a formation with these people and runs it to its end.
    pub async fn create(&mut self, others: Vec<String>) -> Result<FormationStatus, Failure> {
        let settings = &self.profile.settings;
        let status = self.hub.create(&settings.server, &settings.label, others).await?;
        self.run(&status.formation_id).await
    }

    /// Joins with a code or an invitation text that the person types.
    pub async fn join(&mut self) -> Result<FormationStatus, Failure> {
        let status = loop {
            let text = self.console.ask("Code or invitation text from the other terminal:").await?;
            if text.starts_with(INVITATION) {
                let (status, answer) = self.hub.accept_invitation(&text).await?;
                print(&format!("Answer for the other terminal: {answer}"))?;
                break status;
            }
            if !self.hub.enter_code(&text) {
                self.say("That is neither a code (NNN-PPPP-PPPP) nor an invitation text.");
            } else if let Some(status) = self.join_with_code().await? {
                break status;
            } else {
                self.say("The code was wrong and is used up. Type the new one from the other terminal.");
            }
        };
        self.run(&status.formation_id).await
    }

    /// `None` after a wrong code.
    async fn join_with_code(&mut self) -> Result<Option<FormationStatus>, Failure> {
        loop {
            for event in self.poll().await? {
                match event {
                    HubEvent::Joined { status, digits } => {
                        self.digits = Some(digits);
                        return Ok(Some(*status));
                    }
                    HubEvent::WrongCode => return Ok(None),
                    _ => {}
                }
            }
            match self.hub.code_entry() {
                Some(CodeEntryState::Waiting) => self.say("Nobody offers this code yet. Waiting; stop with Ctrl-C to type it again."),
                Some(CodeEntryState::Running) => self.say("Waiting for the other terminal …"),
                // Its answer was refused.
                None => return Ok(None),
            }
            tokio::time::sleep(TICK).await;
        }
    }

    /// Goes on with an interrupted formation.
    pub async fn resume(&mut self, status: FormationStatus) -> Result<FormationStatus, Failure> {
        let id = status.formation_id.clone();
        if status.stage == FormationStage::ReadinessComplete {
            // Only a paused delivery needs this; the engine refuses it otherwise.
            let resumed = self.profile.engine.call({
                let id = id.clone();
                move |mls| mls.formation_delivery_resume(id, now())
            });
            match resumed.await {
                Ok(_) | Err(circlepost::Error::Engine(CircleMlsError::NotPermitted(_))) => {}
                Err(e) => return Err(e.into()),
            }
        }
        self.hub.resume(&id).await?;
        self.poll().await?;
        // The person of a slot may have proved the code before the interruption.
        let mut status = self.profile.engine.formation_status(&id).await?;
        let pairing = |s: &FormationStatus| s.role == FormationRole::Creator && s.slots.iter().any(|s| s.state == SlotState::Pairing);
        if self.hub.carrier().is_live() && pairing(&status) {
            self.say("Looking for the others in the local network …");
            let end = Instant::now() + LOOK;
            while pairing(&status) && Instant::now() < end {
                tokio::time::sleep(TICK).await;
                self.poll().await?;
                status = self.profile.engine.formation_status(&id).await?;
            }
        }
        if status.role == FormationRole::Creator {
            if let Some(slot) = status.slots.iter().find(|s| s.state == SlotState::Pairing) {
                let question = format!("The pairing with {} was interrupted. Start it again with a new code?", visible(&slot.display_label));
                if !self.console.confirm(&question).await? {
                    self.pairing = Some(Pairing { slot_id: slot.slot_id.clone(), expires_at: now() + PAIR_WINDOW });
                }
            }
        }
        self.run(&id).await
    }

    /// Before the program ends, also after a failure: the others may still
    /// need what was sent last.
    pub async fn close(self) {
        self.hub.close().await;
    }

    /// Ends a formation that is not active yet and tells the others.
    pub async fn stop(&mut self, status: FormationStatus) -> Result<(), Failure> {
        self.hub.stop(&status.formation_id).await?;
        if self.hub.is_telling() {
            self.say("Telling the others in the local network …");
            let end = Instant::now() + LOOK;
            while self.hub.is_telling() && Instant::now() < end {
                self.poll().await?;
                tokio::time::sleep(TICK).await;
            }
            if self.hub.is_telling() {
                eprintln!("Not everybody was found. Whoever does not know yet waits until the formation expires.");
            }
        }
        Ok(())
    }

    /// Goes on until the Circle is active.
    async fn run(&mut self, id: &str) -> Result<FormationStatus, Failure> {
        loop {
            let status = self.profile.engine.formation_status(id).await?;
            if let Some(reason) = &status.stopped {
                return Err(Failure::new(format!("the formation has ended: {}", visible(reason))));
            }
            self.profile.check_origin(&status)?;
            match status.stage {
                FormationStage::Activated => return Ok(status),
                FormationStage::Pairing => self.pair_next(&status).await?,
                FormationStage::AllBound => {
                    self.say("Everybody has joined. Setting up the encryption …");
                    self.hub.finalize(id).await?;
                }
                FormationStage::AwaitingConsent => self.consent(status).await?,
                FormationStage::ReadinessComplete => self.deliver(&status).await?,
                FormationStage::AwaitingChallenge | FormationStage::AwaitingConfirm => self.say("Waiting for the other terminal …"),
                _ => self.say("Waiting for the other members …"),
            }
            for event in self.poll().await? {
                match event {
                    HubEvent::Verified { slot_id, digits } => self.compare(&slot_id, &digits).await?,
                    HubEvent::WrongCodeUsed { failures, .. } => {
                        self.pairing = None;
                        self.say(&format!("A wrong code was used (attempt {failures} of 3)."));
                    }
                    _ => {}
                }
            }
            tokio::time::sleep(TICK).await;
        }
    }

    /// Says what the program is doing, once.
    fn say(&mut self, text: &str) {
        if self.said != text {
            eprintln!("{text}");
            self.said = text.to_string();
        }
    }

    /// Takes the new messages. What concerns no step is said here.
    async fn poll(&mut self) -> Result<Vec<HubEvent>, Failure> {
        let mut events = self.hub.poll().await?;
        events.retain(|event| {
            match event {
                HubEvent::Ignored { reason } => eprintln!("Ignored a message: {}", visible(reason)),
                HubEvent::NobodyFound => eprintln!("Nobody found in the local network yet. If the other device is looking too: both must be in the same network, a guest network often separates its devices, and a firewall may block the connection."),
                _ => return true,
            }
            false
        });
        Ok(events)
    }

    // MARK: Creator

    /// Pairs with one person after the other.
    async fn pair_next(&mut self, status: &FormationStatus) -> Result<(), Failure> {
        if let Some(pairing) = self.pairing.take() {
            let slot = status.slots.iter().find(|s| s.slot_id == pairing.slot_id);
            if slot.is_some_and(|s| s.state != SlotState::Bound) && now() < pairing.expires_at {
                self.pairing = Some(pairing);
                return Ok(());
            }
            self.hub.end_code(&pairing.slot_id);
        }
        let Some(slot) = status.slots.iter().find(|s| s.state != SlotState::Bound) else { return Ok(()) };
        let (id, slot_id, name) = (&status.formation_id, &slot.slot_id, visible(&slot.display_label));
        if self.by_text {
            return self.pair_by_text(id, slot_id, &name).await;
        }
        let CodeOffer { code, expires_at, .. } = match self.hub.offer_code(id, slot_id).await {
            Err(circlepost_chat::Error::CodePairingStopped) => {
                let question = format!("Three attempts with {name} failed. Somebody may have used a wrong or an overheard code. Go on with a new one?");
                if !self.console.confirm(&question).await? {
                    return Err(Failure::new("the pairing was given up; 'circle stop' ends the formation"));
                }
                self.hub.continue_code_pairing(id, slot_id).await?;
                self.hub.offer_code(id, slot_id).await?
            }
            offered => offered?,
        };
        print(&format!("Code for {name}: {code}"))?;
        let join = if self.hub.carrier().is_live() { "circle join --lan" } else { "circle join --via <this directory>" };
        eprintln!("{name} types it after '{join}'. It is valid for 30 minutes and for one attempt.");
        self.pairing = Some(Pairing { slot_id: slot_id.clone(), expires_at });
        Ok(())
    }

    async fn pair_by_text(&mut self, id: &str, slot_id: &str, name: &str) -> Result<(), Failure> {
        let text = self.hub.invitation(id, slot_id).await?;
        print(&format!("Invitation for {name}: {text}"))?;
        loop {
            let answer = self.console.ask(&format!("Answer from {name}:")).await?;
            match self.hub.accept_answer(id, &answer).await {
                Ok(_) => {
                    self.pairing = Some(Pairing { slot_id: slot_id.to_string(), expires_at: now() + PAIR_WINDOW });
                    return Ok(());
                }
                Err(e) => eprintln!("That is not the answer to this invitation: {}", visible(&e.refusal().ok_or(e)?)),
            }
        }
    }

    async fn compare(&mut self, slot_id: &str, digits: &str) -> Result<(), Failure> {
        if self.console.confirm(&format!("Does the other terminal show the digits {digits}?")).await? {
            self.hub.confirm_code(slot_id).await?;
        } else {
            self.hub.reject_code(slot_id).await?;
            self.say("The digits differ, so somebody else may have answered. Here is a new code. A profile that has answered cannot use it: then run 'circle stop' and form a new Circle.");
            self.pairing = None;
        }
        Ok(())
    }

    // MARK: Invitee

    async fn consent(&mut self, status: FormationStatus) -> Result<(), Failure> {
        let others = names(status.slots.iter().filter(|s| !s.own));
        let server = visible(status.delivery_origin.as_deref().unwrap_or("unknown"));
        match &self.digits {
            Some(digits) => print(&format!("Digits to compare with the other terminal: {digits}"))?,
            None => eprintln!("If you typed a code before the interruption: go on only if you compared the four digits."),
        }
        let compare = if self.digits.is_some() { "Do both terminals show the same digits, and do" } else { "Do" };
        if self.console.confirm(&format!("{compare} you want to join the Circle with {others} on {server}?")).await? {
            self.hub.consent(&status.formation_id).await?;
            return Ok(());
        }
        self.hub.decline(&status.formation_id).await?;
        Err(Failure::new("you did not join"))
    }

    // MARK: Delivery

    async fn deliver(&mut self, status: &FormationStatus) -> Result<(), Failure> {
        self.say("Registering the Circle with the server …");
        let credential = self.profile.credential(status).await?;
        let mut driver = FormationDeliveryDriver::new(self.profile.engine.clone(), self.profile.client.clone(), credential).max_wait(5);
        if let Some(wallet) = self.profile.wallet().await? {
            driver = driver.admission(wallet);
        }
        match driver.run(&status.formation_id).await? {
            FormationDeliveryRun::Idle { status, reason } if status.stage != FormationStage::Activated => {
                Err(Failure::new(format!("the server did not activate the Circle: {}\n'circle resume' tries again.", visible(&reason))))
            }
            FormationDeliveryRun::Deferred { not_before, .. } => {
                let wait = not_before.saturating_sub(now());
                self.say(&format!("The server or another member is not ready. Next attempt in {wait} seconds …"));
                tokio::time::sleep(Duration::from_secs(wait)).await;
                Ok(())
            }
            FormationDeliveryRun::Idle { .. } => Ok(()),
        }
    }
}
