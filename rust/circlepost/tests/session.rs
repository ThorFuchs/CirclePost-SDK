//! `CircleSession` against the provider in memory. The same flows run over
//! real HTTP in `interop.rs`.

mod common;

use circlepost::core::rng::OsRng;
use circlepost::core::encoding::Id16;
use circlepost::{CircleId, CirclePostError, CircleSession, CircleStorage, Clock, Error, IntentState, LeaveOutcome, MessageId, Phase, PullResult, SendOutcome, SystemClock};
use common::*;
use serde_json::json;

fn message_id() -> String {
    MessageId::new(SystemClock.now(), Id16::random(&mut OsRng)).unwrap().text()
}

/// Prepares a record without sending it, at a head the caller names.
async fn prepare(s: &CircleSession, at_head: u64, text: &str) -> String {
    let (circle, id, text) = (s.circle_id().text(), message_id(), text.as_bytes().to_vec());
    s.engine().call(move |mls| mls.prepare_application(&circle, at_head, &id, text, None)).await.unwrap().message_id
}

#[tokio::test]
async fn sends_pulls_in_pages_and_resolves_uncertain_and_lost_slots() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    accepted_at(1, sa.send("eins", Some("a-1")).await.unwrap());
    for (i, text) in ["zwei", "drei", "vier"].into_iter().enumerate() {
        accepted_at(i as u64 + 2, sb.send(text, None).await.unwrap());
    }
    // The provider serves two rows per page: Pull follows hasMore.
    let pulled = PullResult { integrated: 3, cursor: 4, head_at_read: 4, blocked: None, closed_at: None };
    assert_eq!(sa.pull().await.unwrap(), pulled);
    assert_eq!(texts(sa).await, ["zwei", "drei", "vier"]);
    sa.acknowledge(4).await.unwrap();
    assert!(sa.events().await.unwrap().is_empty());

    // Unknown outcome: the record stays pending until it was sent again.
    pair.provider.state().hold_appends = 1;
    let SendOutcome::Pending { message_id, reason, .. } = sa.send("fünf", None).await.unwrap() else { panic!() };
    assert_eq!(reason, "circlepost.delivery_service_unavailable");
    assert_eq!(sa.send("sechs", None).await, Err(Error::PendingRecord { message_id: message_id.clone() }));
    assert_eq!(accepted_at(5, sa.resume_pending().await.unwrap().unwrap()), message_id);
    assert_eq!(sa.resume_pending().await.unwrap(), None);
    let own = sa.credential().member_id.text();
    let sent: Vec<_> = pair.provider.state().seen.iter().filter(|s| s.path.ends_with("atHead=4") && s.member == own).cloned().collect();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].body, sent[1].body, "resent octet for octet");

    // Lost slot: B prepared at its stale head 4; A's record took 5.
    let stale = prepare(sb, 4, "zu spät").await;
    assert_eq!(sb.resume_pending().await.unwrap(), Some(SendOutcome::NotAccepted { message_id: stale }));
    assert_eq!(texts(sb).await.last().unwrap(), "fünf");

    accepted_at(6, sb.self_update().await.unwrap());
    accepted_at(7, sa.send("sieben", None).await.unwrap());
    sb.pull().await.unwrap();
    assert_eq!(texts(sb).await.last().unwrap(), "sieben");
    for s in &pair.sessions {
        let status = s.status().await.unwrap();
        assert_eq!((status.epoch, status.cursor, status.pending), (2, 7, None));
    }
}

#[tokio::test]
async fn leave_closes_for_everyone_and_a_late_record_is_refused() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    accepted_at(1, sa.send("eins", None).await.unwrap());
    let late = prepare(sa, 1, "zu spät").await;

    let left = sb.leave().await.unwrap();
    let LeaveOutcome::Left(receipt) = &left else { panic!("{left:?}") };
    assert_eq!(receipt.final_head, 1);
    let status = sb.status().await.unwrap();
    assert!(status.leaving && status.phase == Phase::Closed);
    assert_eq!(sb.leave().await.unwrap(), left, "the original receipt");
    assert_eq!(sb.send("danach", None).await, Err(Error::Leaving));
    let before = pair.provider.requests();
    assert_eq!(sb.pull().await.unwrap().cursor, 1);
    assert_eq!(pair.provider.requests(), before, "read to the end: the provider is not asked");

    assert_eq!(sa.resume_pending().await, Err(Error::Closed { final_head: Some(1) }));
    assert_eq!(sa.status().await.unwrap().pending.unwrap().message_id, late);
    assert_eq!(sa.send("noch einmal", None).await, Err(Error::PendingRecord { message_id: late }));
    let rotated = sa.rotate_authorization_key(circlepost::AuthorizationKey::generate(), |_| panic!("no key is stored after closure")).await;
    assert_eq!(rotated.unwrap_err(), Error::Closed { final_head: Some(1) });
    for s in &pair.sessions {
        s.erase(false).await.unwrap();
        assert_eq!(s.status().await.unwrap().phase, Phase::Erased);
    }
}

#[tokio::test]
async fn a_retention_gap_blocks_at_the_durable_cursor() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    for (i, text) in ["eins", "zwei", "drei"].into_iter().enumerate() {
        accepted_at(i as u64 + 1, sa.send(text, None).await.unwrap());
    }
    pair.provider.expire(sa.circle_id(), 3);
    let gap = sb.pull().await.unwrap();
    assert_eq!(gap.cursor, 0);
    assert_eq!(gap.blocked.as_deref(), Some("retention_gap: sequences 1..2 expired before integration"));
    assert!(sb.events().await.unwrap().is_empty(), "nothing after the gap is integrated");
    assert!(sb.status().await.unwrap().history_incomplete);
    let before = pair.provider.requests();
    sb.pull().await.unwrap();
    assert_eq!(pair.provider.requests(), before, "no further fetch");
    assert!(matches!(sb.send("x", None).await, Err(Error::Blocked(_))));
    accepted_at(4, sa.send("vier", None).await.unwrap());
    sb.erase(true).await.unwrap();
}

/// The states of CP-MLS-001 §9 stay apart, also when a send fails.
#[tokio::test]
async fn every_intent_is_in_one_state() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    // The Pull before the send fails: nothing was prepared.
    pair.provider.state().script.push_back(problem(503, "circlepost.delivery_service_unavailable"));
    assert!(matches!(sa.send("eins", Some("i1")).await, Err(Error::CirclePost(CirclePostError::Problem { .. }))));
    assert_eq!(sa.intent_state("i1").await.unwrap(), IntentState::NotSent);

    pair.provider.state().hold_appends = 1;
    let SendOutcome::Pending { message_id, .. } = sa.send("eins", Some("i1")).await.unwrap() else { panic!() };
    assert_eq!(sa.intent_state("i1").await.unwrap(), IntentState::Unresolved { message_id: message_id.clone() });
    accepted_at(1, sb.send("B", None).await.unwrap());
    sa.pull().await.unwrap();
    assert_eq!(sa.intent_state("i1").await.unwrap(), IntentState::NotAccepted { message_id });
    let message_id = accepted_at(2, sa.send("eins", Some("i1")).await.unwrap());
    assert_eq!(sa.intent_state("i1").await.unwrap(), IntentState::Accepted { message_id, sequence: 2 });
}

#[tokio::test]
async fn other_errors_keep_their_meaning() {
    let pair = ActivatedPair::new().await;
    let sa = &pair.sessions[0];
    let busy = problem_with(503, "circlepost.delivery_service_unavailable", &[("Retry-After", "7")], json!({}));
    pair.provider.state().script.push_back(busy);
    let Err(Error::CirclePost(CirclePostError::Problem { problem, retry_after_seconds })) = sa.pull().await else { panic!() };
    assert_eq!((problem.status, retry_after_seconds), (503, Some(7)));
    let unknown = CircleSession::new(sa.engine().clone(), sa.client().clone(), sa.credential().clone(), CircleId::random(&mut OsRng));
    assert!(matches!(unknown.pull().await, Err(Error::Engine(_))));
}

/// Commands of one Circle run one after another, also from several sessions.
#[tokio::test(flavor = "multi_thread")]
async fn parallel_sends_do_not_disturb_each_other() {
    let pair = ActivatedPair::new().await;
    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    let sends: Vec<_> = (0..10)
        .map(|i| {
            // Each with its own session over the same engine.
            let s = CircleSession::new(sa.engine().clone(), sa.client().clone(), sa.credential().clone(), sa.circle_id());
            tokio::spawn(async move { s.send(format!("Nachricht {i}"), None).await })
        })
        .collect();
    let mut sequences = Vec::new();
    for send in sends {
        let SendOutcome::Accepted { sequence, .. } = send.await.unwrap().unwrap() else { panic!() };
        sequences.push(sequence);
    }
    sequences.sort();
    assert_eq!(sequences, (1..=10).collect::<Vec<_>>());
    sb.pull().await.unwrap();
    let mut received = texts(sb).await;
    received.sort();
    assert_eq!(received, (0..10).map(|i| format!("Nachricht {i}")).collect::<Vec<_>>());
}

/// Two engines on one directory stand for two processes: file locks belong to
/// the open file.
#[tokio::test(flavor = "multi_thread")]
async fn processes_take_turns_on_one_database() {
    let pair = ActivatedPair::new().await;
    // The pair's databases are elsewhere; copy A's into a storage directory.
    let dir = pair.dir.path().join("shared");
    let first = CircleStorage::open_engine(&dir).await.unwrap();
    drop(first);
    let source = pair.dir.path().join("m0.sqlite");
    let target = dir.join(CircleStorage::DATABASE_NAME);
    std::fs::remove_file(&target).unwrap();
    let copy = format!("VACUUM INTO '{}'", target.display());
    rusqlite::Connection::open(&source).unwrap().execute_batch(&copy).unwrap();

    let [sa, sb] = &pair.sessions[..] else { unreachable!() };
    let mut sessions = Vec::new();
    for _ in 0..2 {
        let engine = CircleStorage::open_engine(&dir).await.unwrap();
        assert_eq!(engine.formation_ids().await.unwrap(), [pair.members[0].formation_id.clone()]);
        sessions.push(CircleSession::new(engine, pair.client.clone(), sa.credential().clone(), sa.circle_id()));
    }
    let mut sends = tokio::task::JoinSet::new();
    for i in 0..20 {
        let session = sessions[i % 2].clone();
        sends.spawn(async move { session.send(format!("{i}"), None).await });
    }
    while let Some(sent) = sends.join_next().await {
        assert!(matches!(sent.unwrap(), Ok(SendOutcome::Accepted { .. })));
    }
    sb.pull().await.unwrap();
    assert_eq!(texts(sb).await.len(), 20);
}
