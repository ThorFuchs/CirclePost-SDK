//! `FormationDeliveryDriver`: what the provider's answers become.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use circlepost::mls::{DeliveryObservation, FormationStage};
use circlepost::{
    AuthorizationKey, CirclePostClient, CircleSession, Clock, Error, FormationDeliveryDriver, FormationDeliveryRun, MemberCredential,
    SystemClock, Transport, TransportFailure,
};
use common::*;
use serde_json::json;

fn pair(dir: &tempfile::TempDir) -> (Member, Member) {
    let mut members = form_offline(FAKE_ORIGIN, &["Anna", "Eva"], dir.path());
    let b = members.pop().unwrap();
    (members.pop().unwrap(), b)
}

fn driver(m: &Member, transport: impl Transport + 'static, clock: impl Clock + 'static) -> FormationDeliveryDriver {
    FormationDeliveryDriver::new(m.engine.clone(), CirclePostClient::with_clock(origin(), transport, clock), m.credential.clone())
}

#[tokio::test]
async fn both_members_learn_the_assigned_circle_id() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = pair(&dir);
    let provider = FakeProvider::default();
    let clock = ManualClock::at(SystemClock.now());
    let client = CirclePostClient::with_clock(origin(), provider.clone(), clock.clone());

    // Before the provision there is no Circle to talk to.
    let early = CircleSession::for_formation(a.engine.clone(), client, a.credential.clone(), &a.formation_id).await;
    assert_eq!(early.err(), Some(Error::CircleIdNotAssigned { formation_id: a.formation_id.clone() }));

    let first = driver(&a, provider.clone(), clock.clone()).max_wait(0).run(&a.formation_id).await.unwrap();
    let FormationDeliveryRun::Deferred { not_before, status } = first else { panic!("{first:?}") };
    assert!(not_before > clock.now());
    assert_eq!(status.delivery.unwrap().observation, DeliveryObservation::Pending);
    assert_eq!(b.engine.pinned_circle_id(&b.formation_id).await.unwrap(), None);
    for m in [&b, &a] {
        // Within its limit the driver waits by itself.
        let run = driver(m, provider.clone(), clock.clone()).max_wait(600).run(&m.formation_id).await.unwrap();
        assert!(matches!(run, FormationDeliveryRun::Idle { .. }), "{run:?}");
        assert_eq!(run.status().stage, FormationStage::Activated);
    }
    let circle = a.engine.pinned_circle_id(&a.formation_id).await.unwrap().unwrap();
    assert_eq!(b.engine.pinned_circle_id(&b.formation_id).await.unwrap(), Some(circle));
    assert_ne!(circle.text(), a.formation_id);
    let routes: Vec<_> = provider.state().seen.iter().map(|s| format!("{} {}", s.method, s.path)).collect();
    assert_eq!(routes[0], format!("PUT /v1/formations/{}", a.formation_id));
    assert_eq!(routes[1], format!("POST /v1/formations/{}/activation", a.formation_id));
}

#[tokio::test]
async fn an_unknown_outcome_is_tried_again_and_retry_after_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (a, _) = pair(&dir);
    let provider = FakeProvider::default();
    let clock = ManualClock::at(SystemClock.now());
    let sent = Arc::new(AtomicUsize::new(0));
    let (count, foreign) = (sent.clone(), "EBESExQVFhcYGRobHB0eHw");
    let answers = Answer(move |_: &circlepost::HttpRequest| match count.fetch_add(1, Ordering::SeqCst) {
        0 => Err(TransportFailure::Network("reset".into())),
        // A status of another formation is no answer to this request.
        1 => Ok(json_response(
            201,
            json!({"circleID": "AAECAwQFBgcICQoLDA0ODw", "state": "pending", "rosterCommitment": "A".repeat(43), "rosterSize": 2,
                   "confirmationsReceived": 0, "formationID": foreign, "expiresAt": 4_000_000_000u64, "formationOutcome": "pending"}),
        )),
        _ => Ok(problem_with(503, "circlepost.delivery_service_unavailable", &[("Retry-After", "300")], json!({}))),
    });
    let first = driver(&a, answers, clock.clone()).max_wait(200);
    let FormationDeliveryRun::Deferred { not_before, status } = first.run(&a.formation_id).await.unwrap() else { panic!() };
    assert_eq!(sent.load(Ordering::SeqCst), 3);
    assert!(not_before >= clock.now() + 300);
    assert_eq!(status.circle_id, None, "nothing pinned from an untrusted answer");
    let delivery = status.delivery.unwrap();
    assert!(delivery.provision_exposed && delivery.observation == DeliveryObservation::Unknown);

    let run = driver(&a, provider.clone(), clock.clone()).max_wait(0).run(&a.formation_id).await.unwrap();
    assert!(matches!(run, FormationDeliveryRun::Deferred { .. }));
    assert_eq!(provider.requests(), 0, "never before the time");
}

#[tokio::test]
async fn another_key_is_refused_without_sending() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, _) = pair(&dir);
    a.credential = MemberCredential::new(a.credential.member_id, AuthorizationKey::generate());
    let provider = FakeProvider::default();
    let refused = driver(&a, provider.clone(), SystemClock).run(&a.formation_id).await;
    assert_eq!(refused, Err(Error::CredentialMismatch));
    assert_eq!(provider.requests(), 0);
    assert!(matches!(driver(&a, provider, SystemClock).run("x").await, Err(Error::Engine(_))));
}
