//! `CircleWatch` with tokio's paused clock: waits take no real time, and the
//! provider notes when each request came.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use circlepost::{
    BoxFuture, CirclePostClient, CirclePostError, CircleSession, CircleWatch, Error, EventKind, HttpRequest, HttpResponse, Transport,
    TransportFailure, WatchUpdate,
};
use common::*;
use serde_json::json;
use tokio::time::{timeout, Instant};

type Answers = Arc<Mutex<Vec<Result<HttpResponse, TransportFailure>>>>;

/// Notes the time of every request and answers it after `delay`, first from
/// `script`, then from the provider.
#[derive(Clone)]
struct Timed {
    provider: FakeProvider,
    start: Instant,
    times: Arc<Mutex<Vec<f64>>>,
    script: Answers,
    delay: Duration,
}

impl Transport for Timed {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<HttpResponse, TransportFailure>> {
        Box::pin(async {
            self.times.lock().unwrap().push(self.start.elapsed().as_secs_f64());
            tokio::time::sleep(self.delay).await;
            let scripted = self.script.lock().unwrap().pop();
            match scripted {
                Some(answer) => answer,
                None => self.provider.send(request).await,
            }
        })
    }
}

impl Timed {
    fn new(pair: &ActivatedPair) -> Self {
        Timed { provider: pair.provider.clone(), start: Instant::now(), times: Arc::default(), script: Arc::default(), delay: Duration::ZERO }
    }

    fn session(&self, s: &CircleSession) -> CircleSession {
        CircleSession::new(s.engine().clone(), CirclePostClient::new(origin(), self.clone()), s.credential().clone(), s.circle_id())
    }

    /// The next answers, in this order.
    fn script(&self, answers: Vec<Result<HttpResponse, TransportFailure>>) {
        *self.script.lock().unwrap() = answers.into_iter().rev().collect();
    }

    fn times(&self) -> Vec<f64> {
        self.times.lock().unwrap().clone()
    }

    /// The times between the requests.
    fn gaps(&self) -> Vec<f64> {
        self.times().windows(2).map(|w| w[1] - w[0]).collect()
    }
}

/// Lets the watch run for this long and expects no update.
async fn quiet(watch: &mut CircleWatch, seconds: u64) {
    let update = timeout(Duration::from_secs(seconds), watch.next()).await;
    assert!(update.is_err(), "{update:?}");
}

async fn text(watch: &mut CircleWatch) -> (u64, String) {
    match watch.next().await.unwrap() {
        WatchUpdate::Event(e) if e.kind == EventKind::Application => (e.sequence, String::from_utf8(e.plaintext.unwrap()).unwrap()),
        other => panic!("{other:?}"),
    }
}

/// `gaps` are `expected`, each up to a quarter longer. The timer counts whole
/// milliseconds.
#[track_caller]
fn assert_gaps(gaps: &[f64], expected: &[f64]) {
    assert_eq!(gaps.len(), expected.len(), "{gaps:?}");
    for (gap, least) in gaps.iter().zip(expected) {
        assert!(*gap >= *least && *gap <= least * 1.25 + 0.01, "{gaps:?}, expected {expected:?}");
    }
}

fn offline() -> Result<HttpResponse, TransportFailure> {
    Err(TransportFailure::Network("offline".into()))
}

#[tokio::test(start_paused = true)]
async fn hands_out_each_event_once_and_slows_down_when_idle() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    for text in ["eins", "zwei", "drei"] {
        sa.send(text, None).await.unwrap();
    }
    let net = Timed::new(&pair);
    let mut watch = CircleWatch::new(net.session(sb));
    for (i, expected) in ["eins", "zwei", "drei"].into_iter().enumerate() {
        assert_eq!(text(&mut watch).await, (i as u64 + 1, expected.to_string()));
    }
    // Two pages at once, then further and further apart.
    quiet(&mut watch, 200).await;
    let gaps = net.gaps();
    assert_eq!(gaps[0], 0.0);
    assert!(gaps.len() >= 7, "{gaps:?}");
    assert_gaps(&gaps[1..], &[2.0, 4.0, 8.0, 16.0, 32.0, 60.0, 60.0][..gaps.len() - 1]);

    // Something new: fast again.
    sa.send("vier", None).await.unwrap();
    assert_eq!(text(&mut watch).await, (4, "vier".into()));
    let before = net.times().len();
    quiet(&mut watch, 5).await;
    assert_gaps(&net.gaps()[before - 1..before], &[2.0]);

    // Not acknowledged: a new watch brings them again, before any request.
    sb.acknowledge(2).await.unwrap();
    drop(watch);
    let requests = net.times().len();
    let mut again = CircleWatch::new(net.session(sb));
    assert_eq!(text(&mut again).await, (3, "drei".into()));
    assert_eq!(text(&mut again).await, (4, "vier".into()));
    assert_eq!(net.times().len(), requests);
}

#[tokio::test(start_paused = true)]
async fn a_wake_asks_soon_but_keeps_retry_after() {
    let pair = ActivatedPair::new().await;
    let net = Timed::new(&pair);
    let mut watch = CircleWatch::new(net.session(&pair.sessions[1]));
    let waker = watch.waker();
    quiet(&mut watch, 100).await;
    let before = net.times().len();
    waker.wake();
    waker.wake();
    quiet(&mut watch, 1).await;
    assert_eq!(net.times().len(), before + 1, "at once, and once");
    quiet(&mut watch, 9).await;
    assert_gaps(&net.gaps()[before..], &[2.0, 4.0]);

    let limited = problem_with(429, "circlepost.rate_limited", &[("Retry-After", "300")], json!({}));
    net.script(vec![Ok(limited)]);
    waker.wake();
    let Ok(WatchUpdate::Interrupted(Error::CirclePost(e))) = watch.next().await else { panic!() };
    assert_eq!(e.problem().unwrap().code, "circlepost.rate_limited");
    let refused = net.times().len();
    for _ in 0..29 {
        waker.wake();
        quiet(&mut watch, 10).await;
    }
    assert_eq!(net.times().len(), refused, "nothing before Retry-After");
    assert_eq!(watch.next().await, Ok(WatchUpdate::Restored));
    let gap = *net.gaps().last().unwrap();
    assert!((300.0..300.1).contains(&gap), "{gap}");

    // However often it is woken: one Pull per second.
    let (before, start) = (net.times().len(), Instant::now());
    while start.elapsed() < Duration::from_secs(10) {
        waker.wake();
        assert!(timeout(Duration::from_millis(50), watch.next()).await.is_err());
    }
    let pulls = net.times().len() - before;
    assert!((9..=11).contains(&pulls), "{pulls}");
}

#[tokio::test(start_paused = true)]
async fn an_outage_is_reported_once_and_bridged() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    let net = Timed::new(&pair);
    let mut watch = CircleWatch::new(net.session(sb));
    quiet(&mut watch, 100).await;
    sa.send("während der Störung", None).await.unwrap();
    let portal = response(200, "text/html", &[], "<html>Anmelden</html>");
    let expired = problem(401, "circlepost.signature_expired");
    net.script(vec![offline(), Ok(portal), Ok(expired), offline()]);
    let failed = Error::CirclePost(CirclePostError::Transport(TransportFailure::Network("offline".into())));
    assert_eq!(watch.next().await, Ok(WatchUpdate::Interrupted(failed)));
    let first = net.times().len();
    assert_eq!(watch.next().await, Ok(WatchUpdate::Restored));
    assert_eq!(text(&mut watch).await, (1, "während der Störung".into()));
    assert_gaps(&net.gaps()[first - 1..], &[2.0, 4.0, 8.0, 16.0]);
}

/// The caller drops `next` all the time while an answer takes long.
#[tokio::test(start_paused = true)]
async fn works_in_a_select_with_a_fast_timer() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    sa.send("langsam", None).await.unwrap();
    let net = Timed { delay: Duration::from_secs(5), ..Timed::new(&pair) };
    let mut watch = CircleWatch::new(net.session(sb));
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut ticks = 0;
    let update = loop {
        tokio::select! {
            update = watch.next() => break update,
            _ = tick.tick() => ticks += 1,
        }
    };
    assert!(matches!(update, Ok(WatchUpdate::Event(e)) if e.plaintext == Some("langsam".into())));
    assert_eq!(net.times().len(), 1);
    assert!((49..=52).contains(&ticks), "{ticks}");
}

#[tokio::test(start_paused = true)]
async fn a_refused_key_is_an_error_until_the_session_is_replaced() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    let net = Timed::new(&pair);
    let mut watch = CircleWatch::new(net.session(sb));
    quiet(&mut watch, 1).await;
    let new = circlepost::AuthorizationKey::generate();
    let credential = sb.rotate_authorization_key(new, |_| Ok(())).await.unwrap();
    sa.send("neu", None).await.unwrap();
    for _ in 0..3 {
        let Err(Error::CirclePost(e)) = watch.next().await else { panic!() };
        assert_eq!(e.problem().unwrap().code, "circlepost.authorization_key_inactive");
    }
    // Calling again does not hammer the server.
    assert!(net.gaps().iter().all(|gap| *gap >= 2.0), "{:?}", net.gaps());
    let session = watch.session().with_credential(credential);
    watch.set_session(session).unwrap();
    assert_eq!(text(&mut watch).await, (1, "neu".into()));

    let other = ActivatedPair::new().await;
    assert!(matches!(watch.set_session(other.sessions[1].clone()), Err(Error::Engine(_))));
}

#[tokio::test(start_paused = true)]
async fn ends_with_the_circle() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    let net = Timed::new(&pair);
    // A sends and leaves; B reads the rest first.
    sb.send("ungelesen", None).await.unwrap();
    sa.send("letzte", None).await.unwrap();
    sa.leave().await.unwrap();
    let mut left = CircleWatch::new(net.session(sa));
    let mut watch = CircleWatch::new(net.session(sb));
    let closed = WatchUpdate::Closed { final_head: Some(2), history_incomplete: false };
    let mut kinds = Vec::new();
    loop {
        match watch.next().await.unwrap() {
            WatchUpdate::Event(e) => kinds.push((e.sequence, e.kind)),
            end => {
                assert_eq!(end, closed);
                break;
            }
        }
    }
    assert_eq!(kinds, [(1, EventKind::OwnEcho), (2, EventKind::Application)]);
    let requests = net.times().len();
    assert_eq!(watch.next().await, Ok(closed.clone()));
    // Also for the member that left, which the server no longer answers.
    while let WatchUpdate::Event(_) = left.next().await.unwrap() {}
    assert!(matches!(left.next().await, Ok(WatchUpdate::Closed { final_head: Some(2), .. })));
    assert_eq!(net.times().len(), requests);
}

#[tokio::test(start_paused = true)]
async fn a_blocked_circle_is_an_error_without_further_requests() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    for text in ["eins", "zwei", "drei"] {
        sa.send(text, None).await.unwrap();
    }
    pair.provider.expire(sa.circle_id(), 3);
    let net = Timed::new(&pair);
    let mut watch = CircleWatch::new(net.session(sb));
    assert!(matches!(watch.next().await, Err(Error::Blocked(_))));
    let requests = net.times().len();
    assert!(matches!(watch.next().await, Err(Error::Blocked(_))));
    assert_eq!(net.times().len(), requests);
}
