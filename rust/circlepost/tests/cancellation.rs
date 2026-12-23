//! Dropped futures. Each command is stopped at each of its requests, once
//! before the request reaches the provider and once after, and also at
//! arbitrary moments. Afterwards the documented call settles it, and nothing
//! is lost or stored twice.

mod common;

use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use circlepost::mls::FormationStage;
use circlepost::{
    AuthorizationKeySlot, AuthorizationKeyStore, BoxFuture, CircleMember, CirclePostClient, CircleSession, FormationDeliveryDriver,
    FormationId, HttpRequest, HttpResponse, InMemoryKeyStore, IntentState, LeaveOutcome, SendOutcome, Transport, TransportFailure,
};
use common::*;
use tokio::sync::Notify;

/// Passes requests to the provider until one is to get no answer.
#[derive(Clone)]
struct Cut {
    provider: FakeProvider,
    /// Requests left before the one that hangs.
    left: Arc<AtomicUsize>,
    /// Whether the provider still gets that one.
    delivered: bool,
    hanging: Arc<Notify>,
}

impl Transport for Cut {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<HttpResponse, TransportFailure>> {
        Box::pin(async {
            if self.left.fetch_sub(1, Ordering::SeqCst) > 0 {
                return self.provider.send(request).await;
            }
            if self.delivered {
                let _ = self.provider.send(request).await;
            }
            self.hanging.notify_one();
            std::future::pending().await
        })
    }
}

impl Cut {
    fn new(provider: &FakeProvider, request: usize, delivered: bool) -> Self {
        Cut { provider: provider.clone(), left: Arc::new(AtomicUsize::new(request)), delivered, hanging: Arc::default() }
    }

    /// Runs `command` and drops it when its request hangs. True if it ended
    /// before that.
    async fn drops<T>(&self, command: impl Future<Output = T>) -> bool {
        tokio::select! {
            _ = command => true,
            _ = self.hanging.notified() => false,
        }
    }

    fn session(&self, s: &CircleSession) -> CircleSession {
        let client = CirclePostClient::new(origin(), self.clone());
        CircleSession::new(s.engine().clone(), client, s.credential().clone(), s.circle_id())
    }
}

/// Every cut of a command, until one lets it end. Returns their number.
macro_rules! every_cut {
    (|$request:ident, $delivered:ident| $body:expr) => {{
        let mut cuts = 0;
        'requests: for $request in 0.. {
            assert!($request < 20, "the command never ends");
            for $delivered in [false, true] {
                let ended: bool = $body;
                if ended {
                    break 'requests;
                }
                cuts += 1;
            }
        }
        cuts
    }};
}

/// What an application does after a send of which it does not know the end.
async fn settle(s: &CircleSession, text: &str, intent: &str) {
    match s.intent_state(intent).await.unwrap() {
        IntentState::NotSent => assert!(matches!(s.send(text, Some(intent)).await.unwrap(), SendOutcome::Accepted { .. })),
        IntentState::Unresolved { .. } => {
            assert!(matches!(s.resume_pending().await.unwrap(), Some(SendOutcome::Accepted { .. })))
        }
        IntentState::Accepted { .. } => {}
        IntentState::NotAccepted { .. } => panic!("nobody else took the slot"),
    }
    assert!(matches!(s.intent_state(intent).await.unwrap(), IntentState::Accepted { .. }));
}

#[tokio::test]
async fn a_dropped_send_is_settled_and_stored_once() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    let mut expected = Vec::new();
    let cuts = every_cut!(|request, delivered| {
        // Something to read before the append.
        assert!(matches!(sb.send("von Eva", None).await.unwrap(), SendOutcome::Accepted { .. }));
        let text = format!("{request} {delivered}");
        let cut = Cut::new(&pair.provider, request, delivered);
        let ended = cut.drops(cut.session(sa).send(text.clone(), Some(&text))).await;
        settle(sa, &text, &text).await;
        expected.push(text);
        ended
    });
    assert_eq!(cuts, 6, "fetch, append and the fetch of the echo");
    sb.pull().await.unwrap();
    assert_eq!(texts(sb).await, expected);
    assert_eq!(texts(sa).await.len(), expected.len());
}

#[tokio::test]
async fn a_dropped_pull_continues_where_it_stopped() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    let mut expected = Vec::new();
    let cuts = every_cut!(|request, delivered| {
        // Three records: two pages.
        for i in 0..3 {
            expected.push(format!("{request} {delivered} {i}"));
            sb.send(expected.last().unwrap().clone(), None).await.unwrap();
        }
        let cut = Cut::new(&pair.provider, request, delivered);
        let ended = cut.drops(cut.session(sa).pull()).await;
        sa.pull().await.unwrap();
        assert_eq!(texts(sa).await, expected);
        ended
    });
    assert_eq!(cuts, 4, "two pages");
}

#[tokio::test]
async fn a_dropped_self_update_is_settled() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    let cuts = every_cut!(|request, delivered| {
        let epoch = sa.status().await.unwrap().epoch;
        let cut = Cut::new(&pair.provider, request, delivered);
        let ended = cut.drops(cut.session(sa).self_update()).await;
        if sa.status().await.unwrap().pending.is_some() {
            assert!(matches!(sa.resume_pending().await.unwrap(), Some(SendOutcome::Accepted { .. })));
        } else if sa.status().await.unwrap().epoch == epoch {
            sa.self_update().await.unwrap();
        }
        assert_eq!(sa.status().await.unwrap().epoch, epoch + 1);
        // Both sides still understand each other.
        sb.send("danach", None).await.unwrap();
        sa.pull().await.unwrap();
        assert_eq!(texts(sa).await.last().unwrap(), "danach");
        sa.acknowledge(sa.status().await.unwrap().cursor).await.unwrap();
        ended
    });
    assert_eq!(cuts, 6);
}

#[tokio::test]
async fn a_dropped_leave_is_finished_by_the_next_one() {
    let cuts = every_cut!(|request, delivered| {
        let pair = ActivatedPair::new().await;
        let [sa, sb] = &pair.sessions[..] else { unreachable!() };
        sb.send("vorher", None).await.unwrap();
        let cut = Cut::new(&pair.provider, request, delivered);
        let ended = cut.drops(cut.session(sa).leave()).await;
        assert!(sa.status().await.unwrap().leaving, "the intent is durable");
        let LeaveOutcome::Left(receipt) = sa.leave().await.unwrap() else { panic!() };
        assert_eq!(receipt.final_head, 1);
        assert_eq!(texts(sa).await, ["vorher"]);
        ended
    });
    assert_eq!(cuts, 4, "fetch and leave");
}

#[tokio::test]
async fn a_dropped_rotation_is_finished_by_recover() {
    let pair = ActivatedPair::new().await;
    let m = &pair.members[0];
    let formation = FormationId::parse(&m.formation_id).unwrap();
    let keys = Arc::new(InMemoryKeyStore::default());
    keys.save(&m.credential.key, formation, AuthorizationKeySlot::Active).unwrap();
    let member = CircleMember::open(m.engine.clone(), pair.client.clone(), formation, keys.clone()).await.unwrap();
    let cuts = every_cut!(|request, delivered| {
        let before = member.credential().await.unwrap().key.key_id();
        let cut = Cut::new(&pair.provider, request, delivered);
        let cutting = CircleMember::open(m.engine.clone(), CirclePostClient::new(origin(), cut.clone()), formation, keys.clone());
        let ended = cut.drops(cutting.await.unwrap().rotate_key()).await;
        assert_eq!(member.recover().await.unwrap(), !ended);
        assert_ne!(member.credential().await.unwrap().key.key_id(), before);
        assert!(keys.load(formation, AuthorizationKeySlot::Pending).unwrap().is_none());
        assert!(matches!(member.session().await.unwrap().send("weiter", None).await.unwrap(), SendOutcome::Accepted { .. }));
        ended
    });
    assert_eq!(cuts, 4, "register and confirm");
}

#[tokio::test]
async fn a_dropped_formation_delivery_continues() {
    let cuts = every_cut!(|request, delivered| {
        let dir = tempfile::tempdir().unwrap();
        let members = form_offline(FAKE_ORIGIN, &["Anna", "Eva"], dir.path());
        let provider = FakeProvider::default();
        let clock = RushingClock::new();
        let driver = |m: &Member, transport: Cut| {
            let client = CirclePostClient::with_clock(origin(), transport, clock.clone());
            FormationDeliveryDriver::new(m.engine.clone(), client, m.credential.clone()).max_wait(600)
        };
        let through = || Cut::new(&provider, usize::MAX / 2, false);
        // Only the creator's requests are cut.
        let cut = Cut::new(&provider, request, delivered);
        let ended = cut.drops(driver(&members[0], cut.clone()).max_wait(0).run(&members[0].formation_id)).await;
        for m in [&members[0], &members[1], &members[0]] {
            driver(m, through()).max_wait(0).run(&m.formation_id).await.unwrap();
        }
        // A cut request leaves a wait behind, which the clock rushes through.
        for m in [&members[0], &members[1], &members[0]] {
            driver(m, through()).run(&m.formation_id).await.unwrap();
        }
        for m in &members {
            assert_eq!(m.engine.formation_status(&m.formation_id).await.unwrap().stage, FormationStage::Activated);
        }
        ended
    });
    assert!(cuts >= 4, "provision and confirmation: {cuts}");
}

/// Dropped at any moment, also while the engine works on another thread.
#[tokio::test(flavor = "multi_thread")]
async fn sends_dropped_at_any_moment_are_settled() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    let mut dropped = 0;
    let expected: Vec<_> = (0..60).map(|i| format!("Nachricht {i}")).collect();
    for (i, text) in expected.iter().enumerate() {
        let limit = Duration::from_micros(i as u64 * 250);
        dropped += usize::from(tokio::time::timeout(limit, sa.send(text.clone(), Some(text))).await.is_err());
        // Waits for the engine call that may still run.
        sa.pull().await.unwrap();
        settle(sa, text, text).await;
    }
    assert!(dropped > 0);
    sb.pull().await.unwrap();
    assert_eq!(texts(sb).await, expected);
}
