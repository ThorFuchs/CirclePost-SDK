//! The core session over the FFI surface (SDK-D21 §3, S16b-2): two members
//! of a formed Circle drive `CoreSession` the way a platform does, with a
//! foreign `AuthorizationSigner` and an in-test Delivery Service that
//! answers the signed requests. Local evidence only, not conformance.

#![allow(clippy::result_large_err)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use circlepost_core::encoding::base64url;
use circlepost_core::rng::CountingRng;
use circlepost_core::Ed25519AuthorizationKey;
use circlepost_ffi::*;
use circlepost_mls::profile::encode_b64url;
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

fn form() -> Vec<Arc<CircleMls>> {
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
    nodes.into_iter().map(Arc::new).collect()
}

/// A platform key: what Swift does over the Keychain.
struct PlatformKey {
    key: Ed25519AuthorizationKey,
    calls: AtomicUsize,
    refuse: bool,
}

impl AuthorizationSigner for PlatformKey {
    fn key_id(&self) -> String {
        circlepost_core::AuthorizationSigner::key_id(&self.key).text()
    }

    fn sign(&self, message: Vec<u8>) -> std::result::Result<Vec<u8>, SignerError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.refuse {
            return Err(SignerError::KeyStore { detail: "device locked".into() });
        }
        Ok(circlepost_core::AuthorizationSigner::sign(&self.key, &message).unwrap().to_vec())
    }
}

fn key(seed: u8, refuse: bool) -> Arc<PlatformKey> {
    Arc::new(PlatformKey { key: Ed25519AuthorizationKey::generate(&mut CountingRng::starting_at(seed)), calls: AtomicUsize::new(0), refuse })
}

#[derive(Default)]
struct Delivery {
    log: Vec<(String, String, Vec<u8>)>,
}

fn header<'a>(r: &'a CoreHttpRequest, name: &str) -> Option<&'a str> {
    r.headers.iter().find(|h| h.name.eq_ignore_ascii_case(name)).map(|h| h.value.as_str())
}

fn json(status: u16, media: &str, body: String) -> CoreHttpResult {
    let headers = [("Cache-Control", "no-store"), ("Content-Type", media)]
        .into_iter()
        .map(|(name, value)| CoreHttpHeader { name: name.into(), value: value.into() })
        .collect();
    CoreHttpResult::Response { response: CoreHttpResponse { status, headers, body: body.into_bytes() } }
}

impl Delivery {
    fn answer(&mut self, r: &CoreHttpRequest) -> CoreHttpResult {
        assert!(header(r, "Signature").is_some() && header(r, "Signature-Input").is_some(), "unsigned request");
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
        let at_head = value("atHead=").unwrap();
        let id = header(r, "CirclePost-Message-ID").unwrap().to_string();
        if at_head != self.log.len() as u64 {
            return json(
                409,
                "application/problem+json",
                r#"{"type":"about:blank","title":"t","status":409,"code":"circlepost.head_changed"}"#.to_string(),
            );
        }
        let payload = r.body.clone().unwrap();
        let digest = base64url::encode(&Sha256::digest(&payload));
        let sender = header(r, "CirclePost-Member-ID").unwrap().to_string();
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
    db: Arc<CircleMls>,
    session: Arc<CoreSession>,
    key: Arc<PlatformKey>,
}

impl Member {
    /// The platform driver's loop: send each request once, pass the answer.
    fn run(&self, command: SessionCommand, delivery: &mut Delivery) -> std::result::Result<SessionCompletion, SessionException> {
        let t = now();
        let mut step = self.session.start(command, self.key.clone(), None, t)?;
        loop {
            match step {
                SessionStep::Done { completion } => return Ok(completion),
                SessionStep::Ignored => panic!("ignored"),
                SessionStep::Send { id, request } => {
                    let answer = delivery.answer(&request);
                    step = self.session.on_response(id, answer, self.key.clone(), None, t)?;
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
            session: CoreSession::new(db.clone(), ORIGIN.into(), CIRCLE.into(), member_id(i as u8 + 1)).unwrap(),
            db,
            key: key(10 + i as u8, false),
        })
        .collect()
}

#[test]
fn members_send_and_pull_through_the_ffi_session() {
    let m = members();
    let mut delivery = Delivery::default();
    let sent = m[0].run(SessionCommand::Send { plaintext: b"hello".to_vec(), intent_ref: Some("i1".into()) }, &mut delivery).unwrap();
    assert!(matches!(sent, SessionCompletion::Sent { outcome: SessionSendOutcome::Accepted { sequence: 1, .. } }), "{sent:?}");
    assert!(m[0].key.calls.load(Ordering::SeqCst) >= 1, "the platform key signed");
    assert!(!m[0].session.in_progress());

    let pulled = m[1].run(SessionCommand::Pull, &mut delivery).unwrap();
    assert!(matches!(pulled, SessionCompletion::Pulled { integrated: 1, cursor: 1, blocked: None, .. }), "{pulled:?}");
    let events = m[1].db.events(CIRCLE).unwrap();
    assert_eq!((events[0].kind, events[0].plaintext.as_deref()), (EventKind::Application, Some(&b"hello"[..])));

    let reply = m[1].run(SessionCommand::Send { plaintext: b"reply".to_vec(), intent_ref: None }, &mut delivery).unwrap();
    assert!(matches!(reply, SessionCompletion::Sent { outcome: SessionSendOutcome::Accepted { sequence: 2, .. } }));
    m[0].run(SessionCommand::Pull, &mut delivery).unwrap();
    assert_eq!(m[0].db.status(CIRCLE).unwrap().cursor, 2);
}

#[test]
fn a_second_command_while_one_is_in_flight_is_busy_and_stale_answers_are_ignored() {
    let m = members();
    let mut delivery = Delivery::default();
    let step = m[0].session.start(SessionCommand::Pull, m[0].key.clone(), None, now()).unwrap();
    let SessionStep::Send { id, request } = step else { panic!("{step:?}") };
    assert!(m[0].session.in_progress());
    let busy = m[0].session.start(SessionCommand::Pull, m[0].key.clone(), None, now());
    assert_eq!(busy.unwrap_err(), SessionException::Busy);

    let stale = m[0].session.on_response(id + 1, delivery.answer(&request), m[0].key.clone(), None, now()).unwrap();
    assert_eq!(stale, SessionStep::Ignored);
    let done = m[0].session.on_response(id, delivery.answer(&request), m[0].key.clone(), None, now()).unwrap();
    assert!(matches!(done, SessionStep::Done { completion: SessionCompletion::Pulled { integrated: 0, .. } }), "{done:?}");
}

#[test]
fn a_refusing_key_store_surfaces_as_an_error_and_sends_nothing() {
    let m = members();
    let locked = key(10, true);
    let err = m[0].session.start(SessionCommand::Pull, locked.clone(), None, now()).unwrap_err();
    assert!(matches!(err, SessionException::CirclePost { .. } | SessionException::Engine { .. }), "{err:?}");
    assert!(err.to_string().contains("device locked"), "{err}");
    assert_eq!(locked.calls.load(Ordering::SeqCst), 1);
    assert!(!m[0].session.in_progress());
}

#[test]
fn malformed_inputs_are_refused_at_the_boundary() {
    let db = Arc::new(CircleMls::open_in_memory().unwrap());
    assert!(matches!(
        CoreSession::new(db.clone(), "http://delivery.example".into(), CIRCLE.into(), member_id(1)),
        Err(SessionException::InvalidInput { .. })
    ));
    assert!(matches!(CoreSession::new(db.clone(), ORIGIN.into(), "short".into(), member_id(1)), Err(SessionException::InvalidInput { .. })));
    let session = CoreSession::new(db, ORIGIN.into(), CIRCLE.into(), member_id(1)).unwrap();
    let rotate = session.start(SessionCommand::RotateKey { new_public_key: vec![0; 31] }, key(1, false), None, now());
    assert!(matches!(rotate, Err(SessionException::InvalidInput { .. })));
    // No Circle on this engine: refused before any request.
    assert!(session.start(SessionCommand::Pull, key(1, false), None, now()).is_err());
    assert!(!session.in_progress());
}
