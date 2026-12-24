//! What is open, what has been typed, and what a key does. Knows neither the
//! terminal nor the device: keys go in, commands come out.

use std::collections::{HashMap, HashSet};

use circlepost_chat::{visible, Circle, CodeEntry, Command, Delivery, Failure, Formation, Message, Person, Reply, SlotPairing, Stage, State};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::text::Editor;

const LONGEST: usize = 4096;

/// What the right side shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Create,
    Join,
    /// A FormationID, which the Circle keeps.
    Circle(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Plain,
    Heading,
    /// Explains.
    Hint,
    Warning,
    /// A code or digits, to be read from afar.
    Code,
}

/// One thing on the right side. Fields and buttons have a key, which stays
/// the same only while they mean the same.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Text(Look, String),
    Field { key: String, label: &'static str, hint: &'static str, enter: Enter },
    Button { key: String, label: String, action: Action, busy: bool },
    Gap,
    /// The messages, in all the space that is left.
    Log,
}

impl Item {
    pub fn key(&self) -> Option<&str> {
        match self {
            Item::Field { key, .. } | Item::Button { key, .. } => Some(key),
            _ => None,
        }
    }
}

/// What Enter does in a field.
#[derive(Clone, Debug, PartialEq)]
pub enum Enter {
    Next,
    NewLine,
    Do(Action),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Run(Command),
    /// Asks before the button with this key does it.
    Ask(String),
    DoNotAsk,
    Create,
    EnterCode,
    AcceptInvitation,
    AcceptAnswer { formation: String, slot: String },
    Send(String),
    /// Shows a text for others alone, to be copied.
    Show(String),
}

/// A command that is running. Its reply comes back to [`App::replied`].
#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub command: Command,
    /// The button or field that started it.
    key: String,
    /// The messages that this asks for.
    revision: Option<u64>,
}

/// A text for another person that has to be copied out of the terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alone {
    pub note: &'static str,
    pub text: String,
}

#[derive(Default)]
struct Log {
    revision: Option<u64>,
    asked: Option<u64>,
    messages: Vec<Message>,
}

#[derive(Default)]
pub struct App {
    pub state: State,
    started: bool,
    place: Option<Place>,
    /// The list has the keyboard, otherwise the right side.
    pub in_list: bool,
    /// The key of a field or button. None after the one that was chosen is
    /// gone: then Enter must not do something else.
    pub focus: Option<String>,
    fields: HashMap<String, Editor>,
    logs: HashMap<String, Log>,
    /// The revision that was on the screen last.
    seen: HashMap<String, u64>,
    asking: Option<String>,
    busy: HashSet<String>,
    /// Texts for pairing by hand, by slot or formation.
    texts: HashMap<String, String>,
    pub alone: Option<Alone>,
    pub failure: Option<String>,
    /// Lines between the end of the messages and the end of the screen.
    pub scrolled: usize,
    /// Set by the view: how wide fields are, how many messages fit, and
    /// whether the right side is visible while the list has the keyboard.
    pub width: usize,
    pub page: usize,
    pub both: bool,
    /// Unix seconds.
    pub now: u64,
    pub quit: bool,
    tasks: Vec<Task>,
}

pub fn failure(f: &Failure) -> String {
    match f.code {
        "alreadyOpen" => "Der Chat ist schon in einem anderen Fenster offen.".into(),
        "closed" => "Dieser Circle ist geschlossen. Es kann nichts mehr gesendet werden.".into(),
        "codePairingStopped" => "Drei Versuche mit dieser Person sind fehlgeschlagen.".into(),
        "earlierMessagePending" => "Ob die vorige Nachricht angekommen ist, steht noch nicht fest. Versuch es gleich noch einmal.".into(),
        "network" => "Das lokale Netz lässt sich gerade nicht nutzen.".into(),
        "notACode" => "Das ist kein gültiger Code. Er hat die Form NNN-PPPP-PPPP.".into(),
        "notClosed" => "Ein Circle lässt sich erst entfernen, wenn er geschlossen ist.".into(),
        "refused" => "Das geht in diesem Schritt nicht.".into(),
        "server" => "Der Server ist nicht erreichbar oder hat abgelehnt.".into(),
        "textLength" => "Eine Nachricht darf höchstens 4096 Byte lang sein.".into(),
        _ => format!("Das hat nicht geklappt: {}", visible(&f.message)),
    }
}

fn stage(stage: Stage) -> &'static str {
    match stage {
        Stage::Pairing => "Personen treten bei",
        Stage::Checking => "Ziffern vergleichen",
        Stage::Consent => "Wartet auf dich",
        Stage::WaitingForOthers => "Wartet auf die anderen",
        Stage::SettingUp => "Verschlüsselung wird eingerichtet",
        Stage::Registering => "Wird beim Server angemeldet",
    }
}

pub fn delivery(delivery: Delivery) -> &'static str {
    match delivery {
        Delivery::NotSent => "noch nicht gesendet",
        Delivery::Sending => "wird gesendet …",
        Delivery::Stored => "gespeichert",
        Delivery::Failed => "nicht angenommen",
    }
}

fn names<'a>(people: impl Iterator<Item = (&'a str, bool)>) -> String {
    let mut names: Vec<_> = people.filter(|(_, own)| !own).map(|(name, _)| visible(name)).collect();
    names.sort_by_key(|name| name.to_lowercase());
    if names.is_empty() { "Neuer Circle".into() } else { names.join(", ") }
}

fn title_of(formation: &Formation) -> String {
    names(formation.people.iter().map(|p| (&*p.name, p.own)))
}

fn title_of_circle(circle: &Circle) -> String {
    names(circle.members.iter().map(|m| (&*m.name, m.own)))
}

fn text(look: Look, text: impl Into<String>) -> Item {
    Item::Text(look, text.into())
}

impl App {
    pub fn new() -> Self {
        App { in_list: true, both: true, width: 40, page: 10, ..App::default() }
    }

    /// Commands to run now.
    pub fn tasks(&mut self) -> Vec<Task> {
        self.read();
        std::mem::take(&mut self.tasks)
    }

    // The list

    /// What can be opened, with a title and a note.
    pub fn list(&self) -> Vec<(Place, String, String)> {
        let mut list = vec![(Place::Create, "Neuer Circle".into(), String::new()), (Place::Join, "Beitreten".into(), String::new())];
        for f in &self.state.formations {
            let note = if f.stopped.is_some() {
                "Beendet"
            } else if f.problem.is_some() {
                "Unterbrochen"
            } else {
                stage(f.stage)
            };
            list.push((Place::Circle(f.id.clone()), title_of(f), note.into()));
        }
        for c in &self.state.circles {
            let note = if !self.shows(&c.id) && self.seen.get(&c.id) != Some(&c.revision) {
                "Neue Nachrichten"
            } else if c.closed {
                "Geschlossen"
            } else if c.offline {
                "Offline"
            } else {
                ""
            };
            list.push((Place::Circle(c.id.clone()), title_of_circle(c), note.into()));
        }
        list
    }

    pub fn selected(&self) -> usize {
        self.list().iter().position(|(place, ..)| Some(place) == self.place.as_ref()).unwrap_or(0)
    }

    pub fn network(&self) -> String {
        match (&self.state.network, self.state.formations.is_empty()) {
            (n, _) if n.failed => "WLAN nicht nutzbar".into(),
            (_, true) => String::new(),
            (n, _) if n.peers == 1 => "1 Gerät im WLAN".into(),
            (n, _) => format!("{} Geräte im WLAN", n.peers),
        }
    }

    /// Whether this Circle is on the screen.
    fn shows(&self, id: &str) -> bool {
        (self.both || !self.in_list) && self.alone.is_none() && matches!(&self.place, Some(Place::Circle(open)) if open == id)
    }

    fn select(&mut self, place: Place) {
        if self.place.as_ref() != Some(&place) {
            self.place = Some(place);
            self.asking = None;
            self.scrolled = 0;
            self.focus = None;
        }
    }

    /// Gives the keyboard to the right side.
    fn enter(&mut self) {
        self.in_list = false;
        if self.focused().is_none() {
            // In a chat the field comes last and is what a person wants.
            let items = self.items();
            let field = items.iter().find(|i| matches!(i, Item::Field { .. }));
            self.focus = field.or_else(|| items.iter().find(|i| i.key().is_some())).and_then(|i| i.key()).map(Into::into);
        }
    }

    // The state

    pub fn changed(&mut self, next: State) {
        let known = |state: &State, id: &str| state.formations.iter().any(|f| f.id == id) || state.circles.iter().any(|c| c.id == id);
        if !self.started {
            // What was there when the program started is not new.
            self.started = true;
            self.seen = next.circles.iter().map(|c| (c.id.clone(), c.revision)).collect();
            self.suggest(&next);
        }
        // A typed code has led somewhere: go there.
        let joined = next.formations.iter().find(|f| !f.creator && !known(&self.state, &f.id)).map(|f| f.id.clone());
        self.logs.retain(|id, _| known(&next, id));
        self.state = next;
        if let (Some(id), Some(Place::Join), false) = (joined, &self.place, self.in_list) {
            self.select(Place::Circle(id));
        }
        if matches!(&self.place, Some(Place::Circle(id)) if !known(&self.state, id)) {
            self.place = None;
            self.in_list = true;
        }
    }

    /// The name and the server that the person used last.
    fn suggest(&mut self, state: &State) {
        let people = state.formations.iter().flat_map(|f| &f.people).filter(|p| p.own).map(|p| &p.name);
        let members = state.circles.iter().flat_map(|c| &c.members).filter(|m| m.own).map(|m| &m.name);
        let servers = state.formations.iter().map(|f| &f.server).chain(state.circles.iter().map(|c| &c.server)).flatten();
        for (key, value) in [("name", people.chain(members).last()), ("server", servers.last())] {
            if let Some(value) = value {
                self.fields.insert(key.into(), Editor::new(value));
            }
        }
    }

    /// Asks for messages that have changed.
    fn read(&mut self) {
        let Some(Place::Circle(id)) = &self.place else { return };
        let Some(circle) = self.state.circles.iter().find(|c| c.id == *id) else { return };
        if self.shows(id) {
            self.seen.insert(id.clone(), circle.revision);
        }
        let log = self.logs.entry(id.clone()).or_default();
        if log.asked.is_none() && log.revision != Some(circle.revision) {
            log.asked = Some(circle.revision);
            self.tasks.push(Task { command: Command::Messages { formation: id.clone() }, key: String::new(), revision: Some(circle.revision) });
        }
    }

    pub fn replied(&mut self, task: Task, result: Result<Reply, Failure>) {
        self.busy.remove(&task.key);
        if let (Command::Messages { formation }, Some(revision)) = (&task.command, task.revision) {
            let log = self.logs.entry(formation.clone()).or_default();
            // After a failure not again and again, but with the next change.
            (log.asked, log.revision) = (None, Some(revision));
            match result {
                Ok(Reply::Messages(messages)) => log.messages = messages,
                Ok(_) => {}
                Err(e) => self.failure = Some(failure(&e)),
            }
            return;
        }
        let reply = match result {
            Ok(reply) => reply,
            // A message that was not sent is in the chat all the same.
            Err(e) => return self.failure = Some(failure(&e)),
        };
        match (task.command, reply) {
            (Command::Create { .. }, Reply::Formation(id)) => {
                self.fields.remove("others");
                self.go(id);
            }
            (Command::EnterCode { .. }, _) => drop(self.fields.remove("code")),
            (Command::Invitation { slot, .. }, Reply::Text(text)) => {
                self.texts.insert(slot, text.clone());
                self.alone = Some(invitation(text));
            }
            (Command::AcceptInvitation { .. }, Reply::Answer { formation, answer }) => {
                self.fields.remove("invitation");
                self.texts.insert(formation.clone(), answer.clone());
                self.go(formation);
                self.alone = Some(answer_text(answer));
            }
            (Command::AcceptAnswer { .. }, _) => {
                if let Some(slot) = task.key.strip_prefix("answer-go-") {
                    self.fields.remove(&format!("answer-{slot}"));
                    self.texts.remove(slot);
                }
            }
            (Command::OfferCode { slot, .. }, _) => drop(self.texts.remove(&slot)),
            _ => {}
        }
    }

    /// To a formation that the person has just started.
    fn go(&mut self, id: String) {
        if matches!(self.place, Some(Place::Create | Place::Join)) {
            self.select(Place::Circle(id));
        }
    }

    // The right side

    pub fn title(&self) -> String {
        match &self.place {
            None => "CirclePost Chat".into(),
            Some(Place::Create) => "Neuer Circle".into(),
            Some(Place::Join) => "Einem Circle beitreten".into(),
            Some(Place::Circle(id)) => {
                let formation = self.state.formations.iter().find(|f| f.id == *id).map(title_of);
                formation.or_else(|| self.state.circles.iter().find(|c| c.id == *id).map(title_of_circle)).unwrap_or_default()
            }
        }
    }

    pub fn items(&self) -> Vec<Item> {
        match &self.place {
            None => vec![text(Look::Plain, "Gründe einen Circle oder tritt einem bei. Dafür sind eure Geräte am besten im selben WLAN.")],
            Some(Place::Create) => self.create_items(),
            Some(Place::Join) => self.join_items(),
            Some(Place::Circle(id)) => {
                if let Some(circle) = self.state.circles.iter().find(|c| c.id == *id) {
                    self.chat_items(circle)
                } else if let Some(formation) = self.state.formations.iter().find(|f| f.id == *id) {
                    self.formation_items(formation)
                } else {
                    vec![]
                }
            }
        }
    }

    pub fn field(&self, key: &str) -> Editor {
        self.fields.get(key).cloned().unwrap_or_default()
    }

    pub fn messages(&self) -> &[Message] {
        let Some(Place::Circle(id)) = &self.place else { return &[] };
        self.logs.get(id).map_or(&[], |log| &log.messages)
    }

    /// The name of somebody who wrote a message in the open Circle.
    pub fn sender(&self, message: &Message) -> String {
        let Some(Place::Circle(id)) = &self.place else { return String::new() };
        let circle = self.state.circles.iter().find(|c| c.id == *id);
        let member = circle.and_then(|c| c.members.iter().find(|m| Some(&m.id) == message.sender.as_ref()));
        member.map_or("Unbekannt".into(), |m| visible(&m.name))
    }

    fn button(&self, key: impl Into<String>, label: impl Into<String>, action: Action) -> Item {
        let key = key.into();
        Item::Button { busy: self.busy.contains(&key), key, label: label.into(), action }
    }

    /// A button that asks once more.
    fn careful(&self, items: &mut Vec<Item>, key: &str, label: &str, question: &str, sure: &str, command: Command) {
        if self.asking.as_deref() == Some(key) {
            items.push(text(Look::Warning, question));
            items.push(self.button(format!("{key}-back"), "Zurück", Action::DoNotAsk));
            items.push(self.button(format!("{key}-sure"), sure, Action::Run(command)));
        } else {
            items.push(self.button(key, label, Action::Ask(key.into())));
        }
    }

    fn nobody_found(&self, items: &mut Vec<Item>) {
        if self.state.network.nobody_found {
            items.push(Item::Gap);
            items.push(text(
                Look::Hint,
                "Bisher ist niemand zu finden. Ein Gastnetz trennt seine Geräte oft voneinander, und eine Firewall kann die Verbindung verhindern.",
            ));
        }
    }

    fn create_items(&self) -> Vec<Item> {
        let field = |key: &str, label, hint, enter| Item::Field { key: key.into(), label, hint, enter };
        vec![
            field("name", "Dein Name", "", Enter::Next),
            Item::Gap,
            field("others", "Die anderen, eine Person pro Zeile", "", Enter::NewLine),
            Item::Gap,
            field("server", "Server", "https://…", Enter::Next),
            Item::Gap,
            text(Look::Hint, "Wer dabei ist, steht danach fest. Über den Server laufen nur verschlüsselte Nachrichten."),
            Item::Gap,
            self.button("create", "Circle gründen", Action::Create),
        ]
    }

    fn join_items(&self) -> Vec<Item> {
        let mut items = Vec::new();
        match self.state.code_entry {
            Some(entry @ (CodeEntry::Waiting | CodeEntry::Running)) => {
                items.push(text(
                    Look::Plain,
                    if entry == CodeEntry::Waiting {
                        "Noch kein Gerät mit diesem Code gefunden. Beide Geräte müssen im selben WLAN sein."
                    } else {
                        "Gerät gefunden. Der Code wird geprüft …"
                    },
                ));
                items.push(self.button("cancel-code", "Abbrechen", Action::Run(Command::CancelCode)));
            }
            entry => {
                match entry {
                    Some(CodeEntry::Wrong) => {
                        items.push(text(Look::Warning, "Der Code war falsch und ist verbraucht. Lass dir einen neuen zeigen."));
                        items.push(Item::Gap);
                    }
                    Some(CodeEntry::Refused) => {
                        items.push(text(Look::Warning, "Dieser Code lässt sich auf diesem Computer nicht verwenden. Hat er in diesem Circle schon einmal geantwortet, braucht ihr einen neuen Circle."));
                        items.push(Item::Gap);
                    }
                    _ => {}
                }
                items.push(Item::Field { key: "code".into(), label: "Code vom anderen Bildschirm", hint: "NNN-PPPP-PPPP", enter: Enter::Do(Action::EnterCode) });
                items.push(self.button("code-go", "Weiter", Action::EnterCode));
            }
        }
        self.nobody_found(&mut items);
        items.extend([
            Item::Gap,
            text(Look::Hint, "Ohne gemeinsames WLAN geht es auch mit einem Einladungstext."),
            Item::Field { key: "invitation".into(), label: "Einladungstext", hint: "hier einfügen", enter: Enter::Next },
            self.button("invitation-go", "Einladung annehmen", Action::AcceptInvitation),
        ]);
        items
    }

    fn formation_items(&self, f: &Formation) -> Vec<Item> {
        let id = || f.id.clone();
        let mut items = Vec::new();
        if let Some(reason) = &f.stopped {
            items.push(text(Look::Plain, "Dieser Circle ist nicht zustande gekommen."));
            items.push(text(Look::Hint, visible(reason)));
            items.push(self.button("remove", "Entfernen", Action::Run(Command::Remove { formation: id() })));
            return items;
        }
        if let Some(problem) = &f.problem {
            items.push(text(Look::Warning, "Es geht gerade nicht weiter."));
            items.push(text(Look::Hint, visible(problem)));
            items.push(self.button("retry", "Noch einmal versuchen", Action::Run(Command::Retry { formation: id() })));
            items.push(Item::Gap);
        }
        match f.stage {
            Stage::Pairing => {
                items.push(text(Look::Plain, "Lade eine Person nach der anderen ein. Am sichersten ist es, wenn ihr nebeneinander sitzt."));
                for person in f.people.iter().filter(|p| !p.own) {
                    items.push(Item::Gap);
                    self.person_items(&mut items, f, person);
                }
            }
            Stage::Checking | Stage::Consent => self.invited_items(&mut items, f),
            other => {
                items.push(text(Look::Plain, format!("{} …", stage(other))));
                if !f.creator {
                    items.push(text(Look::Hint, "Du bist dabei. Lass das Programm offen, bis der Circle steht."));
                }
            }
        }
        self.nobody_found(&mut items);
        if f.stage != Stage::Consent {
            items.push(Item::Gap);
            let stop = Command::Stop { formation: id() };
            self.careful(&mut items, "stop", "Abbrechen", "Den Circle nicht gründen? Das gilt für alle.", "Ja, abbrechen", stop);
        }
        items
    }

    /// Creator: where the pairing with one person stands.
    fn person_items(&self, items: &mut Vec<Item>, f: &Formation, person: &Person) {
        let (formation, slot) = (|| f.id.clone(), || person.slot.clone());
        let key = |name: &str| format!("{name}-{}", person.slot);
        let offer = || Action::Run(Command::OfferCode { formation: formation(), slot: slot() });
        items.push(text(Look::Heading, visible(&person.name)));
        if person.joined {
            items.push(text(Look::Hint, "ist dabei"));
            return;
        }
        match &person.pairing {
            Some(SlotPairing::Code { code, expires_at }) => {
                items.push(text(Look::Plain, "Diesen Code auf dem anderen Gerät eintippen:"));
                items.push(text(Look::Code, code));
                let valid = match expires_at.saturating_sub(self.now).div_ceil(60) {
                    0 => "Abgelaufen.".into(),
                    1 => "Noch eine Minute gültig und für einen Versuch.".into(),
                    minutes => format!("Noch {minutes} Minuten gültig und für einen Versuch."),
                };
                items.push(text(Look::Hint, format!("{valid} War er falsch eingetippt, zeig einen neuen.")));
                items.push(self.button(key("offer-again"), "Neuer Code", offer()));
            }
            Some(SlotPairing::Compare { digits }) => {
                items.push(text(Look::Code, digits));
                items.push(text(Look::Plain, "Zeigt das andere Gerät dieselben vier Ziffern?"));
                items.push(self.button(key("confirm"), "Ja, dieselben Ziffern", Action::Run(Command::ConfirmCode { slot: slot() })));
                items.push(self.button(key("reject"), "Nein, andere Ziffern", Action::Run(Command::RejectCode { slot: slot() })));
                items.push(text(
                    Look::Hint,
                    "Vergleicht direkt auf beiden Bildschirmen. Unterscheiden sich die Ziffern, hat womöglich ein anderes Gerät den Code benutzt.",
                ));
            }
            Some(SlotPairing::Failed { failures }) => {
                items.push(text(Look::Warning, format!("Der Versuch ist fehlgeschlagen ({failures} von 3).")));
                items.push(self.button(key("offer-new"), "Neuen Code zeigen", offer()));
            }
            Some(SlotPairing::Stopped) => {
                items.push(text(
                    Look::Warning,
                    "Drei Versuche sind fehlgeschlagen. Vielleicht hat jemand einen Code mitgelesen. Mach nur weiter, wenn du den Grund kennst.",
                ));
                let go_on = Command::ContinueCodePairing { formation: formation(), slot: slot() };
                items.push(self.button(key("continue"), "Trotzdem weiter", Action::Run(go_on)));
            }
            None => {
                items.push(self.button(key("offer"), "Code zeigen", offer()));
                match self.texts.get(&person.slot) {
                    None => {
                        let invite = Command::Invitation { formation: formation(), slot: slot() };
                        items.push(self.button(key("invite"), "Ohne gemeinsames WLAN: Einladungstext zeigen", Action::Run(invite)));
                    }
                    Some(invitation) => {
                        items.push(self.button(key("show"), "Einladungstext noch einmal zeigen", Action::Show(invitation.clone())));
                        items.push(Item::Field { key: key("answer"), label: "Antwort der Person", hint: "hier einfügen", enter: Enter::Next });
                        let accept = Action::AcceptAnswer { formation: formation(), slot: slot() };
                        items.push(self.button(key("answer-go"), "Antwort übernehmen", accept));
                    }
                }
            }
        }
    }

    /// Invitee: the digits, then the question whether to join.
    fn invited_items(&self, items: &mut Vec<Item>, f: &Formation) {
        if let Some(digits) = &f.digits {
            items.push(text(Look::Plain, "Vergleicht diese vier Ziffern auf beiden Bildschirmen."));
            items.push(text(Look::Code, digits));
        }
        if f.stage == Stage::Checking {
            match self.texts.get(&f.id) {
                Some(answer) if f.by_text => {
                    items.push(text(Look::Plain, "Schick deine Antwort an die Person zurück, die dich einlädt."));
                    items.push(self.button("show-answer", "Antwort noch einmal zeigen", Action::Show(answer.clone())));
                }
                _ => items.push(text(Look::Plain, "Die einladende Person bestätigt die Ziffern jetzt auf ihrem Gerät.")),
            }
            return;
        }
        items.push(text(Look::Heading, "Mit diesen Personen:"));
        for person in f.people.iter().filter(|p| !p.own) {
            let invites = if person.joined && f.people.len() > 2 { " (lädt dich ein)" } else { "" };
            items.push(text(Look::Plain, format!("- {}{invites}", visible(&person.name))));
        }
        items.push(text(Look::Plain, format!("Über den Server {}", visible(f.server.as_deref().unwrap_or("unbekannt")))));
        items.push(Item::Gap);
        if f.digits.is_none() && !f.by_text {
            items.push(text(Look::Warning, "Nach dem Neustart steht nicht mehr fest, ob ihr die vier Ziffern verglichen habt. Ohne den Vergleich ist kein Beitritt möglich. Brich ab und lass dich zu einem neuen Circle einladen."));
        } else {
            if f.digits.is_some() {
                items.push(text(Look::Plain, "Tritt nur bei, wenn das andere Gerät dieselben Ziffern zeigt."));
            }
            items.push(self.button("consent", "Beitreten", Action::Run(Command::Consent { formation: f.id.clone() })));
        }
        items.push(self.button("decline", "Nicht beitreten", Action::Run(Command::Decline { formation: f.id.clone() })));
    }

    fn chat_items(&self, c: &Circle) -> Vec<Item> {
        let formation = || c.id.clone();
        let mut items = Vec::new();
        let problem = c.problem.as_ref().map(|p| format!("Es gibt ein Problem: {}", visible(p)));
        for (holds, notice) in [
            (c.closed, "Dieser Circle ist geschlossen."),
            (c.leaving, "Du verlässt diesen Circle. Der Server hat es noch nicht bestätigt."),
            (c.blocked.is_some(), "In diesem Circle lässt sich nichts mehr lesen oder senden."),
            (c.history_incomplete, "Hier fehlen Nachrichten. Sie lassen sich nicht mehr lesen."),
            (c.offline && !c.closed, "Der Server ist gerade nicht erreichbar."),
            (problem.is_some(), problem.as_deref().unwrap_or_default()),
        ] {
            if holds {
                items.push(text(Look::Warning, notice));
            }
        }
        items.push(Item::Log);
        let unsent = |m: &&Message| m.own && matches!(m.delivery, Delivery::NotSent | Delivery::Failed);
        if let Some(message) = self.messages().iter().find(unsent).filter(|_| !c.closed) {
            let start: String = visible(message.text.as_deref().unwrap_or_default()).chars().take(16).collect();
            let again = Command::SendAgain { formation: formation(), message: message.id.clone() };
            items.push(self.button(format!("again-{}", message.id), format!("Noch einmal senden: {start} …"), Action::Run(again)));
        }
        if c.closed {
            let remove = Command::Remove { formation: formation() };
            self.careful(&mut items, "remove", "Entfernen", "Den Circle und seine Nachrichten von diesem Computer löschen?", "Ja, löschen", remove);
        } else if !c.leaving {
            let leave = Command::Leave { formation: formation() };
            let question = "Wer einen Circle verlässt, schließt ihn für alle. Danach kann niemand mehr schreiben.";
            self.careful(&mut items, "leave", "Verlassen", question, "Verlassen und schließen", leave);
        }
        if !c.closed && !c.leaving && c.blocked.is_none() {
            items.push(Item::Field { key: draft(&c.id), label: "", hint: "Nachricht", enter: Enter::Do(Action::Send(formation())) });
        }
        items
    }

    // Keys

    /// The field or button that has the keyboard.
    pub fn focused(&self) -> Option<Item> {
        let focus = self.focus.as_deref()?;
        self.items().into_iter().find(|i| i.key() == Some(focus))
    }

    pub fn paste(&mut self, pasted: &str) {
        if let (false, None, Some(Item::Field { key, enter, .. })) = (self.in_list, &self.alone, self.focused()) {
            // An invitation is one word, however a program has broken it up.
            let one_word = enter == Enter::Next && (key == "invitation" || key.starts_with("answer-"));
            let pasted = if one_word { pasted.split_whitespace().collect() } else { pasted.to_owned() };
            self.fields.entry(key).or_default().insert(&pasted, many_lines(&enter));
        }
    }

    pub fn key(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.alone.is_some() {
            if matches!(key.code, KeyCode::Enter | KeyCode::Esc) {
                self.alone = None;
            }
            return;
        }
        if self.in_list {
            self.list_key(key.code);
            return;
        }
        match key.code {
            KeyCode::Esc => self.in_list = true,
            KeyCode::Tab => self.step(true),
            KeyCode::BackTab => self.step(false),
            KeyCode::PageUp => self.scrolled += self.page.max(2) - 1,
            KeyCode::PageDown => self.scrolled = self.scrolled.saturating_sub(self.page.max(2) - 1),
            code => match self.focused() {
                Some(Item::Field { key: field, enter, .. }) => self.field_key(field, enter, code, key.modifiers),
                Some(Item::Button { key, action, busy: false, .. }) if code == KeyCode::Enter => self.act(key, action),
                _ => match code {
                    KeyCode::Down => self.step(true),
                    KeyCode::Up => self.step(false),
                    KeyCode::Left => self.in_list = true,
                    _ => {}
                },
            },
        }
    }

    fn list_key(&mut self, code: KeyCode) {
        let list = self.list();
        let next = match (code, &self.place) {
            (KeyCode::Up, Some(_)) => self.selected().saturating_sub(1),
            (KeyCode::Down, Some(_)) => (self.selected() + 1).min(list.len() - 1),
            (KeyCode::Home, _) => 0,
            (KeyCode::End, _) => list.len() - 1,
            (KeyCode::Up | KeyCode::Down, None) => 0,
            (KeyCode::Enter | KeyCode::Tab | KeyCode::Right, _) => {
                self.select(list[self.selected()].0.clone());
                self.enter();
                return;
            }
            _ => return,
        };
        self.select(list[next].0.clone());
    }

    fn step(&mut self, forward: bool) {
        let keys: Vec<String> = self.items().iter().filter_map(|i| i.key().map(Into::into)).collect();
        if keys.is_empty() {
            return;
        }
        let at = keys.iter().position(|k| Some(k) == self.focus.as_ref());
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => keys.len() - 1,
            (Some(i), true) => (i + 1) % keys.len(),
            (Some(i), false) => (i + keys.len() - 1) % keys.len(),
        };
        self.focus = Some(keys[next].clone());
    }

    fn field_key(&mut self, key: String, enter: Enter, code: KeyCode, modifiers: KeyModifiers) {
        let (alt, control) = (modifiers.contains(KeyModifiers::ALT), modifiers.contains(KeyModifiers::CONTROL));
        let lines = many_lines(&enter);
        let width = self.width;
        let field = self.fields.entry(key.clone()).or_default();
        match code {
            // Ctrl-J is what terminals send for a line break.
            KeyCode::Enter if alt && lines => field.insert("\n", true),
            KeyCode::Char('j') if control && lines => field.insert("\n", true),
            KeyCode::Enter => match enter {
                Enter::Next => self.step(true),
                Enter::NewLine => field.insert("\n", true),
                Enter::Do(action) => self.act(key, action),
            },
            KeyCode::Char('a') if control => field.home(),
            // What some terminals send for the backspace key.
            KeyCode::Char('h') if control => field.backspace(),
            KeyCode::Char('e') if control => field.end(),
            // Alt Gr is reported as both on Windows.
            KeyCode::Char(c) if alt == control => field.insert(c.encode_utf8(&mut [0; 4]), false),
            KeyCode::Backspace => field.backspace(),
            KeyCode::Delete => field.delete(),
            KeyCode::Left => field.left(),
            KeyCode::Right => field.right(),
            KeyCode::Home => field.home(),
            KeyCode::End => field.end(),
            KeyCode::Up | KeyCode::Down => {
                let down = code == KeyCode::Down;
                let moved = field.vertical(down, width);
                // In a chat the arrows stay in the message.
                if !moved && !key.starts_with("draft-") {
                    self.step(down);
                }
            }
            _ => {}
        }
    }

    fn typed(&self, key: &str) -> String {
        self.fields.get(key).map_or(String::new(), |f| f.text().trim().into())
    }

    fn run(&mut self, key: String, command: Command) {
        self.failure = None;
        if self.busy.insert(key.clone()) {
            self.tasks.push(Task { command, key, revision: None });
        }
    }

    fn act(&mut self, key: String, action: Action) {
        self.failure = None;
        match action {
            Action::Run(command) => {
                self.asking = None;
                self.run(key, command);
            }
            Action::Ask(what) => {
                // Not on the button that does it.
                self.focus = Some(format!("{what}-back"));
                self.asking = Some(what);
            }
            Action::DoNotAsk => self.focus = self.asking.take(),
            Action::Create => {
                let others: Vec<String> = self.typed("others").lines().map(str::trim).filter(|l| !l.is_empty()).map(Into::into).collect();
                let (name, server) = (self.typed("name"), self.typed("server"));
                let missing = [
                    (name.is_empty(), "name", "Trag deinen Namen ein."),
                    (others.is_empty(), "others", "Trag mindestens eine andere Person ein."),
                    (server.is_empty(), "server", "Trag einen Server ein."),
                ];
                match missing.into_iter().find(|(is, ..)| *is) {
                    Some((_, field, failure)) => (self.focus, self.failure) = (Some(field.into()), Some(failure.into())),
                    None => self.run(key, Command::Create { name, others, server }),
                }
            }
            Action::EnterCode => self.run("code-go".into(), Command::EnterCode { code: self.typed("code") }),
            Action::AcceptInvitation => self.run(key, Command::AcceptInvitation { invitation: self.typed("invitation") }),
            Action::AcceptAnswer { formation, slot } => {
                self.run(key, Command::AcceptAnswer { formation, answer: self.typed(&format!("answer-{slot}")) });
            }
            Action::Send(formation) => {
                let text = self.field(&key).text().to_owned();
                if text.trim().is_empty() {
                    return;
                }
                if text.len() > LONGEST {
                    self.failure = Some(failure(&Failure { code: "textLength", message: String::new() }));
                    return;
                }
                self.fields.remove(&key);
                self.scrolled = 0;
                // Several may be on their way, so nothing is busy.
                self.tasks.push(Task { command: Command::Send { formation, text }, key: String::new(), revision: None });
            }
            Action::Show(shown) => {
                self.alone = Some(if key == "show-answer" { answer_text(shown) } else { invitation(shown) });
            }
        }
    }
}

fn draft(formation: &str) -> String {
    format!("draft-{formation}")
}

pub fn many_lines(enter: &Enter) -> bool {
    matches!(enter, Enter::NewLine | Enter::Do(Action::Send(_)))
}

fn invitation(text: String) -> Alone {
    Alone { note: "Schick diesen Text nur der eingeladenen Person, auf einem Weg, dem ihr beide vertraut.", text }
}

fn answer_text(text: String) -> Alone {
    Alone { note: "Schick diese Antwort an die Person zurück, die dich einlädt.", text }
}
