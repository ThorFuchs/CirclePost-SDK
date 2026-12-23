//! Runs the built program in several "terminals". The tests without a server
//! end where the Circle would be registered. The ignored ones need a local
//! CirclePost provider; `scripts/circle-s04-interop.sh` with
//! `CIRCLE_INTEROP_CLIENT=cli` runs each against a fresh one.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_circlepost-cli");
const WAIT: Duration = Duration::from_secs(30);

type Shared = Arc<(Mutex<String>, Condvar)>;

fn collect(mut stream: impl Read + Send + 'static) -> (Shared, std::thread::JoinHandle<()>) {
    let shared = Shared::default();
    let target = shared.clone();
    let reader = std::thread::spawn(move || {
        let (mut pending, mut buffer) = (Vec::new(), [0u8; 4096]);
        while let Ok(n @ 1..) = stream.read(&mut buffer) {
            pending.extend_from_slice(&buffer[..n]);
            let valid = std::str::from_utf8(&pending).map_or_else(|e| e.valid_up_to(), str::len);
            let text = String::from_utf8(pending.drain(..valid).collect()).unwrap();
            target.0.lock().unwrap().push_str(&text);
            target.1.notify_all();
        }
    });
    (shared, reader)
}

/// One stream of a terminal and how much of it the test has looked at.
struct Output {
    text: Shared,
    at: usize,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Output {
    /// The rest of the line after `marker`, once it was printed. A question
    /// has no line end; it ends with ':' or '[y/n]'.
    #[track_caller]
    fn after(&mut self, marker: &str) -> String {
        let deadline = Instant::now() + WAIT;
        let mut text = self.text.0.lock().unwrap();
        loop {
            if let Some(found) = text[self.at..].find(marker) {
                let start = self.at + found + marker.len();
                let end = text[start..].find('\n').map(|n| start + n);
                if end.is_some() || text.ends_with(": ") && text[start..].trim().is_empty() || text.ends_with("[y/n] ") {
                    let end = end.unwrap_or(text.len());
                    self.at = end;
                    return text[start..end].trim().to_string();
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "'{marker}' did not appear in:\n{}", *text);
            text = self.text.1.wait_timeout(text, left).unwrap().0;
        }
    }

    fn all(&self) -> String {
        self.text.0.lock().unwrap().clone()
    }
}

struct Terminal {
    child: Child,
    stdin: Option<ChildStdin>,
    out: Output,
    err: Output,
}

impl Terminal {
    fn type_line(&mut self, text: &str) {
        writeln!(self.stdin.as_mut().unwrap(), "{text}").unwrap();
    }

    /// Waits for the end; whether it succeeded, and the two outputs.
    #[track_caller]
    fn end(mut self) -> (bool, String, String) {
        drop(self.stdin.take());
        let deadline = Instant::now() + WAIT;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "still running:\n{}\n{}", self.out.all(), self.err.all());
            std::thread::sleep(Duration::from_millis(20));
        };
        for output in [&mut self.out, &mut self.err] {
            output.reader.take().unwrap().join().unwrap();
        }
        (status.success(), self.out.all(), self.err.all())
    }

    #[track_caller]
    fn succeeds(self) -> String {
        let (ok, out, err) = self.end();
        assert!(ok, "{out}\n{err}");
        out
    }

    #[track_caller]
    fn fails(self) -> String {
        let (ok, out, err) = self.end();
        assert!(!ok, "{out}\n{err}");
        err
    }
}

/// Like closing the window.
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct World {
    dir: tempfile::TempDir,
    server: String,
    port: String,
}

impl World {
    /// A server that nobody runs.
    fn offline() -> Self {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        World { dir: tempfile::tempdir().unwrap(), server: "https://delivery.example:8443".into(), port: free.to_string() }
    }

    fn provider() -> Self {
        let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is missing; run scripts/circle-s04-interop.sh"));
        World { dir: tempfile::tempdir().unwrap(), server: env("CIRCLEPOST_S04_ORIGIN"), port: env("CIRCLEPOST_S04_PORT") }
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn via(&self) -> String {
        self.dir.path().join("shared").to_str().unwrap().into()
    }

    fn run(&self, profile: &str, arguments: &[&str]) -> Terminal {
        let mut child = Command::new(PROGRAM)
            .args(["--home", self.home().to_str().unwrap(), "--profile", profile])
            .args(arguments)
            .env_remove("CIRCLEPOST_HOME")
            .env_remove("CIRCLEPOST_PROFILE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let output = |(text, reader)| Output { text, at: 0, reader: Some(reader) };
        let (out, err) = (output(collect(child.stdout.take().unwrap())), output(collect(child.stderr.take().unwrap())));
        Terminal { stdin: child.stdin.take(), child, out, err }
    }

    fn create(&self, profile: &str, label: &str, more: &[&str]) -> Terminal {
        let base = ["profile", "create", "--label", label, "--server", &self.server, "--loopback-port", &self.port, "--keys", "plain-file"];
        self.run(profile, &[&base, more].concat())
    }

    fn profiles(&self, labels: &[(&str, &str)]) {
        for (profile, label) in labels {
            self.create(profile, label, &[]).succeeds();
        }
    }

    fn circle(&self, profile: &str, command: &str, more: &[&str]) -> Terminal {
        self.run(profile, &[&["circle", command, "--via", &self.via()], more].concat())
    }

    /// Over the real network of this computer.
    fn lan(&self, profile: &str, command: &str, more: &[&str]) -> Terminal {
        self.run(profile, &[&["circle", command, "--lan"], more].concat())
    }
}

/// Whom the creator's terminal shows a code or an invitation, and that text.
/// The order of the people is random.
#[track_caller]
fn offer(creator: &mut Terminal, what: &str) -> (String, String) {
    let line = creator.out.after(&format!("{what} for "));
    let (name, text) = line.split_once(": ").unwrap();
    (name.into(), text.into())
}

#[track_caller]
fn compare_digits(creator: &mut Terminal, invitee: &mut Terminal) {
    let question = creator.err.after("Does the other terminal show the digits ");
    let shown = question.split('?').next().unwrap().to_string();
    assert_eq!((shown.len(), shown.bytes().all(|b| b.is_ascii_digit())), (4, true), "{question}");
    creator.type_line("y");
    assert_eq!(invitee.out.after("Digits to compare with the other terminal: "), shown);
    invitee.err.after("[y/n]");
    invitee.type_line("y");
}

fn wrong(code: &str) -> String {
    let last = if code.ends_with('0') { "1" } else { "0" };
    format!("{}{last}", &code[..code.len() - 1])
}

// MARK: Without a server

#[test]
fn profiles_are_checked_and_private() {
    let w = World::offline();
    assert!(w.run("anna", &["circle", "list"]).fails().contains("there is no profile 'anna'"));
    assert!(w.create("../anna", "Anna", &[]).fails().contains("a profile name has"));
    let plain = w.run("anna", &["profile", "create", "--label", "Anna", "--server", "http://a.example", "--keys", "plain-file"]);
    plain.fails();
    w.create("anna", "Anna", &["--enrollment-token-file", "/nonexistent"]).fails();
    assert_eq!(w.run("anna", &["profile", "list"]).succeeds(), "");
    w.profiles(&[("eva", "Eva"), ("anna", "Anna")]);
    assert!(w.create("anna", "Anna", &[]).fails().contains("exists already"));
    let server = &w.server;
    assert_eq!(w.run("x", &["profile", "list"]).succeeds(), format!("anna\tAnna\t{server}\neva\tEva\t{server}\n"));
    assert!(w.run("anna", &["send", "hello"]).fails().contains("there is no Circle to talk in"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(w.home().join("anna")).unwrap().permissions().mode() & 0o777, 0o700);
    }
}

#[test]
fn a_formation_survives_wrong_codes_and_closed_terminals() {
    let w = World::offline();
    w.profiles(&[("anna", "Anna"), ("eva", "Eva"), ("eva2", "Eva")]);
    let mut anna = w.circle("anna", "new", &["Eva"]);
    let mut eva = w.circle("eva", "join", &[]);

    let first = anna.out.after("Code for Eva: ");
    eva.type_line("no code");
    eva.err.after("That is neither a code");
    eva.type_line(&wrong(&first));
    eva.err.after("The code was wrong");
    // The creator learns of a wrong code only from an answer, and a wrong
    // code gives none. Its terminal is closed and opened again.
    drop(anna);
    let mut anna = w.circle("anna", "resume", &[]);
    anna.err.after("[y/n]");
    anna.type_line("y");

    // Different digits: somebody else may have answered.
    let second = anna.out.after("Code for Eva: ");
    assert_ne!(first, second);
    eva.type_line(&second);
    anna.err.after("Does the other terminal show the digits ");
    anna.type_line("n");
    let third = anna.out.after("Code for Eva: ");
    drop(eva);
    // A device answers in a formation once, so its profile is used up.
    let mut again = w.circle("eva", "join", &[]);
    again.type_line(&third);
    assert!(again.fails().contains("already holds an attempt for this formation"));
    drop(anna);

    let mut anna = w.circle("anna", "resume", &[]);
    anna.type_line("y");
    let fourth = anna.out.after("Code for Eva: ");
    let mut eva = w.circle("eva2", "join", &[]);
    eva.type_line(&fourth.to_lowercase().replace('-', " "));
    compare_digits(&mut anna, &mut eva);
    for terminal in [&mut anna, &mut eva] {
        terminal.err.after("Registering the Circle with the server");
    }
    drop((anna, eva));

    // Both go on where they were.
    assert!(w.run("anna", &["circle", "list"]).succeeds().contains("\tforming\tEva\n"));
    for profile in ["anna", "eva2"] {
        let mut resumed = w.circle(profile, "resume", &[]);
        resumed.err.after("Registering the Circle with the server");
    }
    assert!(w.run("anna", &["send", "too early"]).fails().contains("there is no Circle to talk in"));
}

/// The ID of the newest formation.
fn last_id(w: &World, profile: &str) -> String {
    let list = w.run(profile, &["circle", "list"]).succeeds();
    list.lines().last().unwrap().split('\t').next().unwrap().to_string()
}

#[test]
fn three_people_pair_by_text() {
    let w = World::offline();
    w.profiles(&[("anna", "Anna"), ("eva", "Eva"), ("tom", "Tom")]);
    let mut anna = w.circle("anna", "new", &["--text", "Eva", "Tom"]);
    let mut others = Vec::new();
    for _ in 0..2 {
        let (name, invitation) = offer(&mut anna, "Invitation");
        let mut other = w.circle(&name.to_lowercase(), "join", &[]);
        other.type_line(&invitation);
        let answer = other.out.after("Answer for the other terminal: ");
        anna.type_line(&invitation);
        anna.err.after("That is not the answer to this invitation");
        anna.type_line(&answer);
        other.err.after("[y/n]");
        other.type_line("y");
        others.push(other);
    }
    for terminal in others.iter_mut().chain([&mut anna]) {
        terminal.err.after("Registering the Circle with the server");
    }
}

#[test]
fn who_declines_keeps_no_key() {
    let w = World::offline();
    w.profiles(&[("anna", "Anna"), ("eva", "Eva")]);
    let mut anna = w.circle("anna", "new", &["Eva"]);
    let mut eva = w.circle("eva", "join", &[]);
    eva.type_line(&anna.out.after("Code for Eva: "));
    anna.err.after("Does the other terminal show the digits ");
    anna.type_line("y");
    let question = eva.err.after("Do both terminals show the same digits");
    assert!(question.contains("Anna on https://delivery.example:8443"), "{question}");
    let keys = |profile: &str| std::fs::read_dir(w.home().join(profile).join("keys")).unwrap().count();
    assert_eq!(keys("eva"), 1);
    eva.type_line("n");
    assert!(eva.fails().contains("you did not join"));
    assert_eq!(keys("eva"), 0);

    drop(anna);
    assert_eq!(keys("anna"), 1);
    w.circle("anna", "stop", &[]).succeeds();
    assert_eq!(keys("anna"), 0);
    assert!(w.run("anna", &["circle", "list"]).succeeds().contains("\tstopped\tEva\n"));
    assert!(w.circle("anna", "resume", &[]).fails().contains("there is no interrupted formation"));
}

#[test]
fn a_circle_for_another_server_is_refused() {
    let w = World::offline();
    w.profiles(&[("anna", "Anna")]);
    let other = ["profile", "create", "--label", "Eva", "--server", "https://other.example", "--keys", "plain-file"];
    w.run("eva", &other).succeeds();
    let mut anna = w.circle("anna", "new", &["Eva"]);
    let mut eva = w.circle("eva", "join", &[]);
    eva.type_line(&anna.out.after("Code for Eva: "));
    anna.err.after("Does the other terminal show the digits ");
    anna.type_line("y");
    assert!(eva.fails().contains("this Circle is for the server https://delivery.example:8443"));
}

// MARK: In the local network

#[test]
fn a_formation_over_the_network_survives_closed_terminals() {
    let w = World::offline();
    w.profiles(&[("anna", "Anna"), ("eva", "Eva")]);
    let mut anna = w.lan("anna", "new", &["Eva"]);
    let first = anna.out.after("Code for Eva: ");
    anna.err.after("types it after 'circle join --lan'");
    let mut eva = w.lan("eva", "join", &[]);
    eva.type_line(&wrong(&first));
    eva.err.after("The code was wrong");
    drop(anna);

    // A code typed before anybody offers it: the terminals find each other later.
    let mut anna = w.lan("anna", "resume", &[]);
    anna.err.after("[y/n]");
    anna.type_line("y");
    eva.type_line(&anna.out.after("Code for Eva: "));
    compare_digits(&mut anna, &mut eva);
    for terminal in [&mut anna, &mut eva] {
        terminal.err.after("Registering the Circle with the server");
    }
    drop((anna, eva));
    for profile in ["anna", "eva"] {
        w.lan(profile, "resume", &[]).err.after("Registering the Circle with the server");
    }
}

/// Eva joins while Anna's terminal is closed, so her consent reaches Anna
/// only after both have found each other again.
#[test]
fn what_was_missed_is_sent_again() {
    let w = World::offline();
    w.profiles(&[("anna", "Anna"), ("eva", "Eva")]);
    let mut anna = w.lan("anna", "new", &["Eva"]);
    let mut eva = w.lan("eva", "join", &[]);
    eva.type_line(&anna.out.after("Code for Eva: "));
    anna.err.after("Does the other terminal show the digits ");
    anna.type_line("y");
    eva.err.after("Do both terminals show the same digits");
    drop(anna);
    eva.type_line("y");
    // No new code: the resumed terminal waits for Eva's answer first.
    let mut anna = w.lan("anna", "resume", &[]);
    for terminal in [&mut anna, &mut eva] {
        terminal.err.after("Registering the Circle with the server");
    }
    assert!(!anna.err.all().contains("Start it again"), "{}", anna.err.all());
}

#[test]
fn three_people_pair_over_the_network() {
    let w = World::offline();
    w.profiles(&[("anna", "Anna"), ("eva", "Eva"), ("tom", "Tom")]);
    let mut anna = w.lan("anna", "new", &["Eva", "Tom"]);
    let mut others = Vec::new();
    for _ in 0..2 {
        let (name, code) = offer(&mut anna, "Code");
        let mut other = w.lan(&name.to_lowercase(), "join", &[]);
        other.type_line(&code);
        compare_digits(&mut anna, &mut other);
        others.push(other);
    }
    for terminal in others.iter_mut().chain([&mut anna]) {
        terminal.err.after("Registering the Circle with the server");
    }
}

#[test]
fn a_stop_reaches_the_others_over_the_network() {
    let w = World::offline();
    w.profiles(&[("anna", "Anna"), ("eva", "Eva"), ("tom", "Tom")]);
    let mut anna = w.lan("anna", "new", &["Eva", "Tom"]);
    let (name, code) = offer(&mut anna, "Code");
    let mut other = w.lan(&name.to_lowercase(), "join", &[]);
    other.type_line(&code);
    compare_digits(&mut anna, &mut other);
    // The next code: the first person is bound.
    offer(&mut anna, "Code");
    drop(anna);
    let stopped = w.lan("anna", "stop", &[]);
    assert!(other.fails().contains("the formation has ended"));
    let (ok, _, err) = stopped.end();
    assert!(ok && !err.contains("Not everybody was found"), "{err}");
}

#[test]
fn one_way_to_the_others_is_needed() {
    let w = World::offline();
    w.profiles(&[("anna", "Anna")]);
    w.run("anna", &["circle", "join"]).fails();
    w.circle("anna", "join", &["--lan"]).fails();
}

// MARK: Against a provider

fn form(w: &World, creator: &str, names: &[&str]) {
    form_over(World::circle, w, creator, names);
}

/// Forms a Circle by code. A profile is named like its person, in small
/// letters.
fn form_over(way: impl Fn(&World, &str, &str, &[&str]) -> Terminal, w: &World, creator: &str, names: &[&str]) {
    let mut creator = way(w, creator, "new", names);
    let mut others = Vec::new();
    for _ in names {
        let (name, code) = offer(&mut creator, "Code");
        let mut other = way(w, &name.to_lowercase(), "join", &[]);
        other.type_line(&code);
        compare_digits(&mut creator, &mut other);
        others.push(other);
    }
    for terminal in others.into_iter().chain([creator]) {
        assert!(terminal.succeeds().contains("is active: "));
    }
}

fn pull(w: &World, profile: &str) -> String {
    w.run(profile, &["pull"]).succeeds()
}

#[test]
#[ignore = "needs a provider"]
fn two_profiles_chat() {
    let w = World::provider();
    w.profiles(&[("anna", "Anna"), ("eva", "Eva")]);
    form(&w, "anna", &["Eva"]);
    assert!(w.run("eva", &["circle", "list"]).succeeds().contains("\tactive\tAnna\n"));

    w.run("anna", &["send", "Grüße 👋"]).succeeds();
    let mut typed = w.run("anna", &["send"]);
    typed.type_line("two\nlines \u{1b}[31mred");
    let (ok, out, err) = typed.end();
    assert!(ok && out.is_empty(), "{err}");
    assert!(!err.contains("lines"), "a message text went to standard error: {err}");
    assert_eq!(pull(&w, "eva"), "Anna: Grüße 👋\nAnna: two\n    lines \u{fffd}[31mred\n");
    assert_eq!(pull(&w, "eva"), "", "every message is shown once");

    // A terminal that watches and one that sends share a profile.
    let mut watching = w.run("eva", &["watch", "--longest-wait", "1"]);
    watching.err.after("Watching.");
    for i in 0..5 {
        let (a, b) = (w.run("anna", &["send", &format!("a{i}")]), w.run("eva", &["send", &format!("b{i}")]));
        a.succeeds();
        b.succeeds();
        assert_eq!(watching.out.after("Anna: "), format!("a{i}"));
    }
    assert_eq!(pull(&w, "anna"), (0..5).map(|i| format!("Eva: b{i}\n")).collect::<String>());

    let mut asked = w.run("anna", &["leave"]);
    asked.type_line("n");
    asked.fails();
    w.run("anna", &["leave", "--yes"]).succeeds();
    watching.err.after("The Circle is closed.");
    watching.succeeds();
    assert!(w.run("anna", &["send", "too late"]).fails().contains("you are leaving or have left"));
    // Leaving again returns the same receipt.
    w.run("anna", &["leave", "--yes"]).succeeds();
    assert!(w.run("eva", &["send", "too late"]).fails().contains("closed"));
    assert!(w.run("anna", &["circle", "list"]).succeeds().contains("\tclosed\tEva\n"));
}

#[test]
#[ignore = "needs a provider"]
fn three_profiles_and_two_circles() {
    let w = World::provider();
    w.profiles(&[("anna", "Anna"), ("eva", "Eva"), ("tom", "Tom")]);
    form(&w, "anna", &["Eva", "Tom"]);
    let first = last_id(&w, "anna");
    form(&w, "eva", &["Anna"]);
    let second = last_id(&w, "anna");
    assert!(w.run("anna", &["send", "where?"]).fails().contains("choose one with --circle"));
    w.run("anna", &["send", "--circle", &first, "to all"]).succeeds();
    w.run("anna", &["send", "--circle", &second, "to Eva"]).succeeds();
    assert_eq!(pull(&w, "tom"), "Anna: to all\n");
    assert_eq!(w.run("eva", &["pull", "--circle", &first]).succeeds(), "Anna: to all\n");
    assert_eq!(w.run("eva", &["pull", "--circle", &second]).succeeds(), "Anna: to Eva\n");
}

#[test]
#[ignore = "needs a provider"]
fn a_circle_formed_over_the_network() {
    let w = World::provider();
    w.profiles(&[("anna", "Anna"), ("eva", "Eva"), ("tom", "Tom")]);
    form_over(World::lan, &w, "anna", &["Eva", "Tom"]);
    w.run("tom", &["send", "hello"]).succeeds();
    assert_eq!(pull(&w, "anna"), "Tom: hello\n");
    assert_eq!(pull(&w, "eva"), "Tom: hello\n");
}

#[test]
#[ignore = "needs a provider"]
fn admission_by_enrollment_token() {
    let w = World::provider();
    let file = w.dir.path().join("enrollment");
    std::fs::write(&file, std::env::var("CIRCLEPOST_S04_ENROLLMENT").expect("run with CIRCLE_INTEROP_ADMISSION")).unwrap();
    let token = ["--enrollment-token-file", Path::to_str(&file).unwrap()];
    w.create("anna", "Anna", &token).succeeds();
    w.create("eva", "Eva", &token).succeeds();
    form(&w, "anna", &["Eva"]);
    w.run("anna", &["send", "admitted"]).succeeds();
    assert_eq!(pull(&w, "eva"), "Anna: admitted\n");
}
