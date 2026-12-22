//! The session machine (SDK-D18 §2) against a fake engine and explicit
//! Delivery Service answers. The cases follow the rules of the Swift
//! `CircleSession`: Pull is authoritative, prepared records are immutable,
//! a leave intent suspends sends, a retention gap blocks.

mod common;

use circlepost_core::encoding::{base64url, DeliveryOrigin, Id16};
use circlepost_core::engine::{EngineStatus, LogEntry, PreparedRecord, Result as EngineResult, SessionEngine, Settled};
use circlepost_core::http::{HttpRequest, HttpResponse, TransportFailure};
use circlepost_core::rng::CountingRng;
use circlepost_core::session::{Command, Completion, Keys, LeaveOutcome, SendOutcome, Session, SessionError, Step};
use circlepost_core::{AuthorizationSigner, CirclePostClient, Credential, Ed25519AuthorizationKey, RequestId};
use common::*;
use sha2::{Digest, Sha256};

const NOW: u64 = 1_796_040_000;
const ME: &str = "EBESExQVFhcYGRobHB0eHw";
const PEER: &str = "ICEiIyQlJicoKSorLC0uLw";
const CIRCLE: &str = "AAECAwQFBgcICQoLDA0ODw";

#[derive(Default)]
struct Fake {
    cursor: u64,
    closed: bool,
    final_head: Option<u64>,
    blocked: Option<String>,
    pending: Option<PreparedRecord>,
    leaving: bool,
    integrated: Vec<LogEntry>,
    receipts: Vec<(String, u64)>,
    settled: Vec<(String, Settled)>,
}

impl SessionEngine for Fake {
    fn status(&mut self) -> EngineResult<EngineStatus> {
        Ok(EngineStatus {
            closed: self.closed,
            cursor: self.cursor,
            final_head: self.final_head,
            blocked: self.blocked.clone(),
            pending: self.pending.clone(),
            leaving: self.leaving,
        })
    }
    fn receive(&mut self, entry: LogEntry) -> EngineResult<Option<String>> {
        if entry.sequence != self.cursor + 1 {
            panic!("out of order: {} after {}", entry.sequence, self.cursor);
        }
        if entry.payload == b"BAD" {
            self.blocked = Some("invalid_record: test".into());
            return Ok(self.blocked.clone());
        }
        if let Some(p) = &self.pending {
            // The own echo, or the peer record that took the slot.
            if p.message_id == entry.message_id || p.at_head + 1 == entry.sequence {
                let own = p.message_id == entry.message_id;
                self.settled.push((p.message_id.clone(), if own { Settled::Accepted { sequence: entry.sequence } } else { Settled::NotAccepted }));
                self.pending = None;
            }
        }
        self.cursor = entry.sequence;
        self.integrated.push(entry);
        Ok(None)
    }
    fn mark_gap(&mut self, retention_floor: u64) -> EngineResult<()> {
        self.blocked = Some(format!("retention_gap: floor {retention_floor}"));
        Ok(())
    }
    fn mark_closed(&mut self, final_head: u64) -> EngineResult<()> {
        self.closed = true;
        self.final_head = Some(final_head);
        Ok(())
    }
    fn prepare_application(&mut self, at_head: u64, message_id: &str, plaintext: &[u8], _: Option<&str>) -> EngineResult<PreparedRecord> {
        let r = PreparedRecord { message_id: message_id.into(), at_head, bytes: plaintext.to_vec(), cancelled: false };
        self.pending = Some(r.clone());
        Ok(r)
    }
    fn prepare_self_update(&mut self, at_head: u64, message_id: &str) -> EngineResult<PreparedRecord> {
        self.prepare_application(at_head, message_id, b"commit", None)
    }
    fn pending_record(&mut self) -> EngineResult<Option<PreparedRecord>> {
        Ok(self.pending.clone())
    }
    fn settled(&mut self, message_id: &str) -> EngineResult<Option<Settled>> {
        Ok(self.settled.iter().find(|(id, _)| id == message_id).map(|(_, s)| *s))
    }
    fn record_receipt(&mut self, message_id: &str, sequence: u64, _: &[u8; 32]) -> EngineResult<()> {
        self.receipts.push((message_id.into(), sequence));
        Ok(())
    }
    fn release_expired(&mut self, message_id: &str) -> EngineResult<bool> {
        assert_eq!(self.pending.as_ref().map(|p| p.message_id.as_str()), Some(message_id));
        if !self.receipts.is_empty() {
            return Ok(false);
        }
        self.pending = None;
        self.settled.push((message_id.into(), Settled::NotAccepted));
        Ok(true)
    }
    fn begin_leave(&mut self) -> EngineResult<()> {
        self.leaving = true;
        Ok(())
    }
}

struct Harness {
    session: Session,
    engine: Fake,
    key: Ed25519AuthorizationKey,
    next: Ed25519AuthorizationKey,
    rng: CountingRng,
    sent: Vec<HttpRequest>,
}

impl Harness {
    fn new() -> Self {
        let client = CirclePostClient::new(DeliveryOrigin::parse("https://delivery.example").unwrap());
        Self {
            session: Session::new(client, Id16::parse(CIRCLE).unwrap()),
            engine: Fake::default(),
            key: Ed25519AuthorizationKey::generate(&mut CountingRng::starting_at(7)),
            next: Ed25519AuthorizationKey::generate(&mut CountingRng::starting_at(100)),
            rng: CountingRng::default(),
            sent: vec![],
        }
    }

    /// Runs a command; `answer` gives the response to each request in turn.
    fn run(
        &mut self,
        command: Command,
        mut answer: impl FnMut(&HttpRequest, &Fake) -> Result<HttpResponse, TransportFailure>,
    ) -> Result<Completion, SessionError> {
        let member = Id16::parse(ME).unwrap();
        let keys = Keys {
            current: Credential { member_id: member, signer: &self.key },
            next: Some(Credential { member_id: member, signer: &self.next }),
        };
        let mut step = self.session.start(command, &mut self.engine, keys, NOW, &mut self.rng)?;
        loop {
            match step {
                Step::Done(c) => return Ok(c),
                Step::Ignored => panic!("ignored"),
                Step::Send { id, request } => {
                    let response = answer(&request, &self.engine);
                    self.sent.push(request);
                    step = self.session.on_response(id, response, &mut self.engine, keys, NOW, &mut self.rng)?;
                }
            }
        }
    }
}

fn mid(n: u8) -> String {
    format!("m1.{NOW}.{}", Id16::from_bytes([n; 16]).text())
}

fn message(seq: u64, sender: &str, message_id: &str, payload: &[u8]) -> String {
    format!(
        r#"{{"messageID":"{message_id}","senderMemberID":"{sender}","sequence":"{seq}","storedAt":"2026-11-30T12:00:00Z","payload":"{}"}}"#,
        base64url::encode(payload)
    )
}

/// A page with `messages` after `after`; nextCursor is the last sequence.
fn page_after(after: u64, messages: &[String], head: u64, has_more: bool, closed: bool) -> HttpResponse {
    let next = after + messages.len() as u64;
    let closed_at = if closed { r#","closedAt":1796040300"# } else { "" };
    json(
        200,
        format!(
            r#"{{"messages":[{}],"nextCursor":"{next}","headAtRead":"{head}","retentionFloorAtRead":"1","hasMore":{has_more},"stateAtRead":"{}"{closed_at}}}"#,
            messages.join(","),
            if closed { "closed" } else { "active" }
        ),
    )
}

fn receipt(sequence: u64, payload: &[u8], message_id: &str) -> HttpResponse {
    let digest = base64url::encode(&Sha256::digest(payload));
    json(
        201,
        format!(
            r#"{{"messageID":"{message_id}","sequence":"{sequence}","payloadDigest":{{"algorithm":"sha-256","value":"{digest}"}},"storedAt":"2026-11-30T12:00:00Z"}}"#
        ),
    )
}

fn after_of(request: &HttpRequest) -> u64 {
    let uri = &request.target_uri;
    uri.split("after=").nth(1).map(|s| s.split('&').next().unwrap().parse().unwrap()).unwrap_or(0)
}

fn is_fetch(r: &HttpRequest) -> bool {
    r.method == "GET" && r.target_uri.contains("/messages")
}

fn append_message_id(r: &HttpRequest) -> String {
    r.header("CirclePost-Message-ID").unwrap().to_string()
}

#[test]
fn pull_integrates_every_page_up_to_the_head() {
    let mut h = Harness::new();
    let done = h
        .run(Command::Pull, |r, _| {
            assert!(is_fetch(r));
            Ok(match after_of(r) {
                0 => page_after(0, &[message(1, PEER, &mid(1), b"a"), message(2, PEER, &mid(2), b"b")], 3, true, false),
                2 => page_after(2, &[message(3, PEER, &mid(3), b"c")], 3, false, false),
                other => panic!("after={other}"),
            })
        })
        .unwrap();
    assert_eq!(
        done,
        Completion::Pulled(circlepost_core::session::PullResult { integrated: 3, cursor: 3, head_at_read: 3, blocked: None, closed_at: None })
    );
    assert_eq!(h.engine.integrated.len(), 3);
}

#[test]
fn a_bad_record_blocks_and_stops_the_pull() {
    let mut h = Harness::new();
    let done = h.run(Command::Pull, |_, _| Ok(page_after(0, &[message(1, PEER, &mid(1), b"BAD"), message(2, PEER, &mid(2), b"b")], 2, false, false))).unwrap();
    let Completion::Pulled(p) = done else { panic!() };
    assert_eq!((p.integrated, p.cursor), (0, 0));
    assert_eq!(p.blocked.as_deref(), Some("invalid_record: test"));
    // A blocked engine sends nothing more.
    assert!(matches!(h.run(Command::Send { plaintext: b"x".to_vec(), intent_ref: None }, |_, _| panic!("no request")), Err(SessionError::Blocked(_))));
}

#[test]
fn an_expired_cursor_beyond_the_next_sequence_is_a_retention_gap() {
    let mut h = Harness::new();
    let done = h
        .run(Command::Pull, |_, _| {
            Ok(problem(410, "circlepost.cursor_expired", r#","requestedCursor":"0","retentionFloor":"21","head":"47""#, &[]))
        })
        .unwrap();
    let Completion::Pulled(p) = done else { panic!() };
    assert_eq!(p.blocked.as_deref(), Some("retention_gap: floor 21"));
    assert_eq!(h.sent.len(), 1);
}

#[test]
fn a_closed_log_closes_the_engine_and_a_drained_circle_is_not_fetched_again() {
    let mut h = Harness::new();
    let done = h.run(Command::Pull, |_, _| Ok(page_after(0, &[message(1, PEER, &mid(1), b"a")], 1, false, true))).unwrap();
    let Completion::Pulled(p) = done else { panic!() };
    assert_eq!(p.closed_at, Some(1_796_040_300));
    assert_eq!((h.engine.closed, h.engine.final_head), (true, Some(1)));
    let again = h.run(Command::Pull, |_, _| panic!("no fetch after the final head")).unwrap();
    assert!(matches!(again, Completion::Pulled(p) if p.cursor == 1 && p.head_at_read == 1));
    assert!(matches!(
        h.run(Command::Send { plaintext: b"x".to_vec(), intent_ref: None }, |_, _| panic!()),
        Err(SessionError::Closed { final_head: Some(1) })
    ));
}

#[test]
fn send_is_final_only_with_the_integrated_own_echo() {
    let mut h = Harness::new();
    let mut own = String::new();
    let mut fetches = 0;
    let done = h
        .run(Command::Send { plaintext: b"hello".to_vec(), intent_ref: None }, |r, engine| {
            if is_fetch(r) {
                fetches += 1;
                return Ok(if fetches == 1 {
                    page_after(0, &[], 0, false, false)
                } else {
                    page_after(0, &[message(1, ME, &engine.pending.as_ref().unwrap().message_id, b"hello")], 1, false, false)
                });
            }
            own = append_message_id(r);
            Ok(receipt(1, b"hello", &own))
        })
        .unwrap();
    assert_eq!(done, Completion::Sent(SendOutcome::Accepted { message_id: own.clone(), sequence: 1 }));
    assert_eq!(h.engine.receipts, vec![(own, 1)]);
    assert!(h.engine.pending.is_none());
}

#[test]
fn a_stored_record_without_its_echo_stays_pending() {
    let mut h = Harness::new();
    let done = h
        .run(Command::Send { plaintext: b"hello".to_vec(), intent_ref: None }, |r, _| {
            Ok(if is_fetch(r) { page_after(0, &[], 0, false, false) } else { receipt(1, b"hello", &append_message_id(r)) })
        })
        .unwrap();
    assert!(matches!(done, Completion::Sent(SendOutcome::Pending { reason, .. }) if reason == "own echo not yet integrated"));
}

#[test]
fn a_changed_head_resolves_through_pull_as_not_accepted() {
    let mut h = Harness::new();
    let mut fetches = 0;
    let done = h
        .run(Command::Send { plaintext: b"hello".to_vec(), intent_ref: None }, |r, _| {
            if is_fetch(r) {
                fetches += 1;
                return Ok(if fetches == 1 {
                    page_after(0, &[], 0, false, false)
                } else {
                    page_after(0, &[message(1, PEER, &mid(9), b"winner")], 1, false, false)
                });
            }
            Ok(problem(409, "circlepost.head_changed", "", &[]))
        })
        .unwrap();
    assert!(matches!(done, Completion::Sent(SendOutcome::NotAccepted { .. })), "{done:?}");
    assert!(h.engine.pending.is_none());
}

#[test]
fn unavailable_keeps_the_record_and_resume_sends_the_same_bytes() {
    let mut h = Harness::new();
    let done = h
        .run(Command::Send { plaintext: b"hello".to_vec(), intent_ref: None }, |r, _| {
            Ok(if is_fetch(r) {
                page_after(0, &[], 0, false, false)
            } else {
                problem(503, "circlepost.delivery_service_unavailable", "", &[("Retry-After", "30")])
            })
        })
        .unwrap();
    let Completion::Sent(SendOutcome::Pending { message_id, retry_after, .. }) = done else { panic!("{done:?}") };
    assert_eq!(retry_after, Some(30));

    // A new send is refused while the record is pending.
    assert_eq!(
        h.run(Command::Send { plaintext: b"other".to_vec(), intent_ref: None }, |_, _| panic!()),
        Err(SessionError::PendingRecord { message_id: message_id.clone() })
    );

    // Transport loss: still pending, same record.
    let done = h.run(Command::ResumePending, |_, _| Err(TransportFailure::Network("reset".into()))).unwrap();
    assert!(matches!(done, Completion::Sent(SendOutcome::Pending { .. })));

    let first = h.sent.iter().find(|r| !is_fetch(r)).unwrap().clone();
    let last = h.sent.last().unwrap().clone();
    assert_eq!(first.body, last.body);
    assert_eq!(append_message_id(&first), append_message_id(&last));
    assert_eq!(first.target_uri, last.target_uri);
    assert_ne!(first.header("Signature"), last.header("Signature"), "a fresh HTTP proof");
}

#[test]
fn a_definite_refusal_is_an_error() {
    let mut h = Harness::new();
    let err = h
        .run(Command::Send { plaintext: b"hello".to_vec(), intent_ref: None }, |r, _| {
            Ok(if is_fetch(r) { page_after(0, &[], 0, false, false) } else { problem(403, "circlepost.member_not_authorized", "", &[]) })
        })
        .unwrap_err();
    assert_eq!(err, SessionError::Refused { http_status: 403, code: "circlepost.member_not_authorized".into() });
}

#[test]
fn nothing_pending_sends_nothing() {
    let mut h = Harness::new();
    assert_eq!(h.run(Command::ResumePending, |_, _| panic!()).unwrap(), Completion::NothingPending);
}

#[test]
fn leave_is_durable_first_and_closes_at_the_final_head() {
    let mut h = Harness::new();
    let receipt = r#"{"circleID":"AAECAwQFBgcICQoLDA0ODw","memberID":"EBESExQVFhcYGRobHB0eHw","state":"closed","closedAt":1796040300,"finalHead":"0","departedAt":1796040300,"receiptExpiresAt":1796126700}"#;

    // An unknown outcome first: the intent stays.
    let done = h
        .run(Command::Leave, |r, _| Ok(if is_fetch(r) { page_after(0, &[], 0, false, false) } else { problem(429, "circlepost.rate_limited", "", &[("Retry-After", "5")]) }))
        .unwrap();
    assert_eq!(done, Completion::Leave(LeaveOutcome::Pending { reason: "circlepost.rate_limited".into(), retry_after: Some(5) }));
    assert!(h.engine.leaving);
    assert_eq!(h.run(Command::Send { plaintext: b"x".to_vec(), intent_ref: None }, |_, _| panic!()), Err(SessionError::Leaving));
    assert_eq!(h.run(Command::RotateKey { new_public_key: [0; 32] }, |_, _| panic!()), Err(SessionError::Leaving));

    // The retry gets the receipt; a failed pre-Leave pull does not stop it.
    let done = h
        .run(Command::Leave, |r, _| {
            Ok(if is_fetch(r) { problem(429, "circlepost.rate_limited", "", &[("Retry-After", "5")]) } else { json(200, receipt) })
        })
        .unwrap();
    assert!(matches!(done, Completion::Leave(LeaveOutcome::Left(r)) if r.final_head == 0));
    assert_eq!((h.engine.closed, h.engine.final_head), (true, Some(0)));
}

fn rotation(state: &str, old: &str, new: &str) -> HttpResponse {
    let confirmed = if state == "confirmed" { r#","confirmedAt":"2026-11-30T12:02:00Z""# } else { "" };
    json(
        200,
        format!(
            r#"{{"memberID":"{ME}","oldKeyID":"{old}","newKeyID":"{new}","state":"{state}","createdAt":"2026-11-30T12:00:00Z","expiresAt":"2026-11-30T13:00:00Z"{confirmed}}}"#
        ),
    )
}

#[test]
fn rotation_registers_with_the_old_key_and_confirms_with_the_new_one() {
    let mut h = Harness::new();
    let old = h.key.key_id().text();
    let new = h.next.key_id().text();
    let public = h.next.verifying_key().to_bytes();
    let (o, n) = (old.clone(), new.clone());
    let done = h
        .run(Command::RotateKey { new_public_key: public }, move |r, _| {
            Ok(if r.target_uri.ends_with("/confirm") {
                assert!(r.header("Signature-Input").unwrap().contains(&format!("keyid=\"{n}\"")));
                rotation("confirmed", &o, &n)
            } else {
                assert!(r.header("Signature-Input").unwrap().contains(&format!("keyid=\"{o}\"")));
                let body = String::from_utf8(r.body.clone().unwrap()).unwrap();
                assert_eq!(body, format!(r#"{{"algorithm":"ed25519","publicKey":"{}"}}"#, base64url::encode(&public)));
                rotation("pending", &o, &n)
            })
        })
        .unwrap();
    assert_eq!(done, Completion::Rotated { new_key_id: Id16::parse(&new).unwrap() });

    // An already confirmed earlier attempt: inactive old key, confirm replays.
    let (o, n) = (old.clone(), new.clone());
    let done = h
        .run(Command::RotateKey { new_public_key: public }, move |r, _| {
            Ok(if r.target_uri.ends_with("/confirm") { rotation("confirmed", &o, &n) } else { problem(403, "circlepost.authorization_key_inactive", "", &[]) })
        })
        .unwrap();
    assert!(matches!(done, Completion::Rotated { .. }));

    // Expired before confirmation.
    let (o, n) = (old, new.clone());
    let err = h
        .run(Command::RotateKey { new_public_key: public }, move |r, _| {
            Ok(if r.target_uri.ends_with("/confirm") {
                problem(410, "circlepost.authorization_key_rotation_expired", "", &[])
            } else {
                rotation("pending", &o, &n)
            })
        })
        .unwrap_err();
    assert_eq!(err, SessionError::RotationExpired { new_key_id: Id16::parse(&new).unwrap() });
}

#[test]
fn one_command_at_a_time_and_stale_answers_are_ignored() {
    let mut h = Harness::new();
    let member = Id16::parse(ME).unwrap();
    let keys = Keys { current: Credential { member_id: member, signer: &h.key }, next: None };
    let Step::Send { id, .. } = h.session.start(Command::Pull, &mut h.engine, keys, NOW, &mut h.rng).unwrap() else { panic!() };
    assert_eq!(h.session.start(Command::Pull, &mut h.engine, keys, NOW, &mut h.rng), Err(SessionError::Busy));
    let stale = RequestId(id.0 + 7);
    assert_eq!(h.session.on_response(stale, Ok(page_after(0, &[], 0, false, false)), &mut h.engine, keys, NOW, &mut h.rng), Ok(Step::Ignored));
    assert!(h.session.in_progress());
    let done = h.session.on_response(id, Ok(page_after(0, &[], 0, false, false)), &mut h.engine, keys, NOW, &mut h.rng).unwrap();
    assert!(matches!(done, Step::Done(Completion::Pulled(_))));
    assert_eq!(h.session.on_response(id, Ok(page_after(0, &[], 0, false, false)), &mut h.engine, keys, NOW, &mut h.rng), Ok(Step::Ignored));
}

fn expired() -> HttpResponse {
    problem(410, "circlepost.message_id_expired", "", &[])
}

/// A record prepared at head 0 whose issuedAt lies `age` seconds back.
fn pending(age: u64, cancelled: bool) -> PreparedRecord {
    let message_id = format!("m1.{}.{}", NOW - age, Id16::from_bytes([5; 16]).text());
    PreparedRecord { message_id, at_head: 0, bytes: b"hello".to_vec(), cancelled }
}

#[test]
fn an_expired_record_is_released_only_by_an_unchanged_active_head_read_afterwards() {
    let mut h = Harness::new();
    h.engine.pending = Some(pending(90_000, false));
    let id = h.engine.pending.as_ref().unwrap().message_id.clone();
    let done = h.run(Command::ResumePending, |r, _| Ok(if is_fetch(r) { page_after(0, &[], 0, false, false) } else { expired() })).unwrap();
    assert_eq!(done, Completion::Sent(SendOutcome::NotAccepted { message_id: id }));
    assert!(h.engine.pending.is_none());
    // The head was requested after the refusal.
    assert_eq!(h.sent.iter().map(is_fetch).collect::<Vec<_>>(), [false, true]);
}

#[test]
fn an_expired_record_stays_pending_without_the_full_evidence() {
    // The Pull after the refusal fails.
    let mut h = Harness::new();
    h.engine.pending = Some(pending(90_000, false));
    assert!(h.run(Command::ResumePending, |r, _| if is_fetch(r) { Err(TransportFailure::Network("reset".into())) } else { Ok(expired()) }).is_err());
    assert!(h.engine.pending.is_some());

    // A receipt is known.
    h.engine.receipts.push((h.engine.pending.as_ref().unwrap().message_id.clone(), 1));
    let done = h.run(Command::ResumePending, |r, _| Ok(if is_fetch(r) { page_after(0, &[], 0, false, false) } else { expired() })).unwrap();
    assert!(matches!(done, Completion::Sent(SendOutcome::Pending { reason, .. }) if reason == "circlepost.message_id_expired"));
    assert!(h.engine.pending.is_some());

    // The Circle is closed.
    let mut h = Harness::new();
    h.engine.pending = Some(pending(90_000, false));
    let closed = h.run(Command::ResumePending, |r, _| Ok(if is_fetch(r) { page_after(0, &[], 0, false, true) } else { expired() }));
    assert_eq!(closed, Err(SessionError::Closed { final_head: Some(0) }));
    assert!(h.engine.pending.is_some());
}

#[test]
fn beyond_the_predecessor_the_log_decides_an_expired_record() {
    for own in [false, true] {
        let mut h = Harness::new();
        h.engine.pending = Some(pending(90_000, false));
        let id = h.engine.pending.as_ref().unwrap().message_id.clone();
        let entry = if own { message(1, ME, &id, b"hello") } else { message(1, PEER, &mid(9), b"winner") };
        let done = h
            .run(Command::ResumePending, |r, _| Ok(if is_fetch(r) { page_after(0, std::slice::from_ref(&entry), 1, false, false) } else { expired() }))
            .unwrap();
        let expected =
            if own { SendOutcome::Accepted { message_id: id, sequence: 1 } } else { SendOutcome::NotAccepted { message_id: id } };
        assert_eq!(done, Completion::Sent(expected));
    }
}

#[test]
fn a_cancelled_record_is_retried_only_once_it_cannot_be_admitted() {
    let mut h = Harness::new();
    h.engine.pending = Some(pending(86_459, true));
    assert_eq!(h.run(Command::ResumePending, |_, _| panic!("too early")).unwrap(), Completion::NothingPending);
    h.engine.pending = Some(pending(86_460, true));
    let done = h.run(Command::ResumePending, |r, _| Ok(if is_fetch(r) { page_after(0, &[], 0, false, false) } else { expired() })).unwrap();
    assert!(matches!(done, Completion::Sent(SendOutcome::NotAccepted { .. })));
}

/// CP-MLS-001 §9: an accepted record is never reported as anything else,
/// whatever answer led to the Pull and whatever follows its echo.
#[test]
fn an_integrated_own_echo_is_always_reported_as_accepted() {
    for refusal in ["circlepost.head_changed", "circlepost.circle_closed"] {
        for then_bad in [false, true] {
            let mut h = Harness::new();
            h.engine.pending = Some(pending(10, false));
            let id = h.engine.pending.as_ref().unwrap().message_id.clone();
            let mut log = vec![message(1, ME, &id, b"hello")];
            if then_bad {
                log.push(message(2, PEER, &mid(9), b"BAD"));
            }
            let closed = refusal == "circlepost.circle_closed";
            let status = if closed { 410 } else { 409 };
            let done = h
                .run(Command::ResumePending, |r, _| {
                    Ok(if is_fetch(r) { page_after(0, &log, log.len() as u64, false, closed) } else { problem(status, refusal, "", &[]) })
                })
                .unwrap();
            assert_eq!(done, Completion::Sent(SendOutcome::Accepted { message_id: id, sequence: 1 }), "{refusal} {then_bad}");
            assert_eq!(h.engine.blocked.is_some(), then_bad);
        }
    }
}

/// Another session of this Member integrated the echo while the answer was
/// on its way: this session's own Pull finds nothing new.
#[test]
fn an_echo_integrated_elsewhere_is_not_taken_for_a_lost_record() {
    let mut h = Harness::new();
    let id = pending(90_000, false).message_id;
    h.engine.pending = Some(pending(90_000, false));
    let member = Id16::parse(ME).unwrap();
    let keys = Keys { current: Credential { member_id: member, signer: &h.key }, next: None };
    let Step::Send { id: request, .. } = h.session.start(Command::ResumePending, &mut h.engine, keys, NOW, &mut h.rng).unwrap() else { panic!() };
    h.engine.pending = None;
    h.engine.cursor = 1;
    h.engine.settled.push((id.clone(), Settled::Accepted { sequence: 1 }));
    let Step::Send { id: request, .. } = h.session.on_response(request, Ok(expired()), &mut h.engine, keys, NOW, &mut h.rng).unwrap() else { panic!() };
    let done = h.session.on_response(request, Ok(page_after(1, &[], 1, false, false)), &mut h.engine, keys, NOW, &mut h.rng).unwrap();
    assert_eq!(done, Step::Done(Completion::Sent(SendOutcome::Accepted { message_id: id, sequence: 1 })));
}
