//! Behaviour of the circlepost-mls facade against CP-MLS-001. Local engine
//! evidence only: not CirclePost conformance, interop or native-device evidence.

use circlepost_mls::profile::{encode_b64url, log_aad};
use circlepost_mls::*;

const ORIGIN: &str = "https://delivery.example";
/// The provider-assigned CircleID the members pin (log AAD, addressing).
const CIRCLE: &str = "AAECAwQFBgcICQoLDA0ODw";
/// The client-chosen FormationID: the MLS group_id (CP-MLS-001 §2).
const FORMATION: &str = "v9ka8LHbOyB33Xld05-LcQ";

fn member_id(i: u8) -> String {
    encode_b64url(&[i; 16])
}

fn msg_id(n: u32) -> String {
    let mut r = [0u8; 16];
    r[..4].copy_from_slice(&n.to_be_bytes());
    format!("m1.1796040000.{}", encode_b64url(&r))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

/// A simulated Circle: one database per endpoint and the common ordered log.
struct Net {
    nodes: Vec<CircleMls>,
    ids: Vec<String>,
    log: Vec<LogEntry>,
    next_msg: u32,
}

impl Net {
    fn form(n: u8) -> (Net, Vec<FormationResult>) {
        let nodes: Vec<CircleMls> = (0..n).map(|_| CircleMls::open_in_memory().unwrap()).collect();
        let ids: Vec<String> = (1..=n).map(member_id).collect();
        let keys: Vec<Vec<u8>> = nodes.iter().zip(&ids).map(|(db, id)| db.begin_formation(FORMATION, id, ORIGIN).unwrap()).collect();
        let roster: Vec<RosterEntry> =
            ids.iter().zip(&keys).map(|(m, k)| RosterEntry { member_id: m.clone(), signature_key: k.clone() }).collect();
        let t = now();
        let kps: Vec<Vec<u8>> = nodes[1..].iter().map(|db| db.create_key_package(FORMATION, t - 60, t + 3600).unwrap()).collect();
        let created = nodes[0].create_group(FORMATION, roster.clone(), kps).unwrap();
        let welcome = created.welcome.clone().unwrap();
        let mut results = vec![created];
        for db in &nodes[1..] {
            results.push(db.join_group(FORMATION, roster.clone(), welcome.clone()).unwrap());
        }
        for db in &nodes {
            db.pin_circle_id(FORMATION, CIRCLE).unwrap();
        }
        (Net { nodes, ids, log: Vec::new(), next_msg: 0 }, results)
    }

    fn head(&self) -> u64 {
        self.log.len() as u64
    }

    fn fresh_id(&mut self) -> String {
        self.next_msg += 1;
        msg_id(self.next_msg)
    }

    /// The provider's conditional Append: accepted only at the current head.
    fn append(&mut self, sender: usize, record: &PreparedRecord) -> bool {
        if record.at_head != self.head() {
            return false;
        }
        self.log.push(LogEntry {
            sequence: self.head() + 1,
            sender_member_id: self.ids[sender].clone(),
            message_id: record.message_id.clone(),
            payload: record.bytes.clone(),
        });
        true
    }

    /// Delivers every log entry beyond node `i`'s cursor.
    fn sync(&self, i: usize) -> Vec<ReceiveOutcome> {
        let cursor = self.nodes[i].status(CIRCLE).unwrap().cursor;
        self.log[cursor as usize..].iter().map(|e| self.nodes[i].receive(CIRCLE, e.clone()).unwrap()).collect()
    }

    fn sync_all(&self) {
        for i in 0..self.nodes.len() {
            for o in self.sync(i) {
                assert!(!matches!(o, ReceiveOutcome::Blocked { .. }), "node {i}: {o:?}");
            }
        }
    }

    /// Reconciles node `i` to the head, then prepares and appends.
    fn send(&mut self, i: usize, text: &str) -> PreparedRecord {
        for o in self.sync(i) {
            assert!(!matches!(o, ReceiveOutcome::Blocked { .. }), "node {i}: {o:?}");
        }
        let id = self.fresh_id();
        let head = self.head();
        let r = self.nodes[i].prepare_application(CIRCLE, head, &id, text.as_bytes().to_vec(), Some(format!("intent-{text}"))).unwrap();
        assert!(self.append(i, &r));
        r
    }
}

#[test]
fn aad_matches_specification_fixture() {
    let aad = log_aad(ORIGIN, CIRCLE, "EBESExQVFhcYGRobHB0eHw", "m1.1796040300.UFFSU1RVVldYWVpbXF1eXw", 9_007_199_254_740_993).unwrap();
    assert_eq!(
        String::from_utf8(aad).unwrap(),
        r#"["CirclePost/1/MLS-log","https://delivery.example","AAECAwQFBgcICQoLDA0ODw","EBESExQVFhcYGRobHB0eHw","m1.1796040300.UFFSU1RVVldYWVpbXF1eXw","9007199254740993"]"#
    );
    assert!(log_aad("https://Delivery.example", CIRCLE, CIRCLE, &msg_id(1), 0).is_err(), "uppercase host");
    assert!(log_aad("https://delivery.example:443", CIRCLE, CIRCLE, &msg_id(1), 0).is_err(), "default port");
    assert!(log_aad(ORIGIN, CIRCLE, CIRCLE, "m1.01.AAAAAAAAAAAAAAAAAAAAAA", 0).is_err(), "noncanonical seconds");
    assert!(log_aad(ORIGIN, CIRCLE, CIRCLE, &msg_id(1), u64::MAX - 1).is_err(), "no assignable sequence");
}

#[test]
fn formation_reaches_common_epoch_one() {
    let (net, results) = Net::form(3);
    for r in &results {
        assert_eq!(r.epoch, 1);
        assert_eq!(r.epoch_authenticator, results[0].epoch_authenticator);
        assert_eq!(r.epoch_authenticator.len(), 32);
        assert_eq!(r.group_context, results[0].group_context);
    }
    assert!(results[0].welcome.is_some() && results[1].welcome.is_none());
    let ctx = br#"{"memberID":"AQEBAQEBAQEBAQEBAQEBAQ"}"#.to_vec();
    let x: Vec<Vec<u8>> = net.nodes.iter().map(|db| db.readiness_exporter(FORMATION, ctx.clone()).unwrap()).collect();
    assert!(x.iter().all(|v| v == &x[0] && v.len() == 32));
    for db in &net.nodes {
        let s = db.status(CIRCLE).unwrap();
        assert_eq!((s.phase, s.cursor, s.epoch, s.pending), (Phase::Active, 0, 1, None));
    }
}

#[test]
fn formation_rejects_unbound_material_and_restarts() {
    let a = CircleMls::open_in_memory().unwrap();
    let b = CircleMls::open_in_memory().unwrap();
    let ka = a.begin_formation(FORMATION, &member_id(1), ORIGIN).unwrap();
    let kb = b.begin_formation(FORMATION, &member_id(2), ORIGIN).unwrap();
    assert!(matches!(a.begin_formation(FORMATION, &member_id(1), ORIGIN), Err(CircleMlsError::NotPermitted(_))), "no restart in place");
    let t = now();
    assert!(b.create_key_package(FORMATION, t, t + 86_401).is_err(), "lifetime > 86400");
    let kp = b.create_key_package(FORMATION, t - 60, t + 3600).unwrap();
    assert!(matches!(b.create_key_package(FORMATION, t, t + 60), Err(CircleMlsError::NotPermitted(_))), "one KeyPackage");

    let good = vec![
        RosterEntry { member_id: member_id(1), signature_key: ka.clone() },
        RosterEntry { member_id: member_id(2), signature_key: kb.clone() },
    ];
    let mut wrong_key = good.clone();
    wrong_key[1].signature_key = vec![9u8; 32];
    assert!(matches!(a.create_group(FORMATION, wrong_key, vec![kp.clone()]), Err(CircleMlsError::Formation(_))));
    let mut wrong_member = good.clone();
    wrong_member[1].member_id = member_id(3);
    assert!(matches!(a.create_group(FORMATION, wrong_member, vec![kp.clone()]), Err(CircleMlsError::Formation(_))));
    a.pin_circle_id(FORMATION, CIRCLE).unwrap();
    assert_eq!(a.status(CIRCLE).unwrap().phase, Phase::Forming, "failed formation rolled back");

    let welcome = a.create_group(FORMATION, good.clone(), vec![kp]).unwrap().welcome.unwrap();
    // Joiner pins a different roster: the Welcome must be rejected.
    let mut other = good.clone();
    other[0].signature_key = vec![7u8; 32];
    assert!(matches!(b.join_group(FORMATION, other, welcome.clone()), Err(CircleMlsError::Formation(_))));
    assert!(b.join_group(FORMATION, good.clone(), welcome[..welcome.len() - 1].to_vec()).is_err(), "truncated Welcome");
    assert_eq!(b.join_group(FORMATION, good, welcome).unwrap().epoch, 1);
}

#[test]
fn application_records_echo_and_deliver() {
    let (mut net, _) = Net::form(3);
    let r = net.send(0, "hello");
    assert_eq!(r.kind, RecordKind::Application);
    assert!(r.bytes.len() <= 65_536);
    assert_eq!(&r.bytes[..4], &[0, 1, 0, 2], "mls10 PrivateMessage");
    assert_eq!(net.sync(0), vec![ReceiveOutcome::OwnEcho { message_id: r.message_id.clone(), kind: RecordKind::Application, epoch: 1 }]);
    for i in 1..3 {
        assert_eq!(
            net.sync(i),
            vec![ReceiveOutcome::Application { sender_member_id: net.ids[0].clone(), plaintext: b"hello".to_vec(), not_accepted_message_id: None }]
        );
        let events = net.nodes[i].events(CIRCLE).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!((events[0].sequence, events[0].kind, events[0].plaintext.as_deref()), (1, EventKind::Application, Some(&b"hello"[..])));
        net.nodes[i].acknowledge_events(CIRCLE, 1).unwrap();
        assert!(net.nodes[i].events(CIRCLE).unwrap().is_empty());
    }
    let own = net.nodes[0].events(CIRCLE).unwrap();
    assert_eq!((own[0].kind, own[0].intent_ref.as_deref()), (EventKind::OwnEcho, Some("intent-hello")));
    // Conversation continues in order.
    net.send(1, "reply");
    net.send(2, "third");
    net.sync_all();
    assert!(net.nodes.iter().all(|db| db.status(CIRCLE).unwrap().cursor == 3));
}

#[test]
fn prepare_requires_reconciled_head_and_single_attempt() {
    let (mut net, _) = Net::form(2);
    let id = net.fresh_id();
    assert!(matches!(net.nodes[0].prepare_application(CIRCLE, 1, &id, b"x".to_vec(), None), Err(CircleMlsError::NotPermitted(_))), "ahead");
    let r = net.nodes[0].prepare_application(CIRCLE, 0, &id, b"x".to_vec(), None).unwrap();
    let id2 = net.fresh_id();
    assert!(matches!(net.nodes[0].prepare_application(CIRCLE, 0, &id2, b"y".to_vec(), None), Err(CircleMlsError::NotPermitted(_))));
    assert_eq!(net.nodes[0].pending_record(CIRCLE).unwrap(), Some(r.clone()));
    // Oversize plaintext fails without burning state.
    let (mut net2, _) = Net::form(2);
    let big = net2.fresh_id();
    assert!(matches!(
        net2.nodes[0].prepare_application(CIRCLE, 0, &big, vec![0u8; 70_000], None),
        Err(CircleMlsError::InvalidInput(_))
    ));
    assert_eq!(net2.nodes[0].status(CIRCLE).unwrap().pending, None);
    net2.send(0, "after rollback");
    net2.sync_all();
}

#[test]
fn losing_attempt_is_resolved_by_peer_record_at_its_slot() {
    let (mut net, _) = Net::form(2);
    let (ida, idb) = (net.fresh_id(), net.fresh_id());
    let a = net.nodes[0].prepare_application(CIRCLE, 0, &ida, b"from A".to_vec(), Some("draft-7".into())).unwrap();
    let b = net.nodes[1].prepare_application(CIRCLE, 0, &idb, b"from B".to_vec(), None).unwrap();
    assert!(net.append(1, &b));
    assert!(!net.append(0, &a), "conditional Append refuses the stale predecessor");
    assert_eq!(
        net.sync(0),
        vec![ReceiveOutcome::Application { sender_member_id: net.ids[1].clone(), plaintext: b"from B".to_vec(), not_accepted_message_id: Some(ida) }]
    );
    let ev = net.nodes[0].events(CIRCLE).unwrap();
    assert_eq!((ev[0].kind, ev[0].intent_ref.as_deref()), (EventKind::AttemptNotAccepted, Some("draft-7")));
    assert_eq!(ev[1].kind, EventKind::Application);
    assert_eq!(net.nodes[0].pending_record(CIRCLE).unwrap(), None);
    // A new attempt for the same intent uses a fresh MessageID and predecessor.
    assert!(net.nodes[0].prepare_application(CIRCLE, 1, &a.message_id, b"from A".to_vec(), None).is_err(), "ID never reused");
    net.sync(1);
    net.send(0, "from A");
    net.sync_all();
}

#[test]
fn self_update_merges_on_own_echo_and_at_peers() {
    let (mut net, _) = Net::form(3);
    net.send(1, "epoch one");
    net.sync_all();
    let id = net.fresh_id();
    let c = net.nodes[0].prepare_self_update(CIRCLE, 1, &id).unwrap();
    assert_eq!(net.nodes[0].status(CIRCLE).unwrap().epoch, 1, "staged, not merged at creation");
    assert!(net.append(0, &c));
    assert_eq!(net.sync(0), vec![ReceiveOutcome::OwnEcho { message_id: id, kind: RecordKind::SelfUpdate, epoch: 2 }]);
    for i in 1..3 {
        assert!(matches!(&net.sync(i)[..], [ReceiveOutcome::PeerCommit { epoch: 2, .. }]));
    }
    let ctx = b"ctx".to_vec();
    let x: Vec<_> = net.nodes.iter().map(|db| db.readiness_exporter(FORMATION, ctx.clone()).unwrap()).collect();
    assert!(x.iter().all(|v| v == &x[0]), "same epoch-2 secrets");
    net.send(2, "epoch two");
    net.sync_all();
}

#[test]
fn competing_commits_resolve_by_log_order() {
    let (mut net, _) = Net::form(2);
    let (ia, ib) = (net.fresh_id(), net.fresh_id());
    let ca = net.nodes[0].prepare_self_update(CIRCLE, 0, &ia).unwrap();
    let cb = net.nodes[1].prepare_self_update(CIRCLE, 0, &ib).unwrap();
    assert!(net.append(1, &cb));
    assert!(!net.append(0, &ca));
    assert!(matches!(&net.sync(0)[..], [ReceiveOutcome::PeerCommit { epoch: 2, not_accepted_message_id: Some(m), .. }] if *m == ia));
    assert!(matches!(&net.sync(1)[..], [ReceiveOutcome::OwnEcho { epoch: 2, .. }]));
    net.send(0, "after race");
    net.send(1, "both in epoch 2");
    net.sync_all();
}

#[test]
fn stale_epoch_record_blocks_sticky() {
    let (mut net, _) = Net::form(3);
    let (ic, ib) = (net.fresh_id(), net.fresh_id());
    let commit = net.nodes[0].prepare_self_update(CIRCLE, 0, &ic).unwrap();
    let stale = net.nodes[1].prepare_application(CIRCLE, 0, &ib, b"late".to_vec(), None).unwrap();
    assert!(net.append(0, &commit));
    // A misbehaving provider appends B's epoch-1 record after the Commit.
    net.log.push(LogEntry { sequence: 2, sender_member_id: net.ids[1].clone(), message_id: stale.message_id.clone(), payload: stale.bytes.clone() });
    let out = net.sync(2);
    assert!(matches!(out[0], ReceiveOutcome::PeerCommit { epoch: 2, .. }));
    assert!(matches!(out[1], ReceiveOutcome::Blocked { reason: BlockReason::StaleEpoch, .. }));
    let s = net.nodes[2].status(CIRCLE).unwrap();
    assert_eq!((s.cursor, s.epoch), (1, 2), "cursor stays at the last trustworthy entry");
    assert!(s.blocked.unwrap().starts_with("stale_epoch"));
    assert!(matches!(net.nodes[2].receive(CIRCLE, net.log[1].clone()), Err(CircleMlsError::NotPermitted(_))), "sticky");
    let id = net.fresh_id();
    assert!(matches!(net.nodes[2].prepare_application(CIRCLE, 1, &id, b"x".to_vec(), None), Err(CircleMlsError::NotPermitted(_))));
}

#[test]
fn relabeled_position_fails_aad() {
    let (mut net, _) = Net::form(3);
    let (ia, ib) = (net.fresh_id(), net.fresh_id());
    let a = net.nodes[0].prepare_application(CIRCLE, 0, &ia, b"a".to_vec(), None).unwrap();
    let b = net.nodes[1].prepare_application(CIRCLE, 0, &ib, b"b".to_vec(), None).unwrap();
    assert!(net.append(0, &a));
    // Provider ignores the predecessor and stores B's record at sequence 2.
    net.log.push(LogEntry { sequence: 2, sender_member_id: net.ids[1].clone(), message_id: b.message_id.clone(), payload: b.bytes.clone() });
    let out = net.sync(2);
    assert!(matches!(out[0], ReceiveOutcome::Application { .. }));
    assert!(matches!(out[1], ReceiveOutcome::Blocked { reason: BlockReason::AadMismatch, .. }));
}

#[test]
fn forged_metadata_and_framing_block() {
    let (mut net, _) = Net::form(3);
    let id = net.fresh_id();
    let b = net.nodes[1].prepare_application(CIRCLE, 0, &id, b"b".to_vec(), None).unwrap();
    let as_sender = |sender: &str, message_id: &str, payload: Vec<u8>| LogEntry {
        sequence: 1,
        sender_member_id: sender.to_string(),
        message_id: message_id.to_string(),
        payload,
    };
    // Log claims C sent B's record.
    assert!(matches!(
        net.nodes[0].receive(CIRCLE, as_sender(&net.ids[2], &id, b.bytes.clone())).unwrap(),
        ReceiveOutcome::Blocked { reason: BlockReason::SenderMismatch, .. }
    ));
    // Wrong MessageID: the AAD binds it.
    let (net2, _) = Net::form(3);
    let mut net2 = net2;
    let id2 = net2.fresh_id();
    let b2 = net2.nodes[1].prepare_application(CIRCLE, 0, &id2, b"b".to_vec(), None).unwrap();
    assert!(matches!(
        net2.nodes[0].receive(CIRCLE, as_sender(&net2.ids[1], &msg_id(999), b2.bytes.clone())).unwrap(),
        ReceiveOutcome::Blocked { reason: BlockReason::AadMismatch, .. }
    ));
    // Garbage and trailing bytes.
    let mut trailing = b2.bytes.clone();
    trailing.push(0);
    assert!(matches!(
        net2.nodes[2].receive(CIRCLE, as_sender(&net2.ids[1], &id2, trailing)).unwrap(),
        ReceiveOutcome::Blocked { reason: BlockReason::BadFraming, .. }
    ));
    let (net3, _) = Net::form(2);
    assert!(matches!(
        net3.nodes[0].receive(CIRCLE, as_sender(&net3.ids[1], &msg_id(1), b"opaque-non-mls".to_vec())).unwrap(),
        ReceiveOutcome::Blocked { reason: BlockReason::BadFraming, .. }
    ));
    // A record attributed to ourselves that we never prepared.
    let (net4, _) = Net::form(2);
    assert!(matches!(
        net4.nodes[0].receive(CIRCLE, as_sender(&net4.ids[0], &msg_id(1), b2.bytes.clone())).unwrap(),
        ReceiveOutcome::Blocked { reason: BlockReason::UnwitnessedOwnRecord, .. }
    ));
    // Out-of-order delivery is a caller error, not a state change.
    assert!(matches!(
        net4.nodes[1].receive(CIRCLE, LogEntry { sequence: 2, ..as_sender(&net4.ids[0], &msg_id(1), b2.bytes) }),
        Err(CircleMlsError::InvalidInput(_))
    ));
}

#[test]
fn receipts_must_match_the_log() {
    let (mut net, _) = Net::form(2);
    let r = net.send(0, "x");
    use sha2::Digest;
    let digest = sha2::Sha256::digest(&r.bytes).to_vec();
    net.nodes[0].record_receipt(CIRCLE, &r.message_id, 1, digest.clone()).unwrap();
    net.sync_all();
    net.nodes[0].record_receipt(CIRCLE, &r.message_id, 1, digest.clone()).unwrap();
    assert!(net.nodes[0].status(CIRCLE).unwrap().blocked.is_none(), "late matching receipt is harmless");
    net.nodes[0].record_receipt(CIRCLE, &r.message_id, 2, digest).unwrap();
    assert!(net.nodes[0].status(CIRCLE).unwrap().blocked.unwrap().starts_with("receipt_conflict"));

    let (mut net, _) = Net::form(2);
    let id = net.fresh_id();
    let r = net.nodes[0].prepare_application(CIRCLE, 0, &id, b"x".to_vec(), None).unwrap();
    net.nodes[0].record_receipt(CIRCLE, &r.message_id, 1, vec![0u8; 32]).unwrap();
    assert!(net.nodes[0].status(CIRCLE).unwrap().blocked.is_some(), "digest mismatch blocks");
}

#[test]
fn state_survives_reopen_with_staged_commit() {
    let dir = std::env::temp_dir().join(format!("circle-mls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.sqlite");
    let _ = std::fs::remove_file(&path);
    let (mut net, _) = Net::form(2);
    // Move node 0 onto a file database by re-forming with a file-backed node.
    let a = CircleMls::open(path.to_str().unwrap()).unwrap();
    let b = CircleMls::open_in_memory().unwrap();
    let ka = a.begin_formation(FORMATION, &net.ids[0], ORIGIN).unwrap();
    let kb = b.begin_formation(FORMATION, &net.ids[1], ORIGIN).unwrap();
    let roster = vec![
        RosterEntry { member_id: net.ids[0].clone(), signature_key: ka },
        RosterEntry { member_id: net.ids[1].clone(), signature_key: kb },
    ];
    let t = now();
    let kp = b.create_key_package(FORMATION, t - 60, t + 600).unwrap();
    let w = a.create_group(FORMATION, roster.clone(), vec![kp]).unwrap().welcome.unwrap();
    b.join_group(FORMATION, roster, w).unwrap();
    a.pin_circle_id(FORMATION, CIRCLE).unwrap();
    b.pin_circle_id(FORMATION, CIRCLE).unwrap();
    net.nodes = vec![a, b];
    net.log.clear();

    let id = net.fresh_id();
    let c = net.nodes[0].prepare_self_update(CIRCLE, 0, &id).unwrap();
    // Crash: drop and reopen the file database.
    let b = net.nodes.pop().unwrap();
    drop(net.nodes.pop());
    let a = CircleMls::open(path.to_str().unwrap()).unwrap();
    assert_eq!(a.pending_record(CIRCLE).unwrap(), Some(c.clone()), "exact bytes survive");
    net.nodes = vec![a, b];
    assert!(net.append(0, &c));
    assert!(matches!(&net.sync(0)[..], [ReceiveOutcome::OwnEcho { epoch: 2, .. }]));
    assert!(matches!(&net.sync(1)[..], [ReceiveOutcome::PeerCommit { epoch: 2, .. }]));
    net.send(1, "after crash");
    net.sync_all();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn closure_drains_then_erases() {
    let (mut net, _) = Net::form(2);
    net.send(0, "last");
    net.nodes[1].mark_closed(CIRCLE, 1).unwrap();
    let id = net.fresh_id();
    assert!(matches!(net.nodes[1].prepare_application(CIRCLE, 0, &id, b"x".to_vec(), None), Err(CircleMlsError::NotPermitted(_))));
    assert!(matches!(net.nodes[1].erase(CIRCLE, false), Err(CircleMlsError::NotPermitted(_))), "not drained");
    assert!(matches!(&net.sync(1)[..], [ReceiveOutcome::Application { .. }]));
    net.nodes[1].erase(CIRCLE, false).unwrap();
    assert_eq!(net.nodes[1].status(CIRCLE).unwrap().phase, Phase::Erased);
    assert!(net.nodes[1].readiness_exporter(FORMATION, vec![]).is_err());
    assert_eq!(net.nodes[1].events(CIRCLE).unwrap().len(), 1, "app events kept");
}

#[test]
fn leave_intent_suspends_sends_and_survives_closure() {
    let (mut net, _) = Net::form(2);
    net.send(0, "before");
    net.sync_all();
    let id = net.fresh_id();
    let pending = net.nodes[1].prepare_application(CIRCLE, 1, &id, b"in flight".to_vec(), None).unwrap();
    net.nodes[1].begin_leave(CIRCLE).unwrap();
    net.nodes[1].begin_leave(CIRCLE).unwrap();
    assert!(net.nodes[1].status(CIRCLE).unwrap().leaving);
    assert!(!net.nodes[0].status(CIRCLE).unwrap().leaving);
    let id2 = net.fresh_id();
    assert!(matches!(net.nodes[1].prepare_self_update(CIRCLE, 1, &id2), Err(CircleMlsError::NotPermitted(_))));
    // The in-flight record still resolves through the log.
    assert!(net.append(1, &pending));
    assert!(matches!(&net.sync(1)[..], [ReceiveOutcome::OwnEcho { .. }]));
    net.nodes[1].mark_closed(CIRCLE, 2).unwrap();
    net.nodes[1].erase(CIRCLE, false).unwrap();
    assert!(matches!(net.nodes[1].begin_leave(CIRCLE), Err(CircleMlsError::NotPermitted(_))));
}

#[test]
fn retention_gap_blocks_sticky_at_the_durable_cursor() {
    let (mut net, _) = Net::form(2);
    net.send(0, "one");
    net.send(0, "two");
    assert!(matches!(net.nodes[1].mark_gap(CIRCLE, 1), Err(CircleMlsError::InvalidInput(_))), "no gap at floor 1");
    net.nodes[1].mark_gap(CIRCLE, 3).unwrap();
    let st = net.nodes[1].status(CIRCLE).unwrap();
    assert_eq!(st.cursor, 0);
    assert!(st.blocked.unwrap().starts_with("retention_gap: sequences 1..2"));
    let entry = net.log[0].clone();
    assert!(matches!(net.nodes[1].receive(CIRCLE, entry), Err(CircleMlsError::NotPermitted(_))), "no skip, no resume");
    let id = net.fresh_id();
    assert!(matches!(net.nodes[1].prepare_application(CIRCLE, 0, &id, b"x".to_vec(), None), Err(CircleMlsError::NotPermitted(_))));
    net.nodes[1].erase(CIRCLE, true).unwrap();
}

#[test]
fn group_id_is_the_formation_id_and_the_aad_binds_the_pinned_circle_id() {
    let (mut net, results) = Net::form(2);
    // The verified GroupContext carries the raw FormationID as group_id, and
    // not the CircleID (CDA-E04, CP-MLS-001 §2).
    let formation = circlepost_mls::profile::identifier(FORMATION).unwrap();
    let circle = circlepost_mls::profile::identifier(CIRCLE).unwrap();
    let context = &results[0].group_context;
    assert!(context.windows(16).any(|w| w == formation));
    assert!(!context.windows(16).any(|w| w == circle));
    // An honest record binds the pinned CircleID and verifies.
    let r = net.send(0, "bound");
    let expected = log_aad(ORIGIN, CIRCLE, &net.ids[0], &r.message_id, 0).unwrap();
    assert!(r.bytes.windows(expected.len()).any(|w| w == expected.as_slice()), "authenticated_data is visible in the record");
    net.sync_all();
}

#[test]
fn split_view_circle_ids_fail_the_aad_check() {
    // A provider that hands the two members different CircleIDs for one
    // formation: the first message of the other member is rejected.
    let nodes: Vec<CircleMls> = (0..2).map(|_| CircleMls::open_in_memory().unwrap()).collect();
    let ids: Vec<String> = (1..=2).map(member_id).collect();
    let keys: Vec<Vec<u8>> = nodes.iter().zip(&ids).map(|(db, id)| db.begin_formation(FORMATION, id, ORIGIN).unwrap()).collect();
    let roster: Vec<RosterEntry> = ids.iter().zip(&keys).map(|(m, k)| RosterEntry { member_id: m.clone(), signature_key: k.clone() }).collect();
    let t = now();
    let kp = nodes[1].create_key_package(FORMATION, t - 60, t + 3600).unwrap();
    let welcome = nodes[0].create_group(FORMATION, roster.clone(), vec![kp]).unwrap().welcome.unwrap();
    nodes[1].join_group(FORMATION, roster, welcome).unwrap();
    let other = encode_b64url(&[0x77; 16]);
    nodes[0].pin_circle_id(FORMATION, CIRCLE).unwrap();
    nodes[1].pin_circle_id(FORMATION, &other).unwrap();
    let r = nodes[0].prepare_application(CIRCLE, 0, &msg_id(1), b"hi".to_vec(), None).unwrap();
    let entry = LogEntry { sequence: 1, sender_member_id: ids[0].clone(), message_id: r.message_id, payload: r.bytes };
    assert!(matches!(nodes[1].receive(&other, entry), Ok(ReceiveOutcome::Blocked { reason: BlockReason::AadMismatch, .. })));
    assert_eq!(nodes[1].status(&other).unwrap().cursor, 0);
}

#[test]
fn ordinary_operations_need_the_pinned_circle_id() {
    let a = CircleMls::open_in_memory().unwrap();
    a.begin_formation(FORMATION, &member_id(1), ORIGIN).unwrap();
    // Unpinned: the membership has no ordinary address, the FormationID is
    // never one.
    assert!(matches!(a.status(CIRCLE), Err(CircleMlsError::UnknownCircle)));
    assert!(matches!(a.status(FORMATION), Err(CircleMlsError::UnknownCircle)));
    assert!(matches!(a.prepare_application(FORMATION, 0, &msg_id(1), b"x".to_vec(), None), Err(CircleMlsError::UnknownCircle)));
    assert!(a.pin_circle_id(FORMATION, "not-an-id").is_err());
    a.pin_circle_id(FORMATION, CIRCLE).unwrap();
    a.pin_circle_id(FORMATION, CIRCLE).unwrap();
    assert_eq!(a.status(CIRCLE).unwrap().phase, Phase::Forming);
    // One CircleID addresses exactly one local membership.
    let other_formation = encode_b64url(&[0x55; 16]);
    a.begin_formation(&other_formation, &member_id(1), ORIGIN).unwrap();
    assert!(matches!(a.pin_circle_id(&other_formation, CIRCLE), Err(CircleMlsError::NotPermitted(_))));
    // A different CircleID for a pinned membership is a sticky conflict.
    a.pin_circle_id(FORMATION, &encode_b64url(&[0x66; 16])).unwrap();
    let st = a.status(CIRCLE).unwrap();
    assert!(st.blocked.unwrap().starts_with("circle_conflict"));
    assert!(matches!(a.status(&encode_b64url(&[0x66; 16])), Err(CircleMlsError::UnknownCircle)), "first pin wins");
}

#[test]
fn databases_of_an_earlier_edition_are_refused() {
    let dir = std::env::temp_dir().join(format!("circle-mls-edition-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("old.sqlite");
    let _ = std::fs::remove_file(&path);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE circle (circle_id TEXT PRIMARY KEY) STRICT;").unwrap();
    }
    assert!(matches!(CircleMls::open(path.to_str().unwrap()), Err(CircleMlsError::Storage(m)) if m.contains("draft.23")));
    // A draft.22 database (schema version 2) is refused as well.
    let d22 = dir.join("d22.sqlite");
    let _ = std::fs::remove_file(&d22);
    {
        let conn = rusqlite::Connection::open(&d22).unwrap();
        conn.execute_batch("CREATE TABLE circle (circle_id TEXT PRIMARY KEY) STRICT; PRAGMA user_version = 2;").unwrap();
    }
    assert!(matches!(CircleMls::open(d22.to_str().unwrap()), Err(CircleMlsError::Storage(m)) if m.contains("version 2")));
    // A fresh database opens, and reopens.
    let fresh = dir.join("new.sqlite");
    let _ = std::fs::remove_file(&fresh);
    drop(CircleMls::open(fresh.to_str().unwrap()).unwrap());
    drop(CircleMls::open(fresh.to_str().unwrap()).unwrap());
    assert_eq!(circlepost_mls::profile::circlepost_edition(), "0.1.0-draft.23");
    std::fs::remove_dir_all(&dir).ok();
}
