//! Forms a Circle over a [`Carrier`]: pairing by code or by invitation text,
//! consent, finalization and activation.
//!
//! The engine decides every step and keeps it durably; this module shows the
//! questions, moves the messages and asks the engine again. So `circle
//! resume` can go on after an interruption. Only a code run lives in memory:
//! an interrupted one uses up its code (CP-PC-001).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use circlepost::core::formation::code::{Code, Message};
use circlepost::core::formation::records::PAIR_WINDOW;
use circlepost::mls::{
    CircleMlsError, CodeCheck, CodeJoin, FormationCodeEntry, FormationCodeOffer, FormationRole, FormationSlot, FormationStage, FormationStatus,
    SlotState, TransferDisposition,
};
use circlepost::{AuthorizationKey, AuthorizationKeySlot, Clock, FormationDeliveryDriver, FormationDeliveryRun, SystemClock};

use circlepost_lan::rendezvous::{tag_of_formation, tag_of_nameplate};

use crate::carrier::{Carrier, Received, Way};
use crate::console::{print, visible, Console};
use crate::profile::{formation_id, Profile};
use crate::Failure;

/// Time between two looks for messages.
const TICK: Duration = Duration::from_millis(200);
/// Most messages held because they came before their turn.
const MAX_DEFERRED: usize = 64;
/// Most announcements remembered for a code that is not typed yet.
const MAX_ANNOUNCED: usize = 16;
/// Longest time to look for the others when a formation goes on or ends.
const LOOK: Duration = Duration::from_secs(10);
/// How texts for pairing by hand begin.
const INVITATION: &str = "CP1:";

/// The creator's pairing with the person of one slot.
struct Pairing {
    slot_id: String,
    expires_at: u64,
    /// The live code; `None` once the person proved it, or without a code.
    offer: Option<Arc<FormationCodeOffer>>,
}

/// What a message of a code run led to.
enum CodeStep {
    Joined { status: Box<FormationStatus>, digits: String },
    Verified { digits: String },
    WrongCode { failures: u32 },
    WrongOwnCode,
}

pub struct Forming<'a> {
    profile: &'a Profile,
    console: &'a mut Console,
    carrier: Carrier,
    /// The formation, once there is one.
    id: Option<String>,
    deferred: Vec<Received>,
    /// Creator: show an invitation text instead of a code.
    by_text: bool,
    pairing: Option<Pairing>,
    /// Invitee: the code that was typed, until its announcement is there.
    typed: Option<Code>,
    /// Invitee: the nameplate of the last code that was typed.
    nameplate: Option<String>,
    entry: Option<(Arc<FormationCodeEntry>, AuthorizationKey)>,
    /// Invitee: the last message of the code run, which the engine does not keep.
    proof: Option<Vec<u8>>,
    /// Invitee: the four digits to compare before consent.
    digits: Option<String>,
    /// Announcements of codes, the latest last.
    announced: Vec<(String, Vec<u8>)>,
    said: String,
}

fn now() -> u64 {
    SystemClock.now()
}

fn nameplate(code: &str) -> Result<String, Failure> {
    Ok(Code::parse(code).map_err(|e| Failure::new(e.to_string()))?.nameplate_text())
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
        Ok(Forming {
            profile,
            console,
            carrier,
            id: None,
            deferred: Vec::new(),
            by_text,
            pairing: None,
            typed: None,
            nameplate: None,
            entry: None,
            proof: None,
            digits: None,
            announced: Vec::new(),
            said: String::new(),
        })
    }

    /// Creates a formation with these people and runs it to its end.
    pub async fn create(&mut self, others: Vec<String>) -> Result<FormationStatus, Failure> {
        let key = AuthorizationKey::generate();
        let (server, label, public) = (self.profile.settings.server.clone(), self.profile.settings.label.clone(), key.formation_key());
        let status = self.profile.engine.call(move |mls| mls.formation_create(server, label, others, public, now())).await?;
        self.keep_key(&status, key).await?;
        self.run(&status.formation_id).await
    }

    /// Joins with a code or an invitation text that the person types.
    pub async fn join(&mut self) -> Result<FormationStatus, Failure> {
        let status = loop {
            let text = self.console.ask("Code or invitation text from the other terminal:").await?;
            if text.starts_with(INVITATION) {
                break self.scan_invitation(text).await?;
            }
            match Code::parse(&text) {
                Err(_) => self.say("That is neither a code (NNN-PPPP-PPPP) nor an invitation text."),
                Ok(code) => {
                    if let Some(status) = self.join_with_code(code).await? {
                        break status;
                    }
                    self.say("The code was wrong and is used up. Type the new one from the other terminal.");
                }
            }
        };
        self.run(&status.formation_id).await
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
        self.id = Some(id.clone());
        self.send_again().await?;
        self.read_messages().await?;
        // The person of a slot may have proved the code before the interruption.
        let mut status = self.profile.engine.formation_status(&id).await?;
        let pairing = |s: &FormationStatus| s.role == FormationRole::Creator && s.slots.iter().any(|s| s.state == SlotState::Pairing);
        if self.carrier.is_live() && pairing(&status) {
            self.say("Looking for the others in the local network …");
            let end = Instant::now() + LOOK;
            while pairing(&status) && Instant::now() < end {
                tokio::time::sleep(TICK).await;
                self.read_messages().await?;
                status = self.profile.engine.formation_status(&id).await?;
            }
        }
        if status.role == FormationRole::Creator {
            if let Some(slot) = status.slots.iter().find(|s| s.state == SlotState::Pairing) {
                let question = format!("The pairing with {} was interrupted. Start it again with a new code?", visible(&slot.display_label));
                if !self.console.confirm(&question).await? {
                    self.pairing = Some(Pairing { slot_id: slot.slot_id.clone(), expires_at: now() + PAIR_WINDOW, offer: None });
                }
            }
        }
        self.run(&id).await
    }

    /// Before the program ends, also after a failure: the others may still
    /// need what was sent last.
    pub async fn close(self) {
        self.carrier.close().await;
    }

    /// Ends a formation that is not active yet and tells the others.
    pub async fn stop(&mut self, status: FormationStatus) -> Result<(), Failure> {
        let id = status.formation_id.clone();
        let outbound = self
            .profile
            .engine
            .call(move |mls| {
                let reason = "stopped by the person".to_string();
                match mls.formation_abort(id.clone(), reason.clone(), false, now()) {
                    Ok(out) => Ok(out.outbound),
                    // Nobody is bound yet: the stop is local.
                    Err(CircleMlsError::NotPermitted(_)) => mls.formation_stop(id, reason).map(|_| Vec::new()),
                    Err(e) => Err(e),
                }
            })
            .await?;
        self.send(outbound.clone())?;
        let id = status.formation_id.clone();
        self.profile.engine.call(move |mls| mls.formation_discard(id)).await?;
        let id = formation_id(&status)?;
        self.profile.with_keys(move |keys| keys.delete(id, AuthorizationKeySlot::Active)).await?;
        self.tell(&status.formation_id, outbound).await
    }

    /// In the network: waits for the others to give them the last messages,
    /// one for each of them. The engine does not keep these any more.
    async fn tell(&mut self, id: &str, messages: Vec<Vec<u8>>) -> Result<(), Failure> {
        if !self.carrier.is_live() || messages.is_empty() {
            return Ok(());
        }
        self.say("Telling the others in the local network …");
        self.carrier.look_for([tag_of_formation(id)].into())?;
        let end = Instant::now() + LOOK;
        // Whoever has read it ends and is not connected any more.
        let mut told = BTreeSet::new();
        while told.len() < messages.len() && Instant::now() < end {
            let connected = self.carrier.receive()?.1;
            if !connected.is_empty() {
                self.send(messages.clone())?;
                told.extend(connected);
            }
            tokio::time::sleep(TICK).await;
        }
        if told.len() < messages.len() {
            eprintln!("Not everybody was found. Whoever does not know yet waits until the formation expires.");
        }
        Ok(())
    }

    // MARK: Steps of both sides

    /// Goes on until the Circle is active.
    async fn run(&mut self, id: &str) -> Result<FormationStatus, Failure> {
        self.id = Some(id.to_string());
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
                    let id = id.to_string();
                    let out = self.profile.engine.call(move |mls| mls.formation_finalize(id, now())).await?;
                    self.send(out.outbound)?;
                }
                FormationStage::AwaitingConsent => self.consent(status).await?,
                FormationStage::ReadinessComplete => self.deliver(&status).await?,
                FormationStage::AwaitingChallenge | FormationStage::AwaitingConfirm => self.say("Waiting for the other terminal …"),
                _ => self.say("Waiting for the other members …"),
            }
            if let Some(step) = self.read_messages().await? {
                self.creator_step(step).await?;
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

    async fn keep_key(&self, status: &FormationStatus, key: AuthorizationKey) -> Result<(), Failure> {
        let id = formation_id(status)?;
        self.profile.with_keys(move |keys| keys.save(&key, id, AuthorizationKeySlot::Active)).await
    }

    fn send(&mut self, messages: Vec<Vec<u8>>) -> Result<(), Failure> {
        for message in messages {
            self.carrier.send(&message)?;
        }
        Ok(())
    }

    /// Everything that somebody who was not there may need.
    async fn send_again(&mut self) -> Result<(), Failure> {
        if let Some(id) = self.id.clone() {
            let messages = self.profile.engine.call(move |mls| mls.formation_retransmit(id, now())).await?;
            self.send(messages)?;
        }
        let read = |e: CircleMlsError| Failure::from(circlepost::Error::from(e));
        let offer = self.pairing.as_ref().filter(|p| now() < p.expires_at).and_then(|p| p.offer.as_ref());
        let announce = offer.map(|o| o.announce()).transpose().map_err(read)?;
        let answer = self.entry.as_ref().map(|(entry, _)| entry.c1()).transpose().map_err(read)?;
        self.send(announce.into_iter().chain(answer).chain(self.proof.clone()).collect())
    }

    /// Whom to look for: the devices of the formation, and before a code run
    /// those that know the code's nameplate.
    fn tags(&self) -> Result<BTreeSet<String>, Failure> {
        let mut tags: BTreeSet<_> = self.id.iter().map(|id| tag_of_formation(id)).collect();
        if let Some(offer) = self.pairing.as_ref().and_then(|p| p.offer.as_ref()) {
            tags.insert(tag_of_nameplate(&nameplate(&offer.code().map_err(circlepost::Error::from)?)?));
        }
        if let (None, Some(nameplate)) = (&self.id, &self.nameplate) {
            tags.insert(tag_of_nameplate(nameplate));
        }
        Ok(tags)
    }

    /// Takes the new messages from the carrier. Returns what a code run
    /// led to, if anything; the rest of the messages comes later.
    async fn read_messages(&mut self) -> Result<Option<CodeStep>, Failure> {
        let tags = self.tags()?;
        self.carrier.look_for(tags).map_err(|e| Failure::new(format!("the local network cannot be used: {e}")))?;
        let (messages, connected) = self.carrier.receive()?;
        if !connected.is_empty() {
            self.send_again().await?;
        }
        if self.carrier.is_lonely() {
            eprintln!("Nobody found in the local network yet. If the other device is looking too: both must be in the same network, a guest network often separates its devices, and a firewall may block the connection.");
        }
        let mut result = None;
        for received in messages {
            let step = match Message::decode(&received.message) {
                Ok(code) => self.code_message(code, received).await?,
                Err(_) => {
                    self.envelope(received).await?;
                    None
                }
            };
            // There is one code run at a time, so one step at most.
            result = result.or(step);
        }
        Ok(result)
    }

    async fn envelope(&mut self, message: Received) -> Result<(), Failure> {
        if self.admit(message).await? {
            // It may be what the held messages were waiting for.
            while !self.deferred.is_empty() {
                let mut progress = false;
                for held in std::mem::take(&mut self.deferred) {
                    progress |= self.admit(held).await?;
                }
                if !progress {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Hands one envelope to the engine; whether it was new and accepted.
    async fn admit(&mut self, received: Received) -> Result<bool, Failure> {
        let envelope = received.message.clone();
        match self.profile.engine.call(move |mls| mls.formation_receive(envelope, now())).await {
            Ok(out) => {
                self.send(out.outbound)?;
                Ok(out.disposition == TransferDisposition::Accepted)
            }
            // All share the carrier: most messages are for somebody else.
            Err(circlepost::Error::Engine(CircleMlsError::InvalidInput(m))) if m.contains("no local formation key") => {
                self.carrier.forward(&received)?;
                Ok(false)
            }
            Err(circlepost::Error::Engine(CircleMlsError::NotPermitted(m))) if m.contains("(deferred)") => {
                if self.deferred.iter().all(|held| held.message != received.message) {
                    if self.deferred.len() == MAX_DEFERRED {
                        self.deferred.remove(0);
                    }
                    self.deferred.push(received);
                }
                Ok(false)
            }
            // Anybody can write to the directory or connect.
            Err(circlepost::Error::Engine(e @ (CircleMlsError::InvalidInput(_) | CircleMlsError::NotPermitted(_) | CircleMlsError::Formation(_)))) => {
                eprintln!("Ignored a message: {}", visible(&e.to_string()));
                Ok(false)
            }
            Err(e) => Err(e.into()),
        }
    }

    async fn code_message(&mut self, code: Message, received: Received) -> Result<Option<CodeStep>, Failure> {
        let ours = |session: &str, own: circlepost::mls::Result<Vec<u8>>| {
            matches!(own.map(|m| Message::decode(&m)), Ok(Ok(
                Message::Announce { code_session_id, .. } | Message::One { code_session_id, .. })) if code_session_id == session)
        };
        let offer = self.pairing.as_ref().and_then(|p| p.offer.clone());
        let message = received.message.clone();
        let answer = match code {
            Message::Announce { nameplate, .. } => {
                if self.typed.as_ref().is_none_or(|code| code.nameplate_text() != nameplate) {
                    self.carrier.forward(&received)?;
                }
                // It comes again with every new connection.
                self.announced.retain(|(n, _)| *n != nameplate);
                if self.announced.len() == MAX_ANNOUNCED {
                    self.announced.remove(0);
                }
                self.announced.push((nameplate, message));
                return Ok(None);
            }
            Message::One { code_session_id, .. } => match offer {
                Some(offer) if ours(&code_session_id, offer.announce()) => match offer.on_c1(message, now()) {
                    Ok(answer) => {
                        self.send(answer.into_iter().collect())?;
                        Ok(None)
                    }
                    Err(e) => Err(e.into()),
                },
                _ => {
                    self.carrier.forward(&received)?;
                    Ok(None)
                }
            },
            Message::Two { code_session_id, .. } => match self.entry.take() {
                Some((entry, key)) if ours(&code_session_id, entry.c1()) => {
                    let public = key.formation_key();
                    match self.profile.engine.call(move |mls| mls.formation_code_join(entry, message, public, now())).await {
                        Ok(CodeJoin::Joined { c3, sas, status }) => {
                            // The key first: with the answer the others count on it.
                            self.keep_key(&status, key).await?;
                            self.carrier.send(&c3)?;
                            self.proof = Some(c3);
                            Ok(Some(CodeStep::Joined { status: Box::new(status), digits: sas }))
                        }
                        Ok(CodeJoin::WrongCode) => Ok(Some(CodeStep::WrongOwnCode)),
                        Err(e) => return Err(e.into()),
                    }
                }
                other => {
                    self.entry = other;
                    self.carrier.forward(&received)?;
                    Ok(None)
                }
            },
            Message::Three { code_session_id, .. } => match offer {
                Some(offer) if ours(&code_session_id, offer.announce()) => {
                    self.profile.engine.call(move |mls| mls.formation_code_check(offer, message, now())).await.map(|check| {
                        Some(match check {
                            CodeCheck::Verified { sas } => CodeStep::Verified { digits: sas },
                            CodeCheck::WrongCode { failures } => CodeStep::WrongCode { failures },
                        })
                    })
                }
                _ => {
                    self.carrier.forward(&received)?;
                    Ok(None)
                }
            },
        };
        match answer {
            Ok(step) => Ok(step),
            Err(circlepost::Error::Engine(e @ (CircleMlsError::InvalidInput(_) | CircleMlsError::NotPermitted(_) | CircleMlsError::Formation(_)))) => {
                eprintln!("Ignored a pairing message: {}", visible(&e.to_string()));
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }

    // MARK: Creator

    /// Pairs with one person after the other.
    async fn pair_next(&mut self, status: &FormationStatus) -> Result<(), Failure> {
        if let Some(pairing) = &self.pairing {
            let slot = status.slots.iter().find(|s| s.slot_id == pairing.slot_id);
            if slot.is_some_and(|s| s.state != SlotState::Bound) && now() < pairing.expires_at {
                return Ok(());
            }
            if let Some(offer) = self.pairing.take().and_then(|p| p.offer) {
                self.carrier.withdraw(&offer.announce().map_err(circlepost::Error::from)?);
            }
        }
        let Some(slot) = status.slots.iter().find(|s| s.state != SlotState::Bound) else { return Ok(()) };
        let (id, slot_id, name) = (status.formation_id.clone(), slot.slot_id.clone(), visible(&slot.display_label));
        if self.by_text {
            return self.pair_by_text(id, slot_id, &name).await;
        }
        let offered = self.offer(&id, &slot_id).await;
        let offer = match offered {
            Err(circlepost::Error::Engine(CircleMlsError::NotPermitted(m))) if m.contains("code pairing stopped for this slot") => {
                let question = format!("Three attempts with {name} failed. Somebody may have used a wrong or an overheard code. Go on with a new one?");
                if !self.console.confirm(&question).await? {
                    return Err(Failure::new("the pairing was given up; 'circle stop' ends the formation"));
                }
                let (id2, slot2) = (id.clone(), slot_id.clone());
                self.profile.engine.call(move |mls| mls.formation_continue_code_pairing(id2, slot2)).await?;
                self.offer(&id, &slot_id).await?
            }
            offered => offered?,
        };
        let read = |e: CircleMlsError| Failure::from(circlepost::Error::from(e));
        self.carrier.send(&offer.announce().map_err(read)?)?;
        print(&format!("Code for {name}: {}", offer.code().map_err(read)?))?;
        let join = if self.carrier.is_live() { "circle join --lan" } else { "circle join --via <this directory>" };
        eprintln!("{name} types it after '{join}'. It is valid for 30 minutes and for one attempt.");
        self.pairing = Some(Pairing { slot_id, expires_at: offer.expires_at().map_err(read)?, offer: Some(offer) });
        Ok(())
    }

    async fn offer(&self, id: &str, slot_id: &str) -> Result<Arc<FormationCodeOffer>, circlepost::Error> {
        let (id, slot_id) = (id.to_string(), slot_id.to_string());
        self.profile.engine.call(move |mls| mls.formation_offer_code(id, slot_id, now())).await
    }

    async fn pair_by_text(&mut self, id: String, slot_id: String, name: &str) -> Result<(), Failure> {
        let (id2, slot2) = (id.clone(), slot_id.clone());
        let text = self.profile.engine.call(move |mls| mls.formation_pairing_qr(id2, slot2, now())).await?;
        print(&format!("Invitation for {name}: {text}"))?;
        loop {
            let answer = self.console.ask(&format!("Answer from {name}:")).await?;
            let id = id.clone();
            match self.profile.engine.call(move |mls| mls.formation_scan_response(id, answer, now())).await {
                Ok(out) => {
                    self.send(out.outbound)?;
                    self.pairing = Some(Pairing { slot_id, expires_at: now() + PAIR_WINDOW, offer: None });
                    return Ok(());
                }
                Err(circlepost::Error::Engine(e @ (CircleMlsError::InvalidInput(_) | CircleMlsError::Formation(_)))) => {
                    eprintln!("That is not the answer to this invitation: {}", visible(&e.to_string()));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    async fn creator_step(&mut self, step: CodeStep) -> Result<(), Failure> {
        let Some(pairing) = &mut self.pairing else { return Ok(()) };
        let Some(offer) = pairing.offer.take() else { return Ok(()) };
        self.carrier.withdraw(&offer.announce().map_err(circlepost::Error::from)?);
        match step {
            CodeStep::Verified { digits } => {
                if self.console.confirm(&format!("Does the other terminal show the digits {digits}?")).await? {
                    let out = self.profile.engine.call(move |mls| mls.formation_confirm_code(offer, now())).await?;
                    self.send(out.outbound)?;
                } else {
                    self.profile.engine.call(move |mls| mls.formation_reject_code(offer)).await?;
                    self.say("The digits differ, so somebody else may have answered. Here is a new code. A profile that has answered cannot use it: then run 'circle stop' and form a new Circle.");
                    self.pairing = None;
                }
            }
            CodeStep::WrongCode { failures } => {
                self.pairing = None;
                self.say(&format!("A wrong code was used (attempt {failures} of 3)."));
            }
            CodeStep::Joined { .. } | CodeStep::WrongOwnCode => {}
        }
        Ok(())
    }

    // MARK: Invitee

    async fn scan_invitation(&mut self, text: String) -> Result<FormationStatus, Failure> {
        let key = AuthorizationKey::generate();
        let public = key.formation_key();
        let scan = self.profile.engine.call(move |mls| mls.formation_scan_invitation(text, public, now())).await?;
        self.keep_key(&scan.status, key).await?;
        print(&format!("Answer for the other terminal: {}", scan.response_qr))?;
        Ok(scan.status)
    }

    /// `None` after a wrong code.
    async fn join_with_code(&mut self, code: Code) -> Result<Option<FormationStatus>, Failure> {
        self.nameplate = Some(code.nameplate_text());
        self.typed = Some(code);
        loop {
            let step = self.read_messages().await?;
            match step {
                Some(CodeStep::Joined { status, digits }) => {
                    self.digits = Some(digits);
                    return Ok(Some(*status));
                }
                Some(CodeStep::WrongOwnCode) => return Ok(None),
                _ => {}
            }
            if let Some(code) = self.typed.take() {
                let nameplate = code.nameplate_text();
                match self.announced.iter().rposition(|(n, _)| *n == nameplate) {
                    Some(i) => {
                        let (_, announce) = self.announced.remove(i);
                        let entry = FormationCodeEntry::new(code.display().to_string(), announce).map_err(circlepost::Error::from)?;
                        self.carrier.send(&entry.c1().map_err(circlepost::Error::from)?)?;
                        self.entry = Some((entry, AuthorizationKey::generate()));
                    }
                    None => {
                        self.typed = Some(code);
                        self.say("Nobody offers this code yet. Waiting; stop with Ctrl-C to type it again.");
                    }
                }
            } else {
                self.say("Waiting for the other terminal …");
            }
            tokio::time::sleep(TICK).await;
        }
    }

    async fn consent(&mut self, status: FormationStatus) -> Result<(), Failure> {
        let others = names(status.slots.iter().filter(|s| !s.own));
        let server = visible(status.delivery_origin.as_deref().unwrap_or("unknown"));
        match &self.digits {
            Some(digits) => print(&format!("Digits to compare with the other terminal: {digits}"))?,
            None => eprintln!("If you typed a code before the interruption: go on only if you compared the four digits."),
        }
        let compare = if self.digits.is_some() { "Do both terminals show the same digits, and do" } else { "Do" };
        if self.console.confirm(&format!("{compare} you want to join the Circle with {others} on {server}?")).await? {
            let id = status.formation_id;
            let out = self.profile.engine.call(move |mls| mls.formation_consent(id, now())).await?;
            return self.send(out.outbound);
        }
        let id = status.formation_id.clone();
        self.profile.engine.call(move |mls| mls.formation_stop(id.clone(), "declined".into()).and_then(|_| mls.formation_discard(id))).await?;
        let id = formation_id(&status)?;
        self.profile.with_keys(move |keys| keys.delete(id, AuthorizationKeySlot::Active)).await?;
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
