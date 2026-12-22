//! `circlepost-core`'s session machine over the real engine (SDK-D18 §2):
//! two members of a formed Circle send and pull through a minimal in-test
//! Delivery Service that answers the signed requests the core prepares.
//! Local engine evidence only: not CirclePost conformance or interop.

use circlepost_core::encoding::{base64url, DeliveryOrigin, Id16};
use circlepost_core::http::{HttpRequest, HttpResponse};
use circlepost_core::rng::CountingRng;
use circlepost_core::session::{Command, Completion, Keys, SendOutcome, Session, SessionError, Step};
use circlepost_core::{CirclePostClient, Credential, Ed25519AuthorizationKey};
use circlepost_mls::profile::encode_b64url;
use circlepost_mls::session_engine::SessionEngine;
use circlepost_mls::*;
use sha2::{Digest, Sha256};

const ORIGIN: &str = "https://delivery.example";
const CIRCLE: &str = "AAECAwQFBgcICQoLDA0ODw";
const FORMATION: &str = "v9ka8LHbOyB33Xld05-LcQ";

fn member_id(i: u8) -> String {
    encode_b64url(&[i; 16])
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

fn form() -> Vec<CircleMls> {
    let nodes: Vec<CircleMls> = (0..2).map(|_| CircleMls::open_in_memory().unwrap()).collect();
    let ids: Vec<String> = (1..=2).map(member_id).collect();
    let keys: Vec<Vec<u8>> = nodes.iter().zip(&ids).map(|(db, id)| db.begin_formation(FORMATION, id, ORIGIN).unwrap()).collect();
    let roster: Vec<RosterEntry> = ids.iter().zip(&keys).map(|(m, k)| RosterEntry { member_id: m.clone(), signature_key: k.clone() }).collect();
    let t = now();
    let kp = nodes[1].create_key_package(FORMATION, t - 60, t + 3600).unwrap();
    let created = nodes[0].create_group(FORMATION, roster.clone(), vec![kp]).unwrap();
    nodes[1].join_group(FORMATION, roster, created.welcome.unwrap()).unwrap();
    for db in &nodes {
        db.pin_circle_id(FORMATION, CIRCLE).unwrap();
    }
    nodes
}

/// The log and the two answers the session needs: Fetch and Append.
#[derive(Default)]
struct Delivery {
    log: Vec<(String, String, Vec<u8>)>,
    /// Records appended by someone else just before the next Append arrives.
    race: Option<(String, String, Vec<u8>)>,
}

fn json(status: u16, media: &str, body: String) -> HttpResponse {
    HttpResponse::new(
        status,
        [("Cache-Control".to_string(), "no-store".to_string()), ("Content-Type".to_string(), media.to_string())],
        body.into_bytes(),
    )
}

impl Delivery {
    fn answer(&mut self, r: &HttpRequest) -> HttpResponse {
        let query = r.target_uri.split_once('?').map(|(_, q)| q).unwrap_or("");
        let value = |key: &str| query.split('&').find_map(|kv| kv.strip_prefix(key)).map(|v| v.parse::<u64>().unwrap());
        if r.method == "GET" {
            let after = value("after=").unwrap();
            let messages: Vec<String> = self
                .log
                .iter()
                .enumerate()
                .skip(after as usize)
                .map(|(i, (sender, id, payload))| {
                    format!(
                        r#"{{"messageID":"{id}","senderMemberID":"{sender}","sequence":"{}","storedAt":"2026-11-30T12:00:00Z","payload":"{}"}}"#,
                        i + 1,
                        base64url::encode(payload)
                    )
                })
                .collect();
            let head = self.log.len();
            return json(
                200,
                "application/json",
                format!(
                    r#"{{"messages":[{}],"nextCursor":"{head}","headAtRead":"{head}","retentionFloorAtRead":"1","hasMore":false,"stateAtRead":"active"}}"#,
                    messages.join(",")
                ),
            );
        }
        if let Some(entry) = self.race.take() {
            self.log.push(entry);
        }
        let at_head = value("atHead=").unwrap();
        let id = r.header("CirclePost-Message-ID").unwrap().to_string();
        if at_head != self.log.len() as u64 {
            return json(
                409,
                "application/problem+json",
                r#"{"type":"about:blank","title":"t","status":409,"code":"circlepost.head_changed"}"#.to_string(),
            );
        }
        let payload = r.body.clone().unwrap();
        let digest = base64url::encode(&Sha256::digest(&payload));
        let sender = r.header("CirclePost-Member-ID").unwrap().to_string();
        self.log.push((sender, id.clone(), payload));
        json(
            201,
            "application/json",
            format!(
                r#"{{"messageID":"{id}","sequence":"{}","payloadDigest":{{"algorithm":"sha-256","value":"{digest}"}},"storedAt":"2026-11-30T12:00:00Z"}}"#,
                self.log.len()
            ),
        )
    }
}

struct Member {
    db: CircleMls,
    session: Session,
    member: Id16,
    key: Ed25519AuthorizationKey,
    rng: CountingRng,
}

impl Member {
    fn run(&mut self, command: Command, delivery: &mut Delivery) -> std::result::Result<Completion, SessionError> {
        let keys = Keys { current: Credential { member_id: self.member, signer: &self.key }, next: None };
        let mut engine = SessionEngine::new(&self.db, CIRCLE);
        let t = now();
        let mut step = self.session.start(command, &mut engine, keys, t, &mut self.rng)?;
        loop {
            match step {
                Step::Done(c) => return Ok(c),
                Step::Ignored => panic!("ignored"),
                Step::Send { id, request } => {
                    let response = delivery.answer(&request);
                    step = self.session.on_response(id, Ok(response), &mut engine, keys, t, &mut self.rng)?;
                }
            }
        }
    }
}

fn members() -> Vec<Member> {
    form()
        .into_iter()
        .enumerate()
        .map(|(i, db)| Member {
            db,
            session: Session::new(CirclePostClient::new(DeliveryOrigin::parse(ORIGIN).unwrap()), Id16::parse(CIRCLE).unwrap()),
            member: Id16::parse(&member_id(i as u8 + 1)).unwrap(),
            key: Ed25519AuthorizationKey::generate(&mut CountingRng::starting_at(10 + i as u8)),
            rng: CountingRng::starting_at(50 * (i as u8 + 1)),
        })
        .collect()
}

#[test]
fn send_is_accepted_on_the_own_echo_and_the_peer_pulls_it() {
    let mut m = members();
    let mut delivery = Delivery::default();
    let sent = m[0].run(Command::Send { plaintext: b"hello".to_vec(), intent_ref: Some("i1".into()) }, &mut delivery).unwrap();
    let Completion::Sent(SendOutcome::Accepted { sequence, .. }) = sent else { panic!("{sent:?}") };
    assert_eq!(sequence, 1);
    assert!(m[0].db.status(CIRCLE).unwrap().pending.is_none());

    let pulled = m[1].run(Command::Pull, &mut delivery).unwrap();
    assert!(matches!(pulled, Completion::Pulled(p) if p.integrated == 1 && p.cursor == 1 && p.blocked.is_none()));
    let events = m[1].db.events(CIRCLE).unwrap();
    assert_eq!((events[0].kind, events[0].plaintext.as_deref()), (EventKind::Application, Some(&b"hello"[..])));

    // The reply goes the other way; both end at the same head.
    let reply = m[1].run(Command::Send { plaintext: b"reply".to_vec(), intent_ref: None }, &mut delivery).unwrap();
    assert!(matches!(reply, Completion::Sent(SendOutcome::Accepted { sequence: 2, .. })));
    m[0].run(Command::Pull, &mut delivery).unwrap();
    assert_eq!(m[0].db.status(CIRCLE).unwrap().cursor, 2);
}

#[test]
fn a_lost_race_is_resolved_by_pull_as_not_accepted() {
    let mut m = members();
    let mut delivery = Delivery::default();
    // Member 1 prepares its record at head 0; it reaches the log first.
    let winner = m[0].db.prepare_application(CIRCLE, 0, &format!("m1.{}.{}", now(), member_id(9)), b"first".to_vec(), None).unwrap();
    delivery.race = Some((member_id(1), winner.message_id.clone(), winner.bytes.clone()));

    let lost = m[1].run(Command::Send { plaintext: b"second".to_vec(), intent_ref: None }, &mut delivery).unwrap();
    assert!(matches!(lost, Completion::Sent(SendOutcome::NotAccepted { .. })), "{lost:?}");
    assert!(m[1].db.status(CIRCLE).unwrap().pending.is_none());
    assert_eq!(m[1].db.status(CIRCLE).unwrap().cursor, 1);

    // The winner's own echo resolves its record without sending again.
    let pulled = m[0].run(Command::Pull, &mut delivery).unwrap();
    assert!(matches!(pulled, Completion::Pulled(p) if p.integrated == 1));
    assert!(m[0].db.status(CIRCLE).unwrap().pending.is_none());
}

#[test]
fn a_released_attempt_frees_the_outbox_and_stays_settled() {
    let mut m = members();
    let mut delivery = Delivery::default();
    let id = |n| format!("m1.{}.{}", now() - 90_000, member_id(n));
    let digest = |bytes: &[u8]| Sha256::digest(bytes).to_vec();

    // A staged self-update that never reached the log: only its branch goes.
    let commit = m[0].db.prepare_self_update(CIRCLE, 0, &id(20)).unwrap();
    assert!(m[0].db.release_expired(CIRCLE, &commit.message_id).unwrap());
    let status = m[0].db.status(CIRCLE).unwrap();
    assert!(status.pending.is_none());
    assert_eq!(status.epoch, 1);
    let events = m[0].db.events(CIRCLE).unwrap();
    assert_eq!((events[0].kind, events[0].sequence), (EventKind::AttemptNotAccepted, 0));

    // An application record: its generation stays burned, the intent is kept.
    let lost = m[0].db.prepare_application(CIRCLE, 0, &id(21), b"lost".to_vec(), Some("i1".into())).unwrap();
    assert!(m[0].db.release_expired(CIRCLE, &lost.message_id).unwrap());
    assert_eq!(m[0].db.events(CIRCLE).unwrap()[1].intent_ref.as_deref(), Some("i1"));
    assert!(m[0].db.prepare_application(CIRCLE, 0, &lost.message_id, b"again".to_vec(), None).is_err(), "MessageID is spent");

    // Sending works again and the peer reads it, past the burned generation.
    let sent = m[0].run(Command::Send { plaintext: b"again".to_vec(), intent_ref: Some("i1".into()) }, &mut delivery).unwrap();
    assert!(matches!(sent, Completion::Sent(SendOutcome::Accepted { sequence: 1, .. })));
    assert!(matches!(m[1].run(Command::Pull, &mut delivery).unwrap(), Completion::Pulled(p) if p.integrated == 1 && p.blocked.is_none()));
    // And a self-update still stages and merges after the discarded one.
    assert!(matches!(m[0].run(Command::SelfUpdate, &mut delivery).unwrap(), Completion::Sent(SendOutcome::Accepted { sequence: 2, .. })));

    // A receipt that turns up later contradicts the release: sticky block.
    m[0].db.record_receipt(CIRCLE, &lost.message_id, 1, digest(&lost.bytes)).unwrap();
    assert!(m[0].db.status(CIRCLE).unwrap().blocked.unwrap().starts_with("receipt_conflict"));
}

#[test]
fn a_known_receipt_prevents_the_release() {
    let m = members();
    let r = m[0].db.prepare_application(CIRCLE, 0, &format!("m1.{}.{}", now(), member_id(22)), b"x".to_vec(), None).unwrap();
    m[0].db.record_receipt(CIRCLE, &r.message_id, 1, Sha256::digest(&r.bytes).to_vec()).unwrap();
    assert!(!m[0].db.release_expired(CIRCLE, &r.message_id).unwrap());
    assert!(m[0].db.status(CIRCLE).unwrap().pending.is_some());
}
