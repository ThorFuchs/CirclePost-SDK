use std::collections::BTreeSet;
use std::time::{Duration, Instant};
use circlepost_lan::{LanCarrier, LanEvent};
use tokio::time::timeout;

struct Log(std::sync::Mutex<Vec<String>>, std::sync::OnceLock<Instant>);
static LOG: Log = Log(std::sync::Mutex::new(Vec::new()), std::sync::OnceLock::new());
impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata) -> bool { true }
    fn log(&self, r: &log::Record) {
        let t = LOG.1.get_or_init(Instant::now).elapsed().as_millis();
        self.0.lock().unwrap().push(format!("{t} {:?} {}: {}", std::thread::current().id(), r.target(), r.args()));
    }
    fn flush(&self) {}
}
fn dump(ok: bool, what: &str) {
    let lines = std::mem::take(&mut *LOG.0.lock().unwrap());
    if !ok { println!("===== {what}"); lines.iter().for_each(|l| println!("{l}")); println!("====="); }
}

async fn round(pair: usize, i: usize) {
    let tag: BTreeSet<String> = [format!("t{}-{pair}-{i}", std::process::id())].into();
    let (a, mut ae) = LanCarrier::new().unwrap();
    let (b, mut be) = LanCarrier::new().unwrap();
    a.set_tags(tag.clone()).unwrap();
    b.set_tags(tag.clone()).unwrap();
    let t = Instant::now();
    let first = timeout(Duration::from_secs(60), be.recv()).await;
    let first_time = t.elapsed();
    if first.is_err() { dump(false, "first"); println!("FAIL first {pair}/{i} a={} b={}", a.name(), b.name()); return }
    let old = b.name().to_string();
    log::debug!("CLOSE b");
    b.close().await;
    log::debug!("CLOSED b");
    let (c, mut ce) = LanCarrier::new().unwrap();
    c.set_tags(tag).unwrap();
    let t = Instant::now();
    let r = timeout(Duration::from_secs(30), ce.recv()).await;
    let ok = matches!(r, Ok(Some(LanEvent::Connected { .. })));
    dump(ok, &format!("stayed={} restarted={} before={}", a.name(), c.name(), old));
    println!("{} {pair}/{i} first {first_time:?} again {:?} dialer={}", if ok {"ok"} else {"FAIL"}, t.elapsed(), if a.name() < c.name() {"stayed"} else {"restarted"});
    while let Ok(e) = ae.try_recv() { if !ok { println!("   a: {e:?}") } }
    c.close().await; a.close().await;
}

#[tokio::main]
async fn main() {
    log::set_logger(&LOG).unwrap();
    log::set_max_level(log::LevelFilter::Debug);
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let p: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let tasks: Vec<_> = (0..p).map(|k| tokio::spawn(async move { for i in 0..n { round(k, i).await } })).collect();
    for t in tasks { t.await.unwrap() }
}
