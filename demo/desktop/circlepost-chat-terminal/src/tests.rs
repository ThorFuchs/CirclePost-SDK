//! Screens and keys, with states made by hand.

use circlepost_chat::{Circle, CodeEntry, Command, Delivery, Failure, Formation, Member, Message, Person, Reply, SlotPairing, Stage, State};
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;

use crate::app::{App, Task};
use crate::view;

struct Screen {
    app: App,
    terminal: Terminal<TestBackend>,
}

impl Screen {
    fn new(width: u16, height: u16, state: State) -> Self {
        let mut app = App::new();
        app.changed(state);
        let mut screen = Screen { app, terminal: Terminal::new(TestBackend::new(width, height)).unwrap() };
        screen.text();
        screen
    }

    fn text(&mut self) -> String {
        self.terminal.draw(|frame| view::draw(frame, &mut self.app)).unwrap();
        self.terminal.backend().to_string()
    }

    fn sees(&mut self, text: &str) {
        let screen = self.text();
        assert!(screen.contains(text), "{text:?} is not on\n{screen}");
    }

    fn misses(&mut self, text: &str) {
        let screen = self.text();
        assert!(!screen.contains(text), "{text:?} is on\n{screen}");
    }

    fn press(&mut self, codes: &[KeyCode]) {
        for code in codes {
            self.app.key(KeyEvent::new(*code, KeyModifiers::NONE));
            self.text();
        }
    }

    fn types(&mut self, text: &str) {
        text.chars().for_each(|c| self.press(&[KeyCode::Char(c)]));
    }

    fn commands(&mut self) -> Vec<Command> {
        self.tasks().into_iter().map(|t| t.command).collect()
    }

    fn tasks(&mut self) -> Vec<Task> {
        self.app.tasks()
    }

    fn change(&mut self, change: impl FnOnce(&mut State)) {
        let mut state = self.app.state.clone();
        change(&mut state);
        self.app.changed(state);
        self.text();
    }
}

fn person(slot: &str, name: &str, own: bool) -> Person {
    Person { slot: slot.into(), name: name.into(), own, joined: own, pairing: None }
}

fn formation(creator: bool, stage: Stage) -> Formation {
    Formation {
        id: "F".into(),
        creator,
        stage,
        server: Some("https://delivery.example".into()),
        people: vec![person("a", "Anna", creator), person("e", "Eva", !creator)],
        digits: None,
        by_text: false,
        stopped: None,
        problem: None,
    }
}

fn circle(id: &str, name: &str) -> Circle {
    Circle {
        id: id.into(),
        server: Some("https://delivery.example".into()),
        members: vec![Member { id: "me".into(), name: "Anna".into(), own: true }, Member { id: "you".into(), name: name.into(), own: false }],
        closed: false,
        leaving: false,
        blocked: None,
        history_incomplete: false,
        offline: false,
        problem: None,
        revision: 1,
    }
}

fn message(id: &str, own: bool, text: &str, delivery: Delivery) -> Message {
    let sender = if own { "me" } else { "you" };
    Message { id: id.into(), sequence: None, sender: Some(sender.into()), own, text: Some(text.into()), delivery }
}

fn state(formations: Vec<Formation>, circles: Vec<Circle>) -> State {
    State { formations, circles, ..State::default() }
}

/// Opens the first formation or Circle.
const OPEN: &[KeyCode] = &[KeyCode::Home, KeyCode::Down, KeyCode::Down, KeyCode::Enter];

fn chat(width: u16, height: u16, name: &str, messages: Vec<Message>) -> Screen {
    let mut s = Screen::new(width, height, state(vec![], vec![circle("C", name)]));
    s.press(OPEN);
    let task = s.tasks().pop().unwrap();
    assert_eq!(task.command, Command::Messages { formation: "C".into() });
    s.app.replied(task, Ok(Reply::Messages(messages)));
    assert_eq!(s.commands(), []);
    s
}

#[test]
fn founding_a_circle() {
    let mut s = Screen::new(80, 24, State::default());
    s.sees("Neuer Circle");
    s.press(&[KeyCode::Enter]);
    s.types("Anna");
    s.press(&[KeyCode::Tab]);
    s.types("Eva");
    s.press(&[KeyCode::Enter]);
    s.types("Ömer");
    s.press(&[KeyCode::Tab, KeyCode::Tab, KeyCode::Enter]);
    // The server is missing: the field for it has the keyboard now.
    s.sees("Trag einen Server ein.");
    assert_eq!(s.commands(), []);
    s.types("https://delivery.example");
    s.press(&[KeyCode::Enter, KeyCode::Enter]);
    let task = s.tasks().pop().unwrap();
    let others = vec!["Eva".into(), "Ömer".into()];
    assert_eq!(task.command, Command::Create { name: "Anna".into(), others, server: "https://delivery.example".into() });
    // While it runs, the button does nothing.
    s.press(&[KeyCode::Enter]);
    assert_eq!(s.commands(), []);
    s.change(|state| state.formations.push(formation(true, Stage::Pairing)));
    s.app.replied(task, Ok(Reply::Formation("F".into())));
    s.sees("Lade eine Person nach der anderen ein.");
    s.sees("Personen treten bei");
}

#[test]
fn a_new_state_never_puts_another_button_under_the_key() {
    let mut s = Screen::new(80, 30, state(vec![formation(true, Stage::Pairing)], vec![]));
    s.press(OPEN);
    s.press(&[KeyCode::Enter]);
    let task = s.tasks().pop().unwrap();
    assert_eq!(task.command, Command::OfferCode { formation: "F".into(), slot: "e".into() });
    s.app.now = 1_000;
    s.change(|state| state.formations[0].people[1].pairing = Some(SlotPairing::Code { code: "123-ABCD-EFGH".into(), expires_at: 1_000 + 540 }));
    s.app.replied(task, Ok(Reply::Done));
    s.sees("    123-ABCD-EFGH");
    s.sees("Noch 9 Minuten gültig");
    s.press(&[KeyCode::Enter]);
    assert_eq!(s.commands(), []);
    s.change(|state| state.formations[0].people[1].pairing = Some(SlotPairing::Compare { digits: "0421".into() }));
    s.sees("Zeigt das andere Gerät dieselben vier Ziffern?");
    // Whoever still presses Enter has not said that they are the same.
    s.press(&[KeyCode::Enter, KeyCode::Enter]);
    assert_eq!(s.commands(), []);
    s.press(&[KeyCode::Tab, KeyCode::Enter]);
    assert_eq!(s.commands(), [Command::ConfirmCode { slot: "e".into() }]);
}

#[test]
fn joining_with_a_code() {
    let mut s = Screen::new(80, 24, State::default());
    s.press(&[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
    s.types("123");
    s.press(&[KeyCode::Enter]);
    let task = s.tasks().pop().unwrap();
    assert_eq!(task.command, Command::EnterCode { code: "123".into() });
    s.app.replied(task, Err(Failure { code: "notACode", message: "x".into() }));
    s.sees("Das ist kein gültiger Code.");
    s.sees("> 123");
    s.change(|state| state.code_entry = Some(CodeEntry::Wrong));
    s.sees("Der Code war falsch und ist verbraucht.");
    // The code leads somewhere, and the screen goes there.
    s.change(|state| state.formations.push(Formation { digits: Some("0421".into()), ..formation(false, Stage::Consent) }));
    s.sees("    0421");
    s.sees("Über den Server https://delivery.example");
    s.press(&[KeyCode::Tab, KeyCode::Enter]);
    assert_eq!(s.commands(), [Command::Consent { formation: "F".into() }]);
    // Without digits nobody can have compared them.
    s.change(|state| state.formations[0].digits = None);
    s.sees("Nach dem Neustart steht nicht mehr fest");
    s.misses("[ Beitreten ]");
}

#[test]
fn texts_for_others_stand_alone() {
    let mut s = Screen::new(80, 30, state(vec![formation(true, Stage::Pairing)], vec![]));
    s.press(OPEN);
    s.press(&[KeyCode::Tab, KeyCode::Enter]);
    let task = s.tasks().pop().unwrap();
    s.app.replied(task, Ok(Reply::Text("INVITATION".into())));
    assert_eq!(s.app.alone.as_ref().unwrap().text, "INVITATION");
    s.press(&[KeyCode::Char('x'), KeyCode::Enter]);
    assert_eq!(s.app.alone, None);
    s.press(&[KeyCode::Tab, KeyCode::Tab, KeyCode::Tab]);
    // Broken up on its way.
    s.app.paste("ANS\n  WER\r\n");
    s.press(&[KeyCode::Tab, KeyCode::Enter]);
    assert_eq!(s.commands(), [Command::AcceptAnswer { formation: "F".into(), answer: "ANSWER".into() }]);
}

#[test]
fn chatting() {
    let mut s = chat(80, 24, "Eva", vec![message("1", true, "Hallo", Delivery::Stored), message("2", false, "Selber\nhallo", Delivery::Stored)]);
    for text in ["Du · gespeichert", "Eva", "Selber", "hallo"] {
        s.sees(text);
    }
    // The field of a chat has the keyboard. A pasted line break sends nothing.
    s.app.paste("eins\r\nzwei");
    s.app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    s.types("drei");
    s.sees("> eins");
    s.sees("  drei");
    assert_eq!(s.commands(), []);
    s.press(&[KeyCode::Enter]);
    assert_eq!(s.commands(), [Command::Send { formation: "C".into(), text: "eins\nzwei\ndrei".into() }]);
    // Nothing, and too much, are not sent.
    s.press(&[KeyCode::Char(' '), KeyCode::Enter]);
    s.app.paste(&"ä".repeat(2048));
    s.press(&[KeyCode::Enter]);
    assert_eq!(s.commands(), []);
    s.sees("höchstens 4096 Byte");
    // What has changed is read again, once at a time.
    s.change(|state| state.circles[0].revision = 2);
    let task = s.tasks().pop().unwrap();
    s.change(|state| state.circles[0].revision = 3);
    assert_eq!(s.commands(), []);
    s.app.replied(task, Ok(Reply::Messages(vec![message("3", true, "Weg damit", Delivery::NotSent)])));
    assert_eq!(s.commands(), [Command::Messages { formation: "C".into() }]);
    s.press(&[KeyCode::Tab]);
    s.sees("[ Noch einmal senden: Weg damit … ]");
    s.press(&[KeyCode::Enter]);
    assert_eq!(s.commands(), [Command::SendAgain { formation: "C".into(), message: "3".into() }]);
}

#[test]
fn leaving_asks_once_more() {
    let mut s = chat(80, 24, "Eva", vec![]);
    s.press(&[KeyCode::Tab, KeyCode::Enter]);
    s.sees("schließt ihn für alle");
    // The second Enter goes back.
    s.press(&[KeyCode::Enter]);
    s.misses("schließt ihn für alle");
    assert_eq!(s.commands(), []);
    s.press(&[KeyCode::Enter, KeyCode::Tab, KeyCode::Enter]);
    assert_eq!(s.commands(), [Command::Leave { formation: "C".into() }]);
    s.change(|state| state.circles[0].closed = true);
    s.sees("Dieser Circle ist geschlossen.");
    s.misses("> Nachricht");
}

#[test]
fn others_cannot_steer_the_terminal() {
    let evil = "\u{1b}]0;x\u{7}Eva\u{202e}";
    let mut s = chat(80, 24, evil, vec![message("1", false, "a\u{1b}[2J\tb\nc", Delivery::Stored)]);
    let screen = s.text();
    assert!(!screen.contains(|c: char| c != '\n' && c.is_control() || c == '\u{202e}'), "{screen:?}");
    s.sees("a\u{fffd}[2J b");
}

#[test]
fn new_messages_are_marked_until_they_are_on_the_screen() {
    let mut s = Screen::new(80, 24, state(vec![], vec![circle("C", "Eva"), circle("D", "Ömer")]));
    s.misses("Neue Nachrichten");
    s.press(OPEN);
    s.change(|state| state.circles.iter_mut().for_each(|c| c.revision = 2));
    assert_eq!(s.commands().len(), 1);
    s.sees("  Ömer");
    assert_eq!(s.text().matches("* Neue Nachrichten").count(), 1);
    s.press(&[KeyCode::Esc, KeyCode::Down]);
    s.commands();
    s.misses("Neue Nachrichten");
}

#[test]
fn a_narrow_terminal_shows_one_side() {
    let mut s = chat(40, 12, "Eva", (0..30).map(|i| message(&i.to_string(), false, &format!("Nachricht Nummer {i}, die umbrochen wird"), Delivery::Stored)).collect());
    s.sees("Nummer 29");
    s.misses("Neuer Circle");
    s.press(&[KeyCode::PageUp]);
    s.misses("Nummer 29");
    (0..50).for_each(|_| s.press(&[KeyCode::PageUp]));
    s.sees("Nummer 0,");
    s.press(&[KeyCode::PageDown]);
    s.misses("Nummer 0,");
    s.press(&[KeyCode::Esc]);
    s.sees("Neuer Circle");
    s.misses("Nummer");
    // Not on the screen, so not seen.
    s.change(|state| state.circles[0].revision = 2);
    s.sees("Neue Nachrichten");
}

#[test]
fn any_size_can_be_drawn() {
    let mut open = formation(true, Stage::Pairing);
    open.people[1].pairing = Some(SlotPairing::Compare { digits: "0421".into() });
    let mut join = Screen::new(80, 24, State::default());
    join.press(&[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
    let mut form = Screen::new(80, 24, state(vec![open], vec![]));
    form.press(OPEN);
    for s in [&mut join, &mut form, &mut chat(80, 24, "Eva", vec![message("1", true, "Grüße 👋", Delivery::Stored)])] {
        for (width, height) in [(1, 1), (2, 3), (10, 4), (29, 40), (69, 1), (70, 2), (71, 5), (300, 90)] {
            s.terminal.backend_mut().resize(width, height);
            s.text();
            s.press(&[KeyCode::Tab, KeyCode::Char('x'), KeyCode::Up, KeyCode::PageUp, KeyCode::PageDown]);
        }
    }
}
