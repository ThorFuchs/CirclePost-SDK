//! TEMPORARY: what mdns-sd does on Windows when a TXT entry changes.
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use circlepost_lan::LanCarrier;

struct Trace;
static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static BEGIN: OnceLock<Instant> = OnceLock::new();
impl log::Log for Trace {
    fn enabled(&self, m: &log::Metadata) -> bool { m.target().starts_with("mdns_sd") }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            let mut line = format!("{:?} {:?} {}", BEGIN.get().unwrap().elapsed(), std::thread::current().id(), r.args());
            line = line.chars().take(400).collect();
            LINES.lock().unwrap().push(line);
        }
    }
    fn flush(&self) {}
}

#[tokio::test(flavor = "multi_thread")]
async fn trace() {
    BEGIN.set(Instant::now()).unwrap();
    log::set_logger(&Trace).unwrap();
    log::set_max_level(log::LevelFilter::Debug);
    let mut x = LanCarrier::new().unwrap();
    let mut y = LanCarrier::new().unwrap();
    if x.0.name() > y.0.name() { std::mem::swap(&mut x, &mut y); }
    let (a, mut events) = x;
    let (b, _b_events) = y;
    let id = std::process::id();
    println!("a {} b {}", a.name(), b.name());
    a.set_tags([format!("one-{id}")].into()).unwrap();
    b.set_tags([format!("two-{id}")].into()).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    let changed = BEGIN.get().unwrap().elapsed();
    b.set_tags([format!("two-{id}"), format!("one-{id}")].into()).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(12), events.recv()).await;
    let mut out = std::io::stdout();
    for line in LINES.lock().unwrap().iter() { let _ = writeln!(out, "T {line}"); }
    panic!("changed at {changed:?}, result {result:?}");
}
