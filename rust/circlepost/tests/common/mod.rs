//! Shared by the tests: a formation without a provider, and one CirclePost
//! provider in memory. Ports of the Kotlin `OfflineFormation` and
//! `FakeProvider`; no conformance run against a real provider.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use circlepost::core::encoding::{base64url, Id16};
use circlepost::core::rng::OsRng;
use circlepost::mls::{CircleMls, CircleMlsError, FormationStage, TransferDisposition};
use circlepost::{
    AuthorizationKey, BoxFuture, CircleEngine, CircleId, CirclePostClient, CircleSession, Clock, DeliveryOrigin, EventKind,
    FormationDeliveryDriver, HttpRequest, HttpResponse, MemberCredential, MemberId, SendOutcome, SystemClock, Transport, TransportFailure,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const FAKE_ORIGIN: &str = "https://delivery.example";
const STORED_AT: &str = "2026-12-10T10:00:00Z";

pub fn origin() -> DeliveryOrigin {
    DeliveryOrigin::parse(FAKE_ORIGIN).unwrap()
}

/// One member's device.
#[derive(Clone)]
pub struct Member {
    pub engine: CircleEngine,
    pub formation_id: String,
    pub credential: MemberCredential,
}

/// Pairs one member after another, then finalizes to the complete readiness
/// set by routing every envelope to the device that can open it. Index 0 is
/// the creator. The databases are `m<i>.sqlite` in `dir`.
pub fn form_offline(origin: &str, labels: &[&str], dir: &Path) -> Vec<Member> {
    // In the past: OpenMLS checks KeyPackage lifetimes against the system
    // clock, and every logical time must stay before now.
    let h = SystemClock.now() - 900;
    let open = |i: usize| CircleMls::open(dir.join(format!("m{i}.sqlite")).to_str().unwrap()).unwrap();
    let key = AuthorizationKey::generate();
    let creator = open(0);
    let invited = labels[1..].iter().map(|s| s.to_string()).collect();
    let created = creator.formation_create(origin.into(), labels[0].into(), invited, key.formation_key(), h).unwrap();
    let fid = created.formation_id.clone();
    let mut devices = vec![(creator, fid.clone(), key)];
    for (i, slot) in created.slots.iter().filter(|s| !s.own).enumerate() {
        let now = h + 10 * (i as u64 + 1);
        let key = AuthorizationKey::generate();
        let d = open(i + 1);
        let creator = &devices[0].0;
        let q1 = creator.formation_pairing_qr(fid.clone(), slot.slot_id.clone(), now).unwrap();
        let scan = d.formation_scan_invitation(q1, key.formation_key(), now).unwrap();
        let challenge = creator.formation_scan_response(fid.clone(), scan.response_qr, now).unwrap();
        let response = d.formation_receive(challenge.outbound[0].clone(), now + 1).unwrap();
        let confirm = creator.formation_receive(response.outbound[0].clone(), now + 2).unwrap();
        d.formation_receive(confirm.outbound[0].clone(), now + 3).unwrap();
        let own = scan.status.formation_id;
        let acceptance = d.formation_consent(own.clone(), now + 4).unwrap();
        let attestation = creator.formation_receive(acceptance.outbound[0].clone(), now + 5).unwrap();
        assert_eq!(d.formation_receive(attestation.outbound[0].clone(), now + 6).unwrap().status.stage, FormationStage::Bound);
        devices.push((d, own, key));
    }
    let f = h + 300;
    let mut queue: VecDeque<_> = devices[0].0.formation_finalize(fid, f).unwrap().outbound.into();
    let mut steps = 0;
    while let Some(envelope) = queue.pop_front() {
        steps += 1;
        assert!(steps < 2_000, "the formation makes no progress");
        let mut delivered = false;
        for (engine, _, _) in &devices {
            match engine.formation_receive(envelope.clone(), f + 60) {
                Ok(out) => {
                    assert_ne!(out.disposition, TransferDisposition::Conflict);
                    queue.extend(out.outbound);
                }
                Err(CircleMlsError::InvalidInput(m)) if m.contains("no local formation key") => continue,
                Err(CircleMlsError::NotPermitted(m)) if m.contains("deferred") => queue.push_back(envelope.clone()),
                Err(e) => panic!("{e}"),
            }
            delivered = true;
            break;
        }
        assert!(delivered, "an envelope for no device");
    }
    let member = |(mls, formation_id, key): (CircleMls, String, AuthorizationKey)| {
        let status = mls.formation_status(formation_id.clone()).unwrap();
        assert_eq!(status.stage, FormationStage::ReadinessComplete);
        assert_eq!(status.circle_id, None);
        let credential = MemberCredential::new(MemberId::parse(&status.member_id).unwrap(), key);
        Member { engine: CircleEngine::new(mls), formation_id, credential }
    };
    devices.into_iter().map(member).collect()
}

struct Entry {
    id: String,
    sender: String,
    at_head: u64,
    payload: Vec<u8>,
}

struct Rotation {
    member: String,
    old: String,
    confirmed: bool,
}

struct Circle {
    commitment: Value,
    expires_at: Value,
    roster: Vec<String>,
    confirmed: BTreeSet<String>,
    log: Vec<Entry>,
    closed_at: Option<u64>,
    receipts: HashMap<String, Value>,
    floor: u64,
    rotations: BTreeMap<String, Rotation>,
    active_keys: HashMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub member: String,
    pub body: Vec<u8>,
}

#[derive(Default)]
pub struct FakeState {
    circles: HashMap<String, Circle>,
    formations: HashMap<String, String>,
    /// Answers given before any normal handling, in order.
    pub script: VecDeque<HttpResponse>,
    pub seen: Vec<Seen>,
    /// Number of fresh Appends answered with 503 before they are stored.
    pub hold_appends: usize,
}

/// Formation, a small log with exact replay and pages of two, Leave with
/// receipt replay, a retention floor and key rotation without expiry.
#[derive(Clone, Default)]
pub struct FakeProvider(Arc<Mutex<FakeState>>);

pub fn json_response(status: u16, body: Value) -> HttpResponse {
    response(status, "application/json", &[], body.to_string())
}

pub fn response(status: u16, media: &str, extra: &[(&str, &str)], body: impl Into<Vec<u8>>) -> HttpResponse {
    let headers = [("Cache-Control", "no-store"), ("Content-Type", media)];
    let headers = headers.iter().chain(extra).map(|(n, v)| (n.to_string(), v.to_string()));
    HttpResponse::new(status, headers.collect::<Vec<_>>(), body.into())
}

pub fn problem_with(status: u16, code: &str, extra: &[(&str, &str)], fields: Value) -> HttpResponse {
    let mut body = json!({"type": "about:blank", "title": "t", "status": status, "code": code});
    body.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
    response(status, "application/problem+json", extra, body.to_string())
}

pub fn problem(status: u16, code: &str) -> HttpResponse {
    let challenge = [("WWW-Authenticate", "CirclePost-Signature realm=\"circlepost-v1\"")];
    problem_with(status, code, if status == 401 { &challenge } else { &[] }, json!({}))
}

impl FakeProvider {
    pub fn state(&self) -> MutexGuard<'_, FakeState> {
        self.0.lock().unwrap()
    }

    /// Retention: every record before `floor` has expired.
    pub fn expire(&self, circle: CircleId, floor: u64) {
        self.state().circles.get_mut(&circle.text()).unwrap().floor = floor;
    }

    /// Rotations of a Circle: new keyID and whether it is confirmed.
    pub fn rotations(&self, circle: CircleId) -> Vec<(String, bool)> {
        self.state().circles[&circle.text()].rotations.iter().map(|(k, r)| (k.clone(), r.confirmed)).collect()
    }

    /// MessageIDs in the log.
    pub fn log(&self, circle: CircleId) -> Vec<String> {
        self.state().circles[&circle.text()].log.iter().map(|e| e.id.clone()).collect()
    }

    pub fn requests(&self) -> usize {
        self.state().seen.len()
    }
}

impl Transport for FakeProvider {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<HttpResponse, TransportFailure>> {
        Box::pin(async { Ok(self.state().answer(request)) })
    }
}

impl FakeState {
    fn answer(&mut self, request: &HttpRequest) -> HttpResponse {
        let target = request.target_uri.strip_prefix(FAKE_ORIGIN).unwrap();
        let member = request.header("CirclePost-Member-ID").unwrap_or("").to_string();
        let body = request.body.clone().unwrap_or_default();
        self.seen.push(Seen { method: request.method.clone(), path: target.into(), member: member.clone(), body: body.clone() });
        if let Some(scripted) = self.script.pop_front() {
            return scripted;
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let parts: Vec<&str> = path.strip_prefix("/v1/").unwrap().split('/').collect();
        let route = format!("{} {}", request.method, parts[2..].join("/"));
        if parts[0] == "formations" {
            return self.formation(&route, parts[1], member, &body);
        }
        let Some(circle) = self.circles.get_mut(parts[1]).filter(|c| c.roster.contains(&member)) else {
            return problem(401, "circlepost.authentication_failed");
        };
        let input = request.header("Signature-Input").unwrap();
        let key_id = input.split("keyid=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        let active = circle.active_keys.get(&member).is_none_or(|k| *k == key_id);
        if parts.get(2) == Some(&"members") {
            return circle.rotation(&member, parts[5], parts.len() == 7, key_id, active);
        }
        if !active {
            return problem(403, "circlepost.authorization_key_inactive");
        }
        if let Some(receipt) = circle.receipts.get(&member) {
            return if route == "POST leave" { json_response(200, receipt.clone()) } else { problem(404, "circlepost.resource_not_found") };
        }
        let cursor = || query.split(['=', '&']).nth(1).unwrap().parse::<u64>().unwrap();
        match route.as_str() {
            "GET messages" => circle.fetch(cursor()),
            "POST messages" => {
                let id = request.header("CirclePost-Message-ID").unwrap().to_string();
                if self.hold_appends > 0 && !circle.log.iter().any(|e| e.id == id) {
                    self.hold_appends -= 1;
                    return problem(503, "circlepost.delivery_service_unavailable");
                }
                circle.append(Entry { id, sender: member, at_head: cursor(), payload: body })
            }
            "POST leave" => {
                let now = SystemClock.now();
                let receipt = json!({
                    "circleID": parts[1], "memberID": member, "state": "closed", "closedAt": *circle.closed_at.get_or_insert(now),
                    "finalHead": circle.log.len().to_string(), "departedAt": now, "receiptExpiresAt": now + 86_400,
                });
                circle.receipts.insert(member, receipt.clone());
                json_response(200, receipt)
            }
            _ => problem(404, "circlepost.resource_not_found"),
        }
    }

    fn formation(&mut self, route: &str, formation_id: &str, member: String, body: &[u8]) -> HttpResponse {
        let mut http = 200;
        if route == "PUT " && !self.formations.contains_key(formation_id) {
            let d: Value = serde_json::from_slice(body).unwrap();
            assert!(d.get("circleID").is_none(), "a client never proposes a CircleID");
            assert_eq!(d["creatorMemberID"], json!(member), "only the creator provisions");
            let roster = d["roster"].as_array().unwrap().iter().map(|m| m["memberID"].as_str().unwrap().to_string()).collect();
            let circle = Circle {
                commitment: d["rosterCommitment"].clone(),
                expires_at: d["expiresAt"].clone(),
                roster,
                confirmed: BTreeSet::new(),
                log: Vec::new(),
                closed_at: None,
                receipts: HashMap::new(),
                floor: 1,
                rotations: BTreeMap::new(),
                active_keys: HashMap::new(),
            };
            let assigned = Id16::random(&mut OsRng).text();
            self.circles.insert(assigned.clone(), circle);
            self.formations.insert(formation_id.into(), assigned);
            http = 201;
        }
        let Some(id) = self.formations.get(formation_id) else { return problem(401, "circlepost.authentication_failed") };
        let c = self.circles.get_mut(id).unwrap();
        if route == "POST activation" {
            c.confirmed.insert(member);
            http = if c.confirmed.len() == c.roster.len() { 200 } else { 202 };
        }
        let active = c.confirmed.len() == c.roster.len();
        json_response(
            http,
            json!({
                "circleID": id, "state": if active { "active" } else { "pending" }, "rosterCommitment": c.commitment,
                "rosterSize": c.roster.len(), "confirmationsReceived": c.confirmed.len(), "formationID": formation_id,
                "expiresAt": c.expires_at, "formationOutcome": if active { "activated" } else { "pending" },
            }),
        )
    }
}

impl Circle {
    fn fetch(&self, after: u64) -> HttpResponse {
        let head = self.log.len() as u64;
        if after + 1 < self.floor {
            let fields = json!({"requestedCursor": after.to_string(), "retentionFloor": self.floor.to_string(), "head": head.to_string()});
            return problem_with(410, "circlepost.cursor_expired", &[], fields);
        }
        let rows: Vec<Value> = (after..head.min(after + 2))
            .map(|i| {
                let e = &self.log[i as usize];
                json!({"messageID": e.id, "senderMemberID": e.sender, "sequence": (i + 1).to_string(), "storedAt": STORED_AT,
                       "payload": base64url::encode(&e.payload)})
            })
            .collect();
        let next = after + rows.len() as u64;
        let mut page = json!({
            "messages": rows, "nextCursor": next.to_string(), "headAtRead": head.to_string(),
            "retentionFloorAtRead": self.floor.to_string(), "hasMore": next < head, "stateAtRead": "active",
        });
        if let Some(closed_at) = self.closed_at {
            page["stateAtRead"] = json!("closed");
            page["closedAt"] = json!(closed_at);
        }
        json_response(200, page)
    }

    fn append(&mut self, entry: Entry) -> HttpResponse {
        let receipt = |status, id: &str, sequence: usize, payload: &[u8]| {
            let digest = json!({"algorithm": "sha-256", "value": base64url::encode(&Sha256::digest(payload))});
            json_response(status, json!({"messageID": id, "sequence": sequence.to_string(), "storedAt": STORED_AT, "payloadDigest": digest}))
        };
        if let Some(i) = self.log.iter().position(|e| e.id == entry.id) {
            let known = &self.log[i];
            if known.payload != entry.payload || known.at_head != entry.at_head || known.sender != entry.sender {
                return problem(409, "circlepost.message_id_conflict");
            }
            return receipt(200, &known.id, i + 1, &known.payload);
        }
        if self.closed_at.is_some() {
            return problem(410, "circlepost.circle_closed");
        }
        if entry.at_head != self.log.len() as u64 {
            return problem(409, "circlepost.head_changed");
        }
        self.log.push(entry);
        let e = self.log.last().unwrap();
        receipt(201, &e.id, self.log.len(), &e.payload)
    }

    /// The active key registers; the new key confirms and retires the old one.
    fn rotation(&mut self, member: &str, new_key: &str, confirm: bool, signing_key: String, active: bool) -> HttpResponse {
        if confirm {
            match self.rotations.get_mut(new_key) {
                Some(r) if r.member == member && signing_key == new_key => r.confirmed = true,
                _ => return problem(404, "circlepost.resource_not_found"),
            }
            self.active_keys.insert(member.into(), new_key.into());
        } else {
            if !active {
                return problem(403, "circlepost.authorization_key_inactive");
            }
            if self.rotations.contains_key(new_key) {
                return problem(409, "circlepost.authorization_key_rotation_conflict");
            }
            self.rotations.insert(new_key.into(), Rotation { member: member.into(), old: signing_key, confirmed: false });
        }
        let r = &self.rotations[new_key];
        let mut body = json!({
            "memberID": member, "oldKeyID": r.old, "newKeyID": new_key, "state": "pending", "createdAt": STORED_AT,
            "expiresAt": "2026-12-10T11:00:00Z",
        });
        if r.confirmed {
            body["state"] = json!("confirmed");
            body["confirmedAt"] = json!("2026-12-10T10:00:01Z");
        }
        json_response(if confirm { 200 } else { 201 }, body)
    }
}

/// Every look at this clock is ten seconds later, so that the core's waits
/// are over at once.
#[derive(Clone)]
pub struct RushingClock(Arc<AtomicU64>);

impl RushingClock {
    pub fn new() -> Self {
        RushingClock(Arc::new(AtomicU64::new(SystemClock.now())))
    }
}

impl Clock for RushingClock {
    fn now(&self) -> u64 {
        self.0.fetch_add(10, Ordering::SeqCst)
    }

    fn sleep(&self, seconds: u64) -> BoxFuture<'_, ()> {
        self.0.fetch_add(seconds, Ordering::SeqCst);
        Box::pin(async {})
    }
}

/// Two members of one activated Circle on a [`FakeProvider`].
pub struct ActivatedPair {
    pub provider: FakeProvider,
    pub client: CirclePostClient,
    pub members: Vec<Member>,
    pub sessions: Vec<CircleSession>,
    pub dir: tempfile::TempDir,
}

impl ActivatedPair {
    pub async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let members = form_offline(FAKE_ORIGIN, &["Anna", "Eva"], dir.path());
        let provider = FakeProvider::default();
        // The creator provisions and confirms, the invitee confirms, the
        // creator observes the active Circle.
        let rushing = CirclePostClient::with_clock(origin(), provider.clone(), RushingClock::new());
        for m in [&members[0], &members[1], &members[0]] {
            let driver = FormationDeliveryDriver::new(m.engine.clone(), rushing.clone(), m.credential.clone()).max_wait(0);
            driver.run(&m.formation_id).await.unwrap();
        }
        let client = CirclePostClient::new(origin(), provider.clone());
        let mut sessions = Vec::new();
        for m in &members {
            assert_eq!(m.engine.formation_status(&m.formation_id).await.unwrap().stage, FormationStage::Activated);
            let session = CircleSession::for_formation(m.engine.clone(), client.clone(), m.credential.clone(), &m.formation_id);
            sessions.push(session.await.unwrap());
        }
        assert_eq!(sessions[0].circle_id(), sessions[1].circle_id());
        ActivatedPair { provider, client, members, sessions, dir }
    }
}

/// The texts of the messages others sent.
pub async fn texts(s: &CircleSession) -> Vec<String> {
    let events = s.events().await.unwrap();
    events.into_iter().filter(|e| e.kind == EventKind::Application).map(|e| String::from_utf8(e.plaintext.unwrap()).unwrap()).collect()
}

#[track_caller]
pub fn accepted_at(sequence: u64, outcome: SendOutcome) -> String {
    match outcome {
        SendOutcome::Accepted { message_id, sequence: s } if s == sequence => message_id,
        other => panic!("not accepted at {sequence}: {other:?}"),
    }
}

/// A transport that answers with a function.
pub struct Answer<F>(pub F);

impl<F: Fn(&HttpRequest) -> Result<HttpResponse, TransportFailure> + Send + Sync> Transport for Answer<F> {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<HttpResponse, TransportFailure>> {
        Box::pin(async { (self.0)(request) })
    }
}

/// A clock that stands still until it is moved.
#[derive(Clone)]
pub struct ManualClock(pub Arc<AtomicU64>);

impl ManualClock {
    pub fn at(now: u64) -> Self {
        ManualClock(Arc::new(AtomicU64::new(now)))
    }
}

impl Clock for ManualClock {
    fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    fn sleep(&self, seconds: u64) -> BoxFuture<'_, ()> {
        self.0.fetch_add(seconds, Ordering::SeqCst);
        Box::pin(async {})
    }
}
