//! The Rust client against a local CirclePost provider over HTTP on the
//! loopback interface: the same ten flows and the admission flow that the
//! Swift and Kotlin clients run. Only `scripts/circle-s04-interop.sh` with
//! `CIRCLE_INTEROP_CLIENT=rust` runs them, each against a fresh provider.
//! Local interop evidence only; no conformance claim.

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use circlepost::core::encoding::Id16;
use circlepost::core::model::{CircleState, RotationState};
use circlepost::core::rng::OsRng;
use circlepost::mls::{DeliveryObservation, FormationStage};
use circlepost::{
    AdmissionAttester, AdmissionWallet, AuthorizationKey, AuthorizationKeySlot, AuthorizationKeyStore, BoxFuture, CircleId, CircleMember,
    CirclePostClient, CirclePostError, CircleSession, CircleStorage, Clock, DeliveryOrigin, EnrollmentTokenAttester, Error,
    FormationDeliveryDriver, FormationDeliveryRun, FormationId, HttpRequest, HttpResponse, HttpTransport, LeaveOutcome, MemberCredential, MemberId, MessageId, Phase,
    PlainFileKeyStore, SendOutcome, SystemClock, Transport, TransportFailure,
};
use common::{accepted_at, form_offline, texts, Member};

/// The system clock plus the offset of the harness's test clock.
#[derive(Clone, Default)]
struct HarnessClock(Arc<AtomicU64>);

impl Clock for HarnessClock {
    fn now(&self) -> u64 {
        SystemClock.now() + self.0.load(Ordering::SeqCst)
    }
}

/// Waits by moving the test clock.
#[derive(Clone)]
struct FastClock(Harness);

impl Clock for FastClock {
    fn now(&self) -> u64 {
        self.0.clock.now()
    }

    fn sleep(&self, seconds: u64) -> BoxFuture<'_, ()> {
        Box::pin(self.0.advance_clock(seconds))
    }
}

/// The provider that the script started.
#[derive(Clone)]
struct Harness {
    origin: String,
    transport: HttpTransport,
    control: String,
    clock: HarnessClock,
    client: CirclePostClient,
}

impl Harness {
    fn new() -> Self {
        let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is missing; run scripts/circle-s04-interop.sh"));
        let origin = env("CIRCLEPOST_S04_ORIGIN");
        let transport = HttpTransport::loopback(env("CIRCLEPOST_S04_PORT").parse().unwrap()).unwrap();
        let clock = HarnessClock::default();
        let client = CirclePostClient::with_clock(DeliveryOrigin::parse(&origin).unwrap(), transport.clone(), clock.clone());
        Harness { origin, transport, control: env("CIRCLEPOST_S04_CONTROL").trim_end_matches('/').into(), clock, client }
    }

    fn formed(&self, labels: &[&str], dir: &Path) -> Vec<Member> {
        form_offline(&self.origin, labels, dir)
    }

    fn session(&self, m: &Member, circle: CircleId) -> CircleSession {
        CircleSession::new(m.engine.clone(), self.client.clone(), m.credential.clone(), circle)
    }

    fn driver(&self, m: &Member, max_wait: u64) -> FormationDeliveryDriver {
        FormationDeliveryDriver::new(m.engine.clone(), self.client.clone(), m.credential.clone()).max_wait(max_wait)
    }

    /// A driver whose waits advance the provider's clock.
    fn fast_driver(&self, m: &Member, max_wait: u64) -> FormationDeliveryDriver {
        let client = CirclePostClient::with_clock(self.client.origin().clone(), self.transport.clone(), FastClock(self.clone()));
        FormationDeliveryDriver::new(m.engine.clone(), client, m.credential.clone()).max_wait(max_wait)
    }

    async fn control(&self, path: &str, body: String) -> serde_json::Value {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let request = client.post(format!("{}/{path}", self.control)).header("Content-Type", "application/json").body(body);
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 200);
        serde_json::from_str(&response.text().await.unwrap()).unwrap()
    }

    /// Moves the provider's clock and this process's clients forward.
    async fn advance_clock(&self, seconds: u64) {
        let answer = self.control("clock", format!(r#"{{"advanceSeconds":{seconds}}}"#)).await;
        self.clock.0.store(answer["offset"].as_u64().unwrap(), Ordering::SeqCst);
    }

    /// Ends every provider execution and opens the storage again from disk.
    async fn restart_provider(&self) {
        assert_eq!(self.control("restart", String::new()).await["restarted"], true);
    }

    /// The assigned CircleID, the same for every member and never the FormationID.
    async fn pinned_circle(&self, members: &[Member]) -> CircleId {
        let circle = members[0].engine.pinned_circle_id(&members[0].formation_id).await.unwrap().unwrap();
        for m in members {
            assert_eq!(m.engine.pinned_circle_id(&m.formation_id).await.unwrap(), Some(circle));
        }
        assert_ne!(circle.text(), members[0].formation_id);
        circle
    }

    /// Activation (CP-FP-001 §6) with one admission wallet per member, if any.
    async fn activate(&self, members: &[Member], wallets: &[Arc<AdmissionWallet>]) -> CircleId {
        let driver = |i: usize, max_wait| match wallets.get(i) {
            Some(wallet) => self.driver(&members[i], max_wait).admission(wallet.clone()),
            None => self.driver(&members[i], max_wait),
        };
        for (i, m) in members.iter().enumerate() {
            driver(i, 0).run(&m.formation_id).await.unwrap();
        }
        for (i, m) in members.iter().enumerate() {
            let run = driver(i, 5).run(&m.formation_id).await.unwrap();
            assert!(matches!(run, FormationDeliveryRun::Idle { .. }), "{run:?}");
            assert_eq!((run.status().stage, run.status().keys_erased), (FormationStage::Activated, true));
        }
        self.pinned_circle(members).await
    }
}

/// HTTP status and code of an answer that must be a problem.
#[track_caller]
fn refusal<T: std::fmt::Debug>(result: Result<T, CirclePostError>) -> (u16, String, Option<u64>) {
    match result {
        Err(CirclePostError::Problem { problem, retry_after_seconds }) => (problem.status, problem.code, retry_after_seconds),
        other => panic!("not a problem: {other:?}"),
    }
}

fn message_id(now: u64) -> MessageId {
    MessageId::new(now, Id16::random(&mut OsRng)).unwrap()
}

/// Prepares a record at a head the caller names, without sending it.
async fn prepare(m: &Member, circle: CircleId, at_head: u64, now: u64, text: &str, intent: &str) -> (MessageId, Vec<u8>) {
    let (id, text, intent) = (message_id(now), text.as_bytes().to_vec(), intent.to_string());
    let record = m.engine.call(move |mls| mls.prepare_application(&circle.text(), at_head, &id.text(), text, Some(intent)));
    (id, record.await.unwrap().bytes)
}

#[tokio::test]
#[ignore = "needs a provider: scripts/circle-s04-interop.sh"]
async fn two_endpoints_form_activate_and_exchange() {
    let (h, dir) = (Harness::new(), tempfile::tempdir().unwrap());
    let members = h.formed(&["Anna", "Eva"], dir.path());
    let [a, b] = &members[..] else { unreachable!() };
    let caps = h.client.capabilities().await.unwrap();
    assert_eq!((caps.max_live_circles, caps.client_admission), (100, None));

    // The creator provisions and confirms (202), the invitee confirms (200),
    // the creator confirms again and observes the active Circle.
    let first = h.driver(a, 0).run(&a.formation_id).await.unwrap();
    assert!(matches!(first, FormationDeliveryRun::Deferred { .. }), "{first:?}");
    assert_eq!(first.status().delivery.as_ref().unwrap().observation, DeliveryObservation::Pending);
    for m in [b, a] {
        let run = h.driver(m, 5).run(&m.formation_id).await.unwrap();
        assert!(matches!(run, FormationDeliveryRun::Idle { .. }), "{run:?}");
        assert_eq!((run.status().stage, run.status().keys_erased), (FormationStage::Activated, true));
    }
    let circle = h.pinned_circle(&members).await;
    let (sa, sb) = (h.session(a, circle), h.session(b, circle));
    let head = h.client.head(circle, &a.credential, None).await.unwrap();
    assert_eq!((head.head, head.state), (0, CircleState::Active));

    accepted_at(1, sa.send("Hallo Eva", Some("a-1")).await.unwrap());
    assert_eq!(sb.pull().await.unwrap().cursor, 1);
    assert_eq!(texts(&sb).await, ["Hallo Eva"]);
    accepted_at(2, sb.send("Hallo Anna", None).await.unwrap());
    sa.pull().await.unwrap();
    assert_eq!(texts(&sa).await, ["Hallo Anna"]);

    // A self-update: both move to epoch 2 and keep talking.
    accepted_at(3, sa.self_update().await.unwrap());
    sb.pull().await.unwrap();
    assert_eq!((sa.status().await.unwrap().epoch, sb.status().await.unwrap().epoch), (2, 2));
    accepted_at(4, sb.send("nach dem Update", None).await.unwrap());
    sa.pull().await.unwrap();
    assert_eq!(texts(&sa).await.last().unwrap(), "nach dem Update");

    // Conflict: B prepares at its old head 4 after A took slot 5.
    accepted_at(5, sa.send("zuerst", None).await.unwrap());
    let (stale, _) = prepare(b, circle, 4, h.clock.now(), "zu spät", "b-late").await;
    assert_eq!(sb.resume_pending().await.unwrap(), Some(SendOutcome::NotAccepted { message_id: stale.text() }));
    assert_eq!(texts(&sb).await.last().unwrap(), "zuerst");

    // A lost answer: the exact retry replays the stored record.
    let (id, bytes) = prepare(a, circle, 5, h.clock.now(), "einmal", "a-once").await;
    let (lost, created) = h.client.append(circle, 5, id, bytes.clone(), &a.credential).await.unwrap();
    assert!(created);
    assert_eq!(h.client.append(circle, 5, id, bytes, &a.credential).await.unwrap(), (lost, false));
    assert_eq!(accepted_at(6, sa.resume_pending().await.unwrap().unwrap()), id.text());
    sb.pull().await.unwrap();
    assert_eq!(texts(&sb).await.iter().filter(|t| *t == "einmal").count(), 1);

    assert_eq!(h.client.head(circle, &b.credential, None).await.unwrap().head, 6);
    for s in [&sa, &sb] {
        let status = s.status().await.unwrap();
        assert_eq!((status.cursor, status.pending, status.blocked), (6, None, None));
    }

    // After a rotation the old key is refused (CP-KL-001).
    let next = AuthorizationKey::generate();
    let rotated = sb.rotate_authorization_key(next.clone(), |_| Ok(())).await.unwrap();
    assert_eq!(rotated.key.key_id(), next.key_id());
    assert_eq!(refusal(h.client.head(circle, &b.credential, None).await).0, 403);
    let sb = sb.with_credential(rotated);
    accepted_at(7, sb.send("neuer Schlüssel", None).await.unwrap());
    sa.pull().await.unwrap();
    assert_eq!(texts(&sa).await.last().unwrap(), "neuer Schlüssel");

    // Leave closes the Circle for everyone (CP-CL-001).
    let LeaveOutcome::Left(receipt) = sa.leave().await.unwrap() else { panic!() };
    assert_eq!(receipt.final_head, 7);
    assert_eq!(sa.status().await.unwrap().phase, Phase::Closed);
    assert!(sb.pull().await.unwrap().closed_at.is_some());
    assert_eq!(sb.status().await.unwrap().phase, Phase::Closed);
    assert!(matches!(sb.send("zu spät", None).await, Err(Error::Closed { .. })));
}

#[tokio::test]
#[ignore = "needs a provider: scripts/circle-s04-interop.sh"]
async fn the_provider_refuses_foreign_members_and_unknown_circles() {
    let (h, dir) = (Harness::new(), tempfile::tempdir().unwrap());
    let members = h.formed(&["Anna", "Eva"], dir.path());
    let [a, b] = &members[..] else { unreachable!() };
    let unknown = CircleId::random(&mut OsRng);
    assert_eq!(refusal(h.client.head(unknown, &a.credential, None).await).1, "circlepost.authentication_failed");
    let early = CircleSession::for_formation(a.engine.clone(), h.client.clone(), a.credential.clone(), &a.formation_id).await;
    assert!(matches!(early.err(), Some(Error::CircleIdNotAssigned { .. })));
    h.driver(a, 0).run(&a.formation_id).await.unwrap();
    // The creator knows the CircleID; the invitee has not asked yet.
    let circle = a.engine.pinned_circle_id(&a.formation_id).await.unwrap().unwrap();
    assert_eq!(b.engine.pinned_circle_id(&b.formation_id).await.unwrap(), None);
    let by_formation = h.client.head(CircleId::parse(&a.formation_id).unwrap(), &a.credential, None).await;
    assert_eq!(refusal(by_formation).0, 401);
    let foreign = MemberCredential::new(MemberId::parse("CQkJCQkJCQkJCQkJCQkJCQ").unwrap(), AuthorizationKey::generate());
    assert_eq!(refusal(h.client.head(circle, &foreign, None).await).0, 401);
}

#[tokio::test]
#[ignore = "needs a provider: scripts/circle-s04-interop.sh"]
async fn three_members_talk_after_a_provider_restart() {
    let (h, dir) = (Harness::new(), tempfile::tempdir().unwrap());
    let members = h.formed(&["Anna", "Eva", "Ben"], dir.path());
    let circle = h.activate(&members, &[]).await;
    let sessions: Vec<_> = members.iter().map(|m| h.session(m, circle)).collect();
    accepted_at(1, sessions[2].send("von Ben", None).await.unwrap());
    h.restart_provider().await;
    for s in &sessions[..2] {
        s.pull().await.unwrap();
        assert_eq!(texts(s).await, ["von Ben"]);
    }
    accepted_at(2, sessions[0].send("nach dem Neustart", None).await.unwrap());
    for s in &sessions[1..] {
        s.pull().await.unwrap();
        assert_eq!(texts(s).await.last().unwrap(), "nach dem Neustart");
    }
}

/// The application stops at the dangerous points of a rotation. Engine and
/// keys are then opened again from their files.
#[tokio::test]
#[ignore = "needs a provider: scripts/circle-s04-interop.sh"]
async fn a_member_rotates_recovers_after_crashes_and_erases_its_keys() {
    let (h, dir) = (Harness::new(), tempfile::tempdir().unwrap());
    let members = h.formed(&["Anna", "Ben"], dir.path());
    let circle = h.activate(&members, &[]).await;
    let anna = members[0].clone();
    let sb = h.session(&members[1], circle);
    let formation = FormationId::parse(&anna.formation_id).unwrap();
    let key_dir = dir.path().join("keys");
    let keys = PlainFileKeyStore::open(&key_dir).unwrap();
    // The file that CircleStorage opens.
    let profile = tempfile::tempdir().unwrap();
    drop(members);
    let credential = anna.credential.clone();
    drop(anna);
    for suffix in ["", "-wal", "-shm"] {
        let from = dir.path().join(format!("m0.sqlite{suffix}"));
        if from.exists() {
            std::fs::rename(from, profile.path().join(format!("{}{suffix}", CircleStorage::DATABASE_NAME))).unwrap();
        }
    }
    let launch = || async {
        let engine = CircleStorage::open_engine(profile.path()).await.unwrap();
        let keys = Arc::new(PlainFileKeyStore::open(&key_dir).unwrap());
        CircleMember::open(engine, h.client.clone(), formation, keys).await.unwrap()
    };
    let says = |member: CircleMember, text: &'static str| {
        let sb = sb.clone();
        async move {
            let sent = member.session().await.unwrap().send(text, None).await.unwrap();
            assert!(matches!(sent, SendOutcome::Accepted { .. }), "{text}: {sent:?}");
            sb.pull().await.unwrap();
            assert_eq!(texts(&sb).await.last().unwrap(), text);
        }
    };
    let active = |member: CircleMember| async move { member.credential().await.unwrap().key.key_id() };
    let pending = || keys.load(formation, AuthorizationKeySlot::Pending).unwrap().map(|k| k.key_id());

    let member = launch().await;
    assert!(!member.recover().await.unwrap());
    member.adopt(credential.key.clone()).await.unwrap();
    says(member.clone(), "Formationsschlüssel").await;
    let first = member.rotate_key().await.unwrap().credential().clone();
    assert_eq!(pending(), None);
    says(member.clone(), "erste Rotation").await;
    assert_eq!(refusal(h.client.head(circle, &credential, None).await).1, "circlepost.authorization_key_inactive");

    // Crash 1: after phase one. The provider restarts too.
    let second = AuthorizationKey::generate();
    keys.save(&second, formation, AuthorizationKeySlot::Pending).unwrap();
    let phase_one = h.client.register_key_rotation(circle, &second, &first).await.unwrap();
    assert_eq!(phase_one.old_key_id, first.key.key_id());
    h.restart_provider().await;
    drop(member);
    let member = launch().await;
    assert!(member.recover().await.unwrap());
    assert_eq!((active(member.clone()).await, pending()), (second.key_id(), None));
    says(member.clone(), "nach Absturz eins").await;

    // Crash 2: confirmed, but stopped before the promotion.
    let third = AuthorizationKey::generate();
    let retained = Arc::new(PlainFileKeyStore::open(&key_dir).unwrap());
    let retain = move |key: &AuthorizationKey| retained.save(key, formation, AuthorizationKeySlot::Pending);
    member.session().await.unwrap().rotate_authorization_key(third.clone(), retain).await.unwrap();
    assert_eq!(active(member.clone()).await, second.key_id(), "not promoted yet");
    drop(member);
    let member = launch().await;
    assert!(member.recover().await.unwrap());
    assert_eq!((active(member.clone()).await, pending()), (third.key_id(), None));
    says(member.clone(), "nach Absturz zwei").await;

    // Away for more than an hour after phase one: the rotation expired.
    let spent = AuthorizationKey::generate();
    keys.save(&spent, formation, AuthorizationKeySlot::Pending).unwrap();
    h.client.register_key_rotation(circle, &spent, &member.credential().await.unwrap()).await.unwrap();
    h.advance_clock(3_600).await;
    drop(member);
    let expired = launch().await.recover().await;
    assert_eq!(expired, Err(Error::RotationExpired { new_key_id: spent.key_id() }));
    assert_eq!(pending(), None);
    let member = launch().await;
    assert!(!member.recover().await.unwrap());
    assert_eq!(active(member.clone()).await, third.key_id());
    says(member.clone(), "alter Schlüssel gilt weiter").await;

    assert!(matches!(member.leave().await.unwrap(), LeaveOutcome::Left(_)));
    member.erase(false).await.unwrap();
    assert_eq!(std::fs::read_dir(&key_dir).unwrap().count(), 0);
}

#[tokio::test]
#[ignore = "needs a provider: scripts/circle-s04-interop.sh"]
async fn the_creator_aborts_after_provisioning_and_both_sides_stop() {
    let (h, dir) = (Harness::new(), tempfile::tempdir().unwrap());
    let members = h.formed(&["Anna", "Ben"], dir.path());
    let [a, b] = &members[..] else { unreachable!() };
    let run = h.fast_driver(a, 0).run(&a.formation_id).await.unwrap();
    assert!(matches!(run, FormationDeliveryRun::Deferred { .. }));
    let circle = CircleId::parse(run.status().circle_id.as_ref().unwrap()).unwrap();

    let (id, now) = (a.formation_id.clone(), h.clock.now());
    let aborted = a.engine.call(move |mls| mls.formation_abort(id, "changed my mind".into(), true, now)).await.unwrap();
    assert!(aborted.status.stopped.is_some());
    for m in [a, b] {
        let run = h.fast_driver(m, 600).run(&m.formation_id).await.unwrap();
        assert!(matches!(run, FormationDeliveryRun::Idle { .. }), "{run:?}");
        assert_eq!(run.status().delivery.as_ref().unwrap().observation, DeliveryObservation::Aborted);
        assert_ne!(run.status().stage, FormationStage::Activated);
    }
    assert!(a.engine.formation_status(&a.formation_id).await.unwrap().mls_state_erased);
    for m in &members {
        let (status, code, _) = refusal(h.client.head(circle, &m.credential, None).await);
        assert_eq!((status, code.as_str()), (404, "circlepost.resource_not_found"));
    }
}

#[tokio::test]
#[ignore = "needs a provider: scripts/circle-s04-interop.sh"]
async fn a_pending_rotation_expires_and_the_old_key_stays() {
    let (h, dir) = (Harness::new(), tempfile::tempdir().unwrap());
    let members = h.formed(&["Anna", "Ben"], dir.path());
    let circle = h.activate(&members, &[]).await;
    let a = &members[0];
    let sa = h.session(a, circle);
    let retained = AuthorizationKey::generate();
    let pending = h.client.register_key_rotation(circle, &retained, &a.credential).await.unwrap();
    assert_eq!(pending.state, RotationState::Pending);
    h.advance_clock(3_600).await;
    let expired = sa.rotate_authorization_key(retained.clone(), |_| Ok(())).await;
    assert_eq!(expired.unwrap_err(), Error::RotationExpired { new_key_id: retained.key_id() });

    assert_eq!(h.client.head(circle, &a.credential, None).await.unwrap().state, CircleState::Active);
    let spent = MemberCredential::new(a.credential.member_id, retained);
    assert_eq!(refusal(h.client.head(circle, &spent, None).await).1, "circlepost.authorization_key_inactive");
    let rotated = sa.rotate_authorization_key(AuthorizationKey::generate(), |_| Ok(())).await.unwrap();
    accepted_at(1, sa.with_credential(rotated).send("nach der Rotation", None).await.unwrap());
}

/// Repeats a request until the provider refuses it: the number of answers
/// and the Retry-After.
async fn until_limited<T: std::fmt::Debug, F: Future<Output = Result<T, CirclePostError>>>(most: u64, request: impl Fn() -> F) -> (u64, u64) {
    for answered in 0..=most {
        let result = request().await;
        if result.is_err() {
            let (status, code, retry_after) = refusal(result);
            assert_eq!((status, code.as_str()), (429, "circlepost.rate_limited"));
            return (answered, retry_after.unwrap());
        }
    }
    panic!("no rate limit after {most} requests");
}

#[tokio::test]
#[ignore = "needs a provider: scripts/circle-s04-interop.sh"]
async fn rate_limits_defer_the_exact_record_until_the_window_passes() {
    let (h, dir) = (Harness::new(), tempfile::tempdir().unwrap());
    let members = h.formed(&["Anna", "Ben"], dir.path());
    let [a, b] = &members[..] else { unreachable!() };
    let circle = h.activate(&members, &[]).await;
    let (sa, sb) = (h.session(a, circle), h.session(b, circle));
    let limits = h.client.capabilities().await.unwrap().limits;
    // One second into a fresh minute, so that the loops stay inside it.
    h.advance_clock(61 - h.clock.now() % 60).await;

    let (reads, wait) = until_limited(100, || h.client.head(circle, &a.credential, None)).await;
    assert_eq!(reads, limits.data_requests_per_member_per_minute);
    assert!((1..=60).contains(&wait));
    assert!(matches!(sa.pull().await, Err(Error::CirclePost(CirclePostError::Problem { .. }))));
    let (record, _) = prepare(a, circle, 0, h.clock.now(), "nach der Pause", "a-limited").await;
    let SendOutcome::Pending { message_id, reason, retry_after } = sa.resume_pending().await.unwrap().unwrap() else { panic!() };
    assert_eq!((message_id, reason.as_str()), (record.text(), "circlepost.rate_limited"));
    // One second less is the same window.
    assert!(retry_after == Some(wait) || retry_after == Some(wait - 1), "{retry_after:?} after {wait}");

    // Control requests have a limit of their own.
    h.client.register_key_rotation(circle, &AuthorizationKey::generate(), &a.credential).await.unwrap();
    let key = AuthorizationKey::generate();
    let (control, _) = until_limited(30, || h.client.register_key_rotation(circle, &key, &b.credential)).await;
    assert_eq!(control, limits.control_requests_per_member_per_minute);
    sb.pull().await.unwrap();

    h.advance_clock(wait).await;
    assert_eq!(accepted_at(1, sa.resume_pending().await.unwrap().unwrap()), record.text());
    sb.pull().await.unwrap();
    assert_eq!(texts(&sb).await, ["nach der Pause"]);
}

#[tokio::test]
#[ignore = "needs a provider: scripts/circle-s04-interop.sh"]
async fn eight_members_form_talk_update_and_close() {
    let (h, dir) = (Harness::new(), tempfile::tempdir().unwrap());
    let names = ["Anna", "Ben", "Cleo", "Dina", "Emil", "Finn", "Greta", "Hugo"];
    let members = h.formed(&names, dir.path());
    let circle = h.activate(&members, &[]).await;
    let sessions: Vec<_> = members.iter().map(|m| h.session(m, circle)).collect();
    for (i, s) in sessions.iter().enumerate() {
        accepted_at(i as u64 + 1, s.send(format!("{}: Hallo", names[i]), None).await.unwrap());
    }
    accepted_at(9, sessions[4].self_update().await.unwrap());
    accepted_at(10, sessions[7].send("Hugo: in Epoche 2", None).await.unwrap());
    for (s, name) in sessions.iter().zip(names) {
        s.pull().await.unwrap();
        let mut others: Vec<_> = names.iter().filter(|n| **n != name).map(|n| format!("{n}: Hallo")).collect();
        if name != "Hugo" {
            others.push("Hugo: in Epoche 2".into());
        }
        assert_eq!(texts(s).await, others, "{name}");
        let status = s.status().await.unwrap();
        assert_eq!((status.epoch, status.cursor), (2, 10));
    }
    let LeaveOutcome::Left(receipt) = sessions[2].leave().await.unwrap() else { panic!() };
    assert_eq!(receipt.final_head, 10);
    for s in &sessions {
        assert_eq!(s.pull().await.unwrap().cursor, 10);
        assert_eq!(s.status().await.unwrap().phase, Phase::Closed);
        s.erase(false).await.unwrap();
    }
}

/// Loses every Append before it reaches the provider.
struct Losing(HttpTransport);

impl Transport for Losing {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<HttpResponse, TransportFailure>> {
        if request.method == "POST" && request.target_uri.contains("/messages?") {
            return Box::pin(async { Err(TransportFailure::Network("lost".into())) });
        }
        self.0.send(request)
    }
}

#[tokio::test]
#[ignore = "needs a provider: scripts/circle-s04-interop.sh"]
async fn an_expired_record_in_a_quiet_circle_is_released() {
    let (h, dir) = (Harness::new(), tempfile::tempdir().unwrap());
    let members = h.formed(&["Anna", "Ben"], dir.path());
    let circle = h.activate(&members, &[]).await;
    let losing = Losing(h.transport.clone());
    let client = CirclePostClient::with_clock(h.client.origin().clone(), losing, h.clock.clone());
    let offline = CircleSession::new(members[0].engine.clone(), client, members[0].credential.clone(), circle);
    let SendOutcome::Pending { message_id, .. } = offline.send("verloren", None).await.unwrap() else { panic!() };

    h.advance_clock(86_401).await;
    let (sa, sb) = (h.session(&members[0], circle), h.session(&members[1], circle));
    assert_eq!(sa.resume_pending().await.unwrap(), Some(SendOutcome::NotAccepted { message_id }));
    accepted_at(1, sa.send("neu", None).await.unwrap());
    assert_eq!(sb.pull().await.unwrap().blocked, None);
    assert_eq!(texts(&sb).await, ["neu"]);
}

#[tokio::test]
#[ignore = "needs a provider: scripts/circle-s04-interop.sh"]
async fn a_retention_gap_blocks_the_lagging_member_and_closure_expires() {
    let (h, dir) = (Harness::new(), tempfile::tempdir().unwrap());
    let members = h.formed(&["Anna", "Ben"], dir.path());
    let circle = h.activate(&members, &[]).await;
    let (sa, sb) = (h.session(&members[0], circle), h.session(&members[1], circle));
    let retention = h.client.head(circle, &members[0].credential, None).await.unwrap().minimum_retention_seconds;
    for (i, text) in ["eins", "zwei", "drei"].into_iter().enumerate() {
        accepted_at(i as u64 + 1, sa.send(text, None).await.unwrap());
    }
    // B never pulls; the records outlive the retention period.
    h.advance_clock(retention + 1).await;
    let gap = sb.pull().await.unwrap();
    assert_eq!((gap.cursor, gap.integrated), (0, 0));
    assert_eq!(gap.blocked.as_deref(), Some("retention_gap: sequences 1..3 expired before integration"));
    let head = h.client.head(circle, &members[1].credential, None).await.unwrap();
    assert_eq!((head.head, head.retention_floor), (3, 4));
    assert!(matches!(sb.send("Ben", None).await, Err(Error::Blocked(_))));
    assert_eq!(sb.pull().await.unwrap().cursor, 0);

    accepted_at(4, sa.send("vier", None).await.unwrap());
    sb.erase(true).await.unwrap();
    let LeaveOutcome::Left(receipt) = sa.leave().await.unwrap() else { panic!() };
    assert_eq!(receipt.final_head, 4);
    sa.erase(false).await.unwrap();

    h.advance_clock(retention + 1).await;
    for m in &members {
        let (status, code, _) = refusal(h.client.head(circle, &m.credential, None).await);
        assert_eq!((status, code.as_str()), (404, "circlepost.resource_not_found"));
    }
}

#[tokio::test]
#[ignore = "needs a provider with CIRCLE_INTEROP_ADMISSION: scripts/circle-s04-interop.sh"]
async fn admission_enrollment_tokens_admit_a_formation() {
    let (h, dir) = (Harness::new(), tempfile::tempdir().unwrap());
    let enrollment = std::env::var("CIRCLEPOST_S04_ENROLLMENT").expect("CIRCLE_INTEROP_ADMISSION");
    let capability = h.client.capabilities().await.unwrap().client_admission.expect("the provider advertises admission");
    let profile = |name: &str| {
        let path = dir.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let wallet = |name: &str, attester: EnrollmentTokenAttester| {
        let attesters: Vec<Box<dyn AdmissionAttester>> = vec![Box::new(attester)];
        Arc::new(AdmissionWallet::new(profile(name), h.client.clone(), capability.clone(), attesters).unwrap())
    };

    let stranger = wallet("stranger", EnrollmentTokenAttester::new([1; 32]));
    let Err(Error::CirclePost(rejected)) = stranger.prepare().await else { panic!() };
    let (status, code, _) = refusal(Err::<(), _>(rejected));
    assert_eq!((status, code.as_str()), (403, "circlepost.admission_rejected"));
    assert_eq!(stranger.available().await.unwrap(), 0);

    // Without a token the provision is refused and the core pauses.
    let refused = h.formed(&["Eve", "Finn"], &profile("refused"));
    let run = h.driver(&refused[0], 0).run(&refused[0].formation_id).await.unwrap();
    assert!(matches!(run, FormationDeliveryRun::Idle { .. }), "{run:?}");
    assert_eq!(run.status().circle_id, None);

    let members = h.formed(&["Anna", "Ben"], &profile("admitted"));
    let attester = || EnrollmentTokenAttester::from_base64url(&enrollment).unwrap();
    let wallets = [wallet("anna", attester()), wallet("ben", attester())];
    let circle = h.activate(&members, &wallets).await;
    let max = capability.max_tokens_per_request.min(64) as usize;
    let expected = if capability.required_for_activation() { [max - 2, max - 1] } else { [max - 1, 0] };
    assert_eq!([wallets[0].available().await.unwrap(), wallets[1].available().await.unwrap()], expected);

    h.session(&members[0], circle).send("admitted", None).await.unwrap();
    let sb = h.session(&members[1], circle);
    sb.pull().await.unwrap();
    assert_eq!(texts(&sb).await, ["admitted"]);
}
