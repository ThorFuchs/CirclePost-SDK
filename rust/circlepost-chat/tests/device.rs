//! Several devices in one process, with the messages of a formation in a
//! directory or in the local network and a CirclePost provider in memory.

#[path = "../../circlepost/tests/common/mod.rs"]
mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use circlepost::{
    AuthorizationKeyStore, BoxFuture, CirclePostClient, DeliveryOrigin, HttpRequest, HttpResponse, InMemoryKeyStore, Transport, TransportFailure,
};
use circlepost_chat::{
    Carrier, ChatDevice, Circle, CodeEntry, Command, Delivery, Error, Formation, Message, Reply, SlotPairing, Stage, State, Way,
};
use common::{FakeProvider, FAKE_ORIGIN};

/// The provider, until the network is switched off.
#[derive(Clone)]
struct Network {
    provider: FakeProvider,
    off: Arc<AtomicBool>,
}

impl Transport for Network {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<HttpResponse, TransportFailure>> {
        if self.off.load(Ordering::SeqCst) {
            return Box::pin(async { Err(TransportFailure::Network("off".into())) });
        }
        self.provider.send(request)
    }
}

struct World {
    dir: tempfile::TempDir,
    provider: FakeProvider,
    lan: bool,
}

/// A person with a computer.
struct Person {
    home: PathBuf,
    via: Option<PathBuf>,
    keys: Arc<InMemoryKeyStore>,
    network: Network,
    device: Option<ChatDevice>,
}

impl World {
    fn new(lan: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("shared")).unwrap();
        World { dir, provider: FakeProvider::default(), lan }
    }

    async fn person(&self, name: &str) -> Person {
        let mut person = Person {
            home: self.dir.path().join(name),
            via: (!self.lan).then(|| self.dir.path().join("shared")),
            keys: Arc::new(InMemoryKeyStore::default()),
            network: Network { provider: self.provider.clone(), off: Arc::default() },
            device: None,
        };
        person.start().await;
        person
    }

    async fn people<const N: usize>(&self, names: [&str; N]) -> Vec<Person> {
        let mut people = Vec::new();
        for name in names {
            people.push(self.person(name).await);
        }
        people
    }
}

struct Log(std::sync::Mutex<Vec<String>>, std::sync::OnceLock<std::time::Instant>);
static LOG: Log = Log(std::sync::Mutex::new(Vec::new()), std::sync::OnceLock::new());
impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        let t = LOG.1.get_or_init(std::time::Instant::now).elapsed().as_millis();
        self.0.lock().unwrap().push(format!("{t} {:?} {}: {}", std::thread::current().id(), r.target(), r.args()));
    }
    fn flush(&self) {}
}

async fn open(home: &Path, via: Option<&Path>, keys: Arc<InMemoryKeyStore>, network: Network) -> Result<ChatDevice, Error> {
    let carrier = Carrier::open(via.map_or(Way::Lan, Way::Directory)).unwrap();
    let keys: Arc<dyn AuthorizationKeyStore> = keys;
    let client = move |origin: DeliveryOrigin| Ok(CirclePostClient::new(origin, network.clone()));
    ChatDevice::open(home, keys, carrier, Arc::new(client)).await
}

impl Person {
    async fn start(&mut self) {
        let device = open(&self.home, self.via.as_deref(), self.keys.clone(), self.network.clone()).await;
        self.device = Some(device.unwrap());
    }

    async fn restart(&mut self) {
        self.device.take().unwrap().close().await;
        self.start().await;
    }

    fn device(&self) -> &ChatDevice {
        self.device.as_ref().unwrap()
    }

    async fn run(&self, command: Command) -> Reply {
        let what = format!("{command:?}");
        self.device().run(command).await.unwrap_or_else(|e| panic!("{what}: {e}"))
    }

    fn state(&self) -> State {
        self.device().state().borrow().clone()
    }

    /// Waits for a state in which `find` finds something.
    #[track_caller]
    fn sees<T>(&self, what: &str, find: impl Fn(&State) -> Option<T>) -> impl std::future::Future<Output = T> {
        let (mut states, what) = (self.device().state(), format!("{what} ({})", std::panic::Location::caller()));
        async move {
            let wait = tokio::time::timeout(Duration::from_secs(60), async {
                loop {
                    if let Some(found) = find(&states.borrow_and_update()) {
                        return found;
                    }
                    states.changed().await.unwrap();
                }
            });
            match wait.await {
                Ok(found) => found,
                Err(_) => {
                    LOG.0.lock().unwrap().iter().for_each(|l| println!("LOG {l}"));
                    panic!("not seen: {what}\n{:#?}", states.borrow())
                }
            }
        }
    }

    async fn create(&self, name: &str, others: &[&str]) -> Formation {
        let others = others.iter().map(|s| s.to_string()).collect();
        let command = Command::Create { name: name.into(), others, server: FAKE_ORIGIN.into() };
        assert!(matches!(self.run(command).await, Reply::Formation(_)));
        self.state().formations.last().unwrap().clone()
    }

    /// A code for this person.
    async fn code(&self, formation: &Formation, name: &str) -> String {
        let slot = slot(formation, name);
        self.run(Command::OfferCode { formation: formation.id.clone(), slot }).await;
        match pairing(&self.state(), name) {
            Some(SlotPairing::Code { code, .. }) => code,
            other => panic!("{other:?}"),
        }
    }

    async fn type_code(&self, code: &str) {
        self.run(Command::EnterCode { code: code.into() }).await;
    }

    async fn messages(&self) -> Vec<Message> {
        let formation = self.state().circles[0].id.clone();
        match self.run(Command::Messages { formation }).await {
            Reply::Messages(messages) => messages,
            other => panic!("{other:?}"),
        }
    }

    async fn send(&self, text: &str) -> Result<Reply, Error> {
        let formation = self.state().circles[0].id.clone();
        self.device().run(Command::Send { formation, text: text.into() }).await
    }

    /// Waits until the messages are as `wanted` says.
    async fn reads(&self, what: &str, wanted: impl Fn(&[Message]) -> bool) -> Vec<Message> {
        for _ in 0..300 {
            let messages = self.messages().await;
            if wanted(&messages) {
                return messages;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        panic!("not read: {what}\n{:#?}", self.messages().await);
    }

    async fn circle(&self) -> Circle {
        self.sees("an active Circle", |s| s.circles.first().cloned()).await
    }
}

fn person<'a>(formation: &'a Formation, name: &str) -> &'a circlepost_chat::Person {
    formation.people.iter().find(|p| p.name == name).unwrap()
}

fn slot(formation: &Formation, name: &str) -> String {
    person(formation, name).slot.clone()
}

fn pairing(state: &State, name: &str) -> Option<SlotPairing> {
    person(state.formations.first()?, name).pairing.clone()
}

fn compare(state: &State, name: &str) -> Option<String> {
    match pairing(state, name)? {
        SlotPairing::Compare { digits } => Some(digits),
        _ => None,
    }
}

/// Pairs with a code, compares the digits and joins.
async fn pair(creator: &Person, invitee: &Person, formation: &Formation, name: &str) {
    invitee.type_code(&creator.code(formation, name).await).await;
    confirm(creator, invitee, formation, name).await;
}

async fn confirm(creator: &Person, invitee: &Person, formation: &Formation, name: &str) {
    let digits = creator.sees("the digits", |s| compare(s, name)).await;
    creator.run(Command::ConfirmCode { slot: slot(formation, name) }).await;
    let asked = |s: &State| s.formations.first().filter(|f| f.stage == Stage::Consent).cloned();
    let seen = invitee.sees("the question to join", asked).await;
    assert_eq!((seen.digits, seen.server.as_deref(), seen.creator), (Some(digits), Some(FAKE_ORIGIN), false));
    invitee.run(Command::Consent { formation: seen.id }).await;
    creator.sees("the person as joined", |s| s.formations.first().is_none_or(|f| person(f, name).joined).then_some(())).await;
}

async fn form(people: &[Person], names: &[&str]) {
    let formation = people[0].create(names[0], &names[1..]).await;
    for (person, name) in people.iter().zip(names).skip(1) {
        pair(&people[0], person, &formation, name).await;
    }
    for person in people {
        person.circle().await;
        assert_eq!(person.state().formations, []);
    }
}

fn texts(messages: &[Message]) -> Vec<&str> {
    messages.iter().map(|m| m.text.as_deref().unwrap()).collect()
}

fn settled(count: usize) -> impl Fn(&[Message]) -> bool {
    move |m| m.len() == count && m.iter().all(|m| m.delivery == Delivery::Stored)
}

#[tokio::test(flavor = "multi_thread")]
async fn three_devices_form_a_circle_and_chat() {
    let w = World::new(false);
    let mut people = w.people(["anna", "eva", "jan"]).await;
    form(&people, &["Anna", "Eva", "Jan"]).await;
    for (person, own) in people.iter().zip(["Anna", "Eva", "Jan"]) {
        let circle = person.circle().await;
        let mut names: Vec<_> = circle.members.iter().map(|m| m.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["Anna", "Eva", "Jan"]);
        assert_eq!(circle.members.iter().filter(|m| m.own).map(|m| m.name.as_str()).collect::<Vec<_>>(), [own]);
    }

    // All write at the same moment: the log decides about the order.
    let sent = tokio::join!(people[0].send("Hallo"), people[1].send("Grüße 👋"), people[2].send("Moin"));
    for sent in [sent.0, sent.1, sent.2] {
        sent.unwrap();
    }
    let mut logs = Vec::new();
    for person in &people {
        let mut messages = person.reads("three messages", settled(3)).await;
        assert_eq!(messages.iter().filter(|m| m.own).count(), 1);
        messages.sort_by_key(|m| m.sequence);
        logs.push(texts(&messages).join("|"));
    }
    assert_eq!(logs[0], logs[1]);
    assert_eq!(logs[0], logs[2]);

    // What Eva misses while her program is closed comes later, and what she
    // had read is still there.
    people[1].device.take().unwrap().close().await;
    people[0].send("Bist du da?").await.unwrap();
    people[1].start().await;
    people[1].circle().await;
    let messages = people[1].reads("the missed message", settled(4)).await;
    assert_eq!(texts(&messages)[3], "Bist du da?");

    // One leaves, and the Circle is closed for all.
    let formation = people[2].circle().await.id;
    let early = people[2].device().run(Command::Remove { formation: formation.clone() }).await;
    assert_eq!(early.unwrap_err().code(), "notClosed");
    people[2].run(Command::Leave { formation: formation.clone() }).await;
    for person in &people {
        person.sees("the closed Circle", |s| s.circles.first().filter(|c| c.closed).cloned()).await;
        assert_eq!(person.messages().await.len(), 4);
        assert_eq!(person.send("zu spät").await.unwrap_err().code(), "closed");
    }
    people[2].run(Command::Remove { formation: formation.clone() }).await;
    assert_eq!(people[2].state(), State::default());
    people[2].restart().await;
    assert_eq!(people[2].state(), State::default());
    let gone = people[2].device().run(Command::Messages { formation }).await;
    assert!(matches!(gone, Err(Error::Unknown)));
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_codes_and_restarts() {
    let w = World::new(false);
    let mut people = w.people(["anna", "eva", "x1", "x2", "x3"]).await;
    assert!(matches!(people[1].device().run(Command::EnterCode { code: "12345".into() }).await, Err(Error::NotACode)));
    let formation = people[0].create("Anna", &["Eva"]).await;
    let code = people[0].code(&formation, "Eva").await;
    let last = if code.ends_with('A') { "B" } else { "A" };
    people[1].type_code(&format!("{}{last}", &code[..code.len() - 1])).await;
    people[1].sees("the wrong code", |s| (s.code_entry == Some(CodeEntry::Wrong)).then_some(())).await;
    // Others answer: the digits differ.
    for (failures, other) in (1..).zip(&people[2..]) {
        other.type_code(&people[0].code(&formation, "Eva").await).await;
        people[0].sees("the digits", |s| compare(s, "Eva")).await;
        people[0].run(Command::RejectCode { slot: slot(&formation, "Eva") }).await;
        assert_eq!(pairing(&people[0].state(), "Eva"), Some(SlotPairing::Failed { failures }));
    }
    let (id, eva) = (formation.id.clone(), slot(&formation, "Eva"));
    people[0].run(Command::OfferCode { formation: id.clone(), slot: eva.clone() }).await;
    assert_eq!(pairing(&people[0].state(), "Eva"), Some(SlotPairing::Stopped));
    people[0].run(Command::ContinueCodePairing { formation: id.clone(), slot: eva }).await;
    assert!(matches!(pairing(&people[0].state(), "Eva"), Some(SlotPairing::Code { .. })));

    // Whoever has answered once cannot use another code.
    people[2].type_code(&people[0].code(&formation, "Eva").await).await;
    people[2].sees("the refusal", |s| (s.code_entry == Some(CodeEntry::Refused)).then_some(())).await;

    // A code ends with the program, the formation does not.
    people[0].restart().await;
    assert_eq!(pairing(&people[0].state(), "Eva"), None);
    people[1].type_code(&people[0].code(&formation, "Eva").await).await;
    let digits = people[0].sees("the digits", |s| compare(s, "Eva")).await;
    people[0].run(Command::ConfirmCode { slot: slot(&formation, "Eva") }).await;
    let consent = |s: &State| s.formations.first().filter(|f| f.stage == Stage::Consent).cloned();
    let asked = people[1].sees("the question", consent).await;
    assert_eq!((asked.digits, asked.by_text), (Some(digits), false));
    people[1].restart().await;
    // Nobody can show the digits any more, and the state says so.
    let asked = people[1].sees("the question", consent).await;
    assert_eq!((asked.digits, asked.by_text), (None, false));
    people[1].run(Command::Consent { formation: id }).await;
    people[0].circle().await;
    people[1].circle().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_by_text_declining_and_stopping() {
    let w = World::new(false);
    let people = w.people(["anna", "eva"]).await;
    let formation = people[0].create("Anna", &["Eva"]).await;
    let (id, eva) = (formation.id.clone(), slot(&formation, "Eva"));
    let Reply::Text(invitation) = people[0].run(Command::Invitation { formation: id.clone(), slot: eva }).await else { panic!() };
    let Reply::Answer { formation: own, answer } = people[1].run(Command::AcceptInvitation { invitation }).await else { panic!() };
    people[0].run(Command::AcceptAnswer { formation: id.clone(), answer }).await;
    let consent = |s: &State| s.formations.first().filter(|f| f.stage == Stage::Consent).cloned();
    let asked = people[1].sees("the question", consent).await;
    assert_eq!((asked.digits, asked.by_text), (None, true));
    assert_eq!(people[1].keys_of(&own), 1);
    people[1].run(Command::Decline { formation: own.clone() }).await;
    assert_eq!(people[1].state().formations, []);
    assert_eq!(people[1].keys_of(&own), 0);
    people[0].run(Command::Stop { formation: id }).await;
    assert_eq!(people[0].state().formations, []);

    // With three people the formation waits for the last one; then its
    // creator stops it.
    let formation = people[0].create("Anna", &["Eva", "Jan"]).await;
    pair(&people[0], &people[1], &formation, "Eva").await;
    people[0].run(Command::Stop { formation: formation.id }).await;
    let stopped = people[1].sees("the end", |s| s.formations.first().filter(|f| f.stopped.is_some()).cloned()).await;
    people[1].run(Command::Remove { formation: stopped.id.clone() }).await;
    assert_eq!(people[1].state().formations, []);
    assert_eq!(people[1].keys_of(&stopped.id), 0);
}

impl Person {
    fn keys_of(&self, formation: &str) -> usize {
        let id = circlepost::FormationId::parse(formation).unwrap();
        circlepost::AuthorizationKeySlot::ALL.iter().filter(|slot| self.keys.load(id, **slot).unwrap().is_some()).count()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_shows_what_became_of_it() {
    let w = World::new(false);
    let mut people = w.people(["anna", "eva"]).await;
    form(&people, &["Anna", "Eva"]).await;
    assert_eq!(people[0].send("").await.unwrap_err().code(), "textLength");

    // Without a network nothing was sent, and the message waits.
    people[0].network.off.store(true, Ordering::SeqCst);
    assert_eq!(people[0].send("eins").await.unwrap_err().code(), "server");
    let messages = people[0].messages().await;
    assert_eq!((texts(&messages), messages[0].delivery), (vec!["eins"], Delivery::NotSent));
    people[0].sees("that it is offline", |s| s.circles[0].offline.then_some(())).await;
    people[0].network.off.store(false, Ordering::SeqCst);
    people[0].sees("that it is online", |s| (!s.circles[0].offline).then_some(())).await;
    let again = Command::SendAgain { formation: people[0].circle().await.id, message: messages[0].id.clone() };
    people[0].run(again.clone()).await;
    people[0].reads("the message as stored", settled(1)).await;
    // Once is enough.
    people[0].run(again).await;

    // The server does not say whether it has the message. The program ends,
    // and the next start finds out.
    w.provider.state().hold_appends = 1;
    people[0].send("zwei").await.unwrap();
    let messages = people[0].messages().await;
    assert_eq!(messages[1].delivery, Delivery::Sending);
    people[0].restart().await;
    people[0].reads("the second message as stored", settled(2)).await;
    let messages = people[1].reads("both messages", settled(2)).await;
    assert_eq!(texts(&messages), ["eins", "zwei"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_has_one_program() {
    let w = World::new(false);
    let mut anna = w.person("anna").await;
    let second = open(&anna.home, anna.via.as_deref(), anna.keys.clone(), anna.network.clone()).await;
    assert!(matches!(second, Err(Error::AlreadyOpen)));
    anna.restart().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_in_the_local_network() {
    let _ = log::set_logger(&LOG);
    log::set_max_level(log::LevelFilter::Debug);
    let w = World::new(true);
    let people = w.people(["anna", "eva", "jan"]).await;
    form(&people, &["Anna", "Eva", "Jan"]).await;
    people[2].send("Hallo").await.unwrap();
    people[0].reads("the message", settled(1)).await;

    // Eva's program is closed while Anna stops the next formation, and gets
    // to know it later.
    LOG.0.lock().unwrap().clear();
    let mut people = w.people(["anna2", "eva2"]).await;
    let formation = people[0].create("Anna", &["Eva", "Jan"]).await;
    pair(&people[0], &people[1], &formation, "Eva").await;
    log::debug!("TEST close");
    people[1].device.take().unwrap().close().await;
    log::debug!("TEST stop");
    people[0].run(Command::Stop { formation: formation.id }).await;
    log::debug!("TEST start");
    people[1].start().await;
    log::debug!("TEST started");
    people[1].sees("the end", |s| s.formations.first().and_then(|f| f.stopped.clone())).await;
}

#[test]
fn the_json_of_commands_and_state() {
    let command = |json: &str| serde_json::from_str::<Command>(json);
    let send = Command::Send { formation: "f".into(), text: "Hallo".into() };
    assert_eq!(command(r#"{"command":"send","formation":"f","text":"Hallo"}"#).unwrap(), send);
    assert_eq!(command(r#"{"command":"cancelCode"}"#).unwrap(), Command::CancelCode);
    assert!(command(r#"{"command":"send","formation":"f"}"#).is_err());
    assert!(command(r#"{"command":"erase"}"#).is_err());
    let json = |value: serde_json::Value| value.to_string();
    let shown = SlotPairing::Code { code: "1".into(), expires_at: 2 };
    assert_eq!(json(serde_json::to_value(shown).unwrap()), r#"{"code":"1","expiresAt":2,"state":"code"}"#);
    let reply = Reply::Answer { formation: "f".into(), answer: "a".into() };
    assert_eq!(json(serde_json::to_value(reply).unwrap()), r#"{"answer":{"answer":"a","formation":"f"}}"#);
    let empty = r#"{"circles":[],"codeEntry":null,"formations":[],"network":{"failed":false,"nobodyFound":false,"peers":0}}"#;
    assert_eq!(json(serde_json::to_value(State::default()).unwrap()), empty);
}
