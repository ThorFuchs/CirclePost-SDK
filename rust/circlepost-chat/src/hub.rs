//! Forms Circles over a [`Carrier`]: pairing by code (CP-PC-001) or by
//! invitation text, consent and finalization.
//!
//! The engine decides every step and keeps it durably. The hub moves the
//! messages and keeps what lives only in memory: a code run that is
//! interrupted uses up its code.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use circlepost::core::formation::code::{Code, Message};
use circlepost::mls::{
    CircleMlsError, CodeCheck, CodeJoin, FormationCodeEntry, FormationCodeOffer, FormationOutput, FormationStatus, TransferDisposition,
};
use circlepost::{AuthorizationKey, AuthorizationKeySlot, AuthorizationKeyStore, CircleEngine, Clock, FormationId, KeyStoreError, SystemClock};
use circlepost_lan::rendezvous::{tag_of_formation, tag_of_nameplate};

use crate::carrier::{Carrier, Received};
use crate::Error;

/// Most messages held because they came before their turn.
const MAX_DEFERRED: usize = 64;
/// Most announcements remembered for a code that is not typed yet.
const MAX_ANNOUNCED: usize = 16;
/// How long a stopped formation is still announced to those who missed it.
const FAREWELL: Duration = Duration::from_secs(600);

/// A code for one person. Show it only on this device's screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeOffer {
    /// `NNN-PPPP-PPPP`.
    pub code: String,
    pub slot_id: String,
    /// UTC Unix seconds.
    pub expires_at: u64,
}

/// Where the typed code stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeEntryState {
    /// Nobody offers it yet.
    Waiting,
    /// The other device was found; its answer is outstanding.
    Running,
}

/// What [`FormationHub::poll`] found out. Changes of a formation's stage are
/// in its status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HubEvent {
    /// Invitee: the code was right. Show the digits before the consent.
    Joined { status: Box<FormationStatus>, digits: String },
    /// Invitee: the typed code was wrong and is used up.
    WrongCode,
    /// Creator: the person proved the code. Let the person at this device
    /// compare the digits, then [`FormationHub::confirm_code`] or
    /// [`FormationHub::reject_code`].
    Verified { slot_id: String, digits: String },
    /// Creator: somebody used a wrong code, which is used up.
    WrongCodeUsed { slot_id: String, failures: u32 },
    /// The engine refused a message. Anybody can send one.
    Ignored { reason: String },
    /// Nobody was found in the local network for 20 seconds.
    NobodyFound,
}

struct Offer {
    slot_id: String,
    session: String,
    nameplate: String,
    expires_at: u64,
    announce: Vec<u8>,
    run: Arc<FormationCodeOffer>,
}

struct Entry {
    session: String,
    c1: Vec<u8>,
    run: Arc<FormationCodeEntry>,
}

/// The last messages of a stopped formation.
struct Farewell {
    messages: Vec<Vec<u8>>,
    /// How many devices have to know.
    counterparts: usize,
    told: BTreeSet<String>,
    until: Instant,
}

pub struct FormationHub {
    engine: CircleEngine,
    keys: Arc<dyn AuthorizationKeyStore>,
    carrier: Carrier,
    forming: BTreeSet<String>,
    farewells: BTreeMap<String, Farewell>,
    deferred: Vec<Received>,
    /// Creator: the live codes, and the proven ones by slot until the person
    /// has compared the digits.
    offers: Vec<Offer>,
    proven: BTreeMap<String, Arc<FormationCodeOffer>>,
    /// Invitee: the typed code until its announcement is there, then its run.
    typed: Option<Code>,
    entry: Option<Entry>,
    /// Invitee: the last message of each code run, which the engine does not
    /// keep, by FormationID.
    proofs: BTreeMap<String, Vec<u8>>,
    /// Announcements of codes, the latest last.
    announced: Vec<(String, Vec<u8>)>,
}

fn now() -> u64 {
    SystemClock.now()
}

fn session_of(message: &[u8]) -> Result<(String, String), Error> {
    match Message::decode(message) {
        Ok(Message::Announce { nameplate, code_session_id, .. } | Message::One { nameplate, code_session_id, .. }) => Ok((nameplate, code_session_id)),
        _ => Err(circlepost::Error::Internal("not the beginning of a code run".into()).into()),
    }
}

impl FormationHub {
    pub fn new(engine: CircleEngine, keys: Arc<dyn AuthorizationKeyStore>, carrier: Carrier) -> Self {
        FormationHub {
            engine,
            keys,
            carrier,
            forming: BTreeSet::new(),
            farewells: BTreeMap::new(),
            deferred: Vec::new(),
            offers: Vec::new(),
            proven: BTreeMap::new(),
            typed: None,
            entry: None,
            proofs: BTreeMap::new(),
            announced: Vec::new(),
        }
    }

    pub fn carrier(&self) -> &Carrier {
        &self.carrier
    }

    /// How many devices are connected in the local network.
    pub fn peers(&self) -> usize {
        self.carrier.peers().len()
    }

    /// Whether there is anybody to look for.
    pub fn is_looking(&self) -> bool {
        !self.tags().is_empty()
    }

    /// Goes on with a formation after a start of the program.
    pub async fn resume(&mut self, formation_id: &str) -> Result<(), Error> {
        self.forming.insert(formation_id.to_string());
        self.send_again().await
    }

    /// Looks no longer for the devices of a formation: it is active or ended.
    pub fn forget(&mut self, formation_id: &str) {
        self.forming.remove(formation_id);
        self.proofs.remove(formation_id);
    }

    // MARK: Creator

    pub async fn create(&mut self, server: &str, own_label: &str, others: Vec<String>) -> Result<FormationStatus, Error> {
        let key = AuthorizationKey::generate();
        let (server, label, public) = (server.to_string(), own_label.to_string(), key.formation_key());
        let status = self.engine.call(move |mls| mls.formation_create(server, label, others, public, now())).await?;
        self.adopt(&status, key).await?;
        Ok(status)
    }

    /// A new code for a person who is not bound yet; an earlier one ends.
    pub async fn offer_code(&mut self, formation_id: &str, slot_id: &str) -> Result<CodeOffer, Error> {
        let (id, slot) = (formation_id.to_string(), slot_id.to_string());
        let run = match self.engine.call(move |mls| mls.formation_offer_code(id, slot, now())).await {
            Err(circlepost::Error::Engine(CircleMlsError::NotPermitted(m))) if m.contains("code pairing stopped for this slot") => {
                return Err(Error::CodePairingStopped);
            }
            run => run?,
        };
        self.end_code(slot_id);
        let (announce, expires_at, code) = (run.announce()?, run.expires_at()?, run.code()?);
        let (nameplate, session) = session_of(&announce)?;
        self.carrier.send(&announce)?;
        self.offers.push(Offer { slot_id: slot_id.to_string(), session, nameplate, expires_at, announce, run });
        Ok(CodeOffer { code, slot_id: slot_id.to_string(), expires_at })
    }

    /// Takes back the code for a slot, if there is one.
    pub fn end_code(&mut self, slot_id: &str) {
        self.proven.remove(slot_id);
        if let Some(i) = self.offers.iter().position(|o| o.slot_id == slot_id) {
            self.take_offer(i);
        }
    }

    fn take_offer(&mut self, index: usize) -> Offer {
        let offer = self.offers.remove(index);
        self.carrier.withdraw(&offer.announce);
        offer
    }

    fn proven(&mut self, slot_id: &str) -> Result<Arc<FormationCodeOffer>, Error> {
        self.proven.remove(slot_id).ok_or_else(|| CircleMlsError::NotPermitted("no proven code for this slot".into()).into())
    }

    /// Both devices show the same digits.
    pub async fn confirm_code(&mut self, slot_id: &str) -> Result<(), Error> {
        let run = self.proven(slot_id)?;
        let out = self.engine.call(move |mls| mls.formation_confirm_code(run, now())).await?;
        self.send_output(out).map(drop)
    }

    /// The digits differ. Returns how many attempts for this person failed.
    pub async fn reject_code(&mut self, slot_id: &str) -> Result<u32, Error> {
        let run = self.proven(slot_id)?;
        Ok(self.engine.call(move |mls| mls.formation_reject_code(run)).await?)
    }

    /// After [`Error::CodePairingStopped`], only if the person wants to go on.
    pub async fn continue_code_pairing(&mut self, formation_id: &str, slot_id: &str) -> Result<(), Error> {
        let (id, slot) = (formation_id.to_string(), slot_id.to_string());
        Ok(self.engine.call(move |mls| mls.formation_continue_code_pairing(id, slot)).await.map(drop)?)
    }

    /// The text of an invitation, to be shown or copied to one person.
    pub async fn invitation(&mut self, formation_id: &str, slot_id: &str) -> Result<String, Error> {
        self.end_code(slot_id);
        let (id, slot) = (formation_id.to_string(), slot_id.to_string());
        Ok(self.engine.call(move |mls| mls.formation_pairing_qr(id, slot, now())).await?)
    }

    /// The text with which the person answered the invitation.
    pub async fn accept_answer(&mut self, formation_id: &str, answer: &str) -> Result<FormationStatus, Error> {
        let (id, answer) = (formation_id.to_string(), answer.to_string());
        let out = self.engine.call(move |mls| mls.formation_scan_response(id, answer, now())).await?;
        self.send_output(out)
    }

    /// Everybody has joined: sets up the encryption.
    pub async fn finalize(&mut self, formation_id: &str) -> Result<FormationStatus, Error> {
        let id = formation_id.to_string();
        let out = self.engine.call(move |mls| mls.formation_finalize(id, now())).await?;
        self.send_output(out)
    }

    // MARK: Invitee

    /// Runs a typed code; an earlier one ends. `false` if it is not a code.
    pub fn enter_code(&mut self, code: &str) -> bool {
        let Ok(code) = Code::parse(code) else { return false };
        self.cancel_code();
        self.typed = Some(code);
        true
    }

    /// The person gave up on the typed code.
    pub fn cancel_code(&mut self) {
        self.typed = None;
        self.entry = None;
    }

    pub fn code_entry(&self) -> Option<CodeEntryState> {
        match (&self.typed, &self.entry) {
            (Some(_), _) => Some(CodeEntryState::Waiting),
            (None, Some(_)) => Some(CodeEntryState::Running),
            (None, None) => None,
        }
    }

    /// Joins with the text of an invitation. Returns the answer for the creator.
    pub async fn accept_invitation(&mut self, text: &str) -> Result<(FormationStatus, String), Error> {
        let key = AuthorizationKey::generate();
        let (text, public) = (text.to_string(), key.formation_key());
        let scan = self.engine.call(move |mls| mls.formation_scan_invitation(text, public, now())).await?;
        self.adopt(&scan.status, key).await?;
        Ok((scan.status, scan.response_qr))
    }

    /// The person wants to join.
    pub async fn consent(&mut self, formation_id: &str) -> Result<FormationStatus, Error> {
        let id = formation_id.to_string();
        let out = self.engine.call(move |mls| mls.formation_consent(id, now())).await?;
        self.send_output(out)
    }

    /// The person does not want to join. Nothing is sent.
    pub async fn decline(&mut self, formation_id: &str) -> Result<(), Error> {
        let id = formation_id.to_string();
        self.engine.call(move |mls| mls.formation_stop(id, "declined".into())).await?;
        self.discard(formation_id).await
    }

    // MARK: Both

    /// Ends a formation that is not active yet, erases its keys and tells the
    /// others. In the network that takes until they are connected; see
    /// [`FormationHub::is_telling`].
    pub async fn stop(&mut self, formation_id: &str) -> Result<(), Error> {
        let id = formation_id.to_string();
        let abort = move |mls: &circlepost::mls::CircleMls| {
            let reason = "stopped by the person".to_string();
            match mls.formation_abort(id.clone(), reason.clone(), false, now()) {
                Ok(out) => Ok(out.outbound),
                // Nobody is bound yet: the stop is local.
                Err(CircleMlsError::NotPermitted(_)) => mls.formation_stop(id, reason).map(|_| Vec::new()),
                Err(e) => Err(e),
            }
        };
        // Whoever missed something before the stop can only read the stop after it.
        let id = formation_id.to_string();
        let mut messages = self.engine.call(move |mls| mls.formation_retransmit(id, now())).await?;
        let last = self.engine.call(abort).await?;
        self.send(&last)?;
        self.discard(formation_id).await?;
        if self.carrier.is_live() && !last.is_empty() {
            // The engine does not keep them any more.
            let counterparts = last.len();
            messages.extend(last);
            let farewell = Farewell { messages, counterparts, told: self.carrier.peers(), until: Instant::now() + FAREWELL };
            self.farewells.insert(formation_id.to_string(), farewell);
        }
        Ok(())
    }

    /// Whether fewer devices were met since a stop than there are counterparts.
    pub fn is_telling(&self) -> bool {
        self.farewells.values().any(|f| f.told.len() < f.counterparts)
    }

    /// Erases the keys of a formation that has ended.
    pub async fn discard(&mut self, formation_id: &str) -> Result<(), Error> {
        self.forget(formation_id);
        let id = formation_id.to_string();
        self.engine.call(move |mls| mls.formation_discard(id)).await?;
        self.with_key(formation_id, |keys, id| keys.delete(id, AuthorizationKeySlot::Active)).await
    }

    /// Keeps the key of a new formation, before anybody can count on it.
    async fn adopt(&mut self, status: &FormationStatus, key: AuthorizationKey) -> Result<(), Error> {
        self.with_key(&status.formation_id, move |keys, id| keys.save(&key, id, AuthorizationKeySlot::Active)).await?;
        self.forming.insert(status.formation_id.clone());
        Ok(())
    }

    async fn with_key(
        &self,
        formation_id: &str,
        work: impl FnOnce(&dyn AuthorizationKeyStore, FormationId) -> Result<(), KeyStoreError> + Send + 'static,
    ) -> Result<(), Error> {
        let id = FormationId::parse(formation_id).map_err(|e| circlepost::Error::Internal(e.to_string()))?;
        let keys = self.keys.clone();
        let work = tokio::task::spawn_blocking(move || work(keys.as_ref(), id)).await;
        Ok(work.map_err(|_| circlepost::Error::RuntimeStopped)?.map_err(circlepost::Error::from)?)
    }

    fn send(&mut self, messages: &[Vec<u8>]) -> Result<(), Error> {
        for message in messages {
            self.carrier.send(message)?;
        }
        Ok(())
    }

    fn send_output(&mut self, out: FormationOutput) -> Result<FormationStatus, Error> {
        self.send(&out.outbound)?;
        Ok(out.status)
    }

    /// Everything that somebody who was not there may need.
    async fn send_again(&mut self) -> Result<(), Error> {
        for id in self.forming.clone() {
            match self.engine.call(move |mls| mls.formation_retransmit(id, now())).await.map_err(Error::from) {
                Ok(messages) => self.send(&messages)?,
                // One that has ended must not hold up the others.
                Err(e) if e.refusal().is_some() => {}
                Err(e) => return Err(e),
            }
        }
        let mut messages: Vec<_> = self.offers.iter().map(|o| o.announce.clone()).collect();
        messages.extend(self.entry.iter().map(|e| e.c1.clone()));
        messages.extend(self.proofs.values().cloned());
        messages.extend(self.farewells.values().flat_map(|f| f.messages.clone()));
        self.send(&messages)
    }

    /// Whom to look for: the devices of the formations, and before a code run
    /// those that know the code's nameplate.
    fn tags(&self) -> BTreeSet<String> {
        let formations = self.forming.iter().chain(self.farewells.keys()).map(|id| tag_of_formation(id));
        let offered = self.offers.iter().map(|o| tag_of_nameplate(&o.nameplate));
        let typed = self.typed.iter().map(|code| tag_of_nameplate(&code.nameplate_text()));
        let running = self.entry.iter().filter_map(|e| session_of(&e.c1).ok()).map(|(nameplate, _)| tag_of_nameplate(&nameplate));
        formations.chain(offered).chain(typed).chain(running).collect()
    }

    /// Takes the new messages from the carrier. Call it several times a second.
    pub async fn poll(&mut self) -> Result<Vec<HubEvent>, Error> {
        while let Some(i) = self.offers.iter().position(|o| o.expires_at <= now()) {
            self.take_offer(i);
        }
        // Who has connected may belong to another formation: the time decides.
        self.farewells.retain(|_, f| Instant::now() < f.until);
        let tags = self.tags();
        self.carrier.look_for(tags)?;
        let (messages, connected) = self.carrier.receive()?;
        if !connected.is_empty() {
            self.send_again().await?;
            // Whoever has read a farewell may end and be gone at once.
            self.farewells.values_mut().for_each(|f| f.told.extend(connected.iter().cloned()));
        }
        let mut events = Vec::new();
        if self.carrier.is_lonely() {
            events.push(HubEvent::NobodyFound);
        }
        for received in messages {
            let result = match Message::decode(&received.message) {
                Ok(code) => self.code_message(code, received).await,
                Err(_) => self.envelope(received, &mut events).await.map(|()| None),
            };
            match result {
                Ok(event) => events.extend(event),
                Err(e) => events.push(HubEvent::Ignored { reason: e.refusal().ok_or(e)? }),
            }
        }
        events.extend(self.start_entry()?);
        Ok(events)
    }

    /// Ends the hub before the program does: the others may still need what
    /// was sent last.
    pub async fn close(self) {
        self.carrier.close().await;
    }

    // MARK: Messages

    async fn envelope(&mut self, received: Received, events: &mut Vec<HubEvent>) -> Result<(), Error> {
        if self.admit(received, events).await? {
            // It may be what the held messages were waiting for.
            while !self.deferred.is_empty() {
                let mut progress = false;
                for held in std::mem::take(&mut self.deferred) {
                    progress |= self.admit(held, events).await?;
                }
                if !progress {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Hands one envelope to the engine; whether it was new and accepted.
    async fn admit(&mut self, received: Received, events: &mut Vec<HubEvent>) -> Result<bool, Error> {
        let envelope = received.message.clone();
        match self.engine.call(move |mls| mls.formation_receive(envelope, now())).await {
            Ok(out) => {
                self.send(&out.outbound)?;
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
            // Anybody can write to a directory or connect.
            Err(e) => {
                let e = Error::from(e);
                events.push(HubEvent::Ignored { reason: e.refusal().ok_or(e)? });
                Ok(false)
            }
        }
    }

    async fn code_message(&mut self, code: Message, received: Received) -> Result<Option<HubEvent>, Error> {
        let message = received.message.clone();
        match code {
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
            }
            Message::One { code_session_id, .. } => match self.offers.iter().find(|o| o.session == code_session_id) {
                Some(offer) => {
                    let answer = offer.run.on_c1(message, now())?;
                    self.send(answer.as_slice())?;
                }
                None => self.carrier.forward(&received)?,
            },
            Message::Two { code_session_id, .. } => match self.entry.take_if(|e| e.session == code_session_id) {
                Some(entry) => {
                    let key = AuthorizationKey::generate();
                    let public = key.formation_key();
                    return match self.engine.call(move |mls| mls.formation_code_join(entry.run, message, public, now())).await? {
                        CodeJoin::Joined { c3, sas, status } => {
                            // The key first: with the answer the others count on it.
                            self.adopt(&status, key).await?;
                            self.carrier.send(&c3)?;
                            self.proofs.insert(status.formation_id.clone(), c3);
                            Ok(Some(HubEvent::Joined { status: Box::new(status), digits: sas }))
                        }
                        CodeJoin::WrongCode => Ok(Some(HubEvent::WrongCode)),
                    };
                }
                None => self.carrier.forward(&received)?,
            },
            Message::Three { code_session_id, .. } => match self.offers.iter().position(|o| o.session == code_session_id) {
                Some(i) => {
                    let run = self.offers[i].run.clone();
                    let check = self.engine.call(move |mls| mls.formation_code_check(run, message, now())).await?;
                    let Offer { slot_id, run, .. } = self.take_offer(i);
                    return Ok(Some(match check {
                        CodeCheck::Verified { sas } => {
                            self.proven.insert(slot_id.clone(), run);
                            HubEvent::Verified { slot_id, digits: sas }
                        }
                        CodeCheck::WrongCode { failures } => HubEvent::WrongCodeUsed { slot_id, failures },
                    }));
                }
                None => self.carrier.forward(&received)?,
            },
        }
        Ok(None)
    }

    /// Answers the announcement of the typed code, once it is there.
    fn start_entry(&mut self) -> Result<Option<HubEvent>, Error> {
        let Some(nameplate) = self.typed.as_ref().map(Code::nameplate_text) else { return Ok(None) };
        let Some(i) = self.announced.iter().position(|(n, _)| *n == nameplate) else { return Ok(None) };
        let (_, announce) = self.announced.remove(i);
        let Some(code) = self.typed.take() else { return Ok(None) };
        let run = match FormationCodeEntry::new(code.display().to_string(), announce).map_err(Error::from) {
            Ok(run) => run,
            Err(e) => {
                // Anybody can announce this: the code is still good.
                self.typed = Some(code);
                return Ok(Some(HubEvent::Ignored { reason: e.refusal().ok_or(e)? }));
            }
        };
        let c1 = run.c1()?;
        let (_, session) = session_of(&c1)?;
        self.carrier.send(&c1)?;
        self.entry = Some(Entry { session, c1, run });
        Ok(None)
    }
}
