//! The response contract (port of the Swift `ResponseValidatorTests`) and
//! strict decoding of the wire objects (port of `ResponseTests` and
//! `ModelTests`), against the CirclePost-Spec fixtures.

mod common;

use circlepost_core::encoding::{Id16, MessageId};
use circlepost_core::model::*;
use circlepost_core::operation::Operation;
use circlepost_core::response::{validate, CirclePostError, CHALLENGE, RESPONSE_CACHE_CONTROL};
use circlepost_core::signing::REQUEST_CACHE_CONTROL;
use common::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn circle() -> Id16 {
    Id16::parse("AAECAwQFBgcICQoLDA0ODw").unwrap()
}
fn head() -> Operation {
    Operation::GetCircleHead { circle_id: circle() }
}
fn fetch() -> Operation {
    Operation::FetchMessages { circle_id: circle(), after: 12, limit: None }
}
fn append() -> Operation {
    Operation::AppendMessage {
        circle_id: circle(),
        at_head: 41,
        message_id: MessageId::parse("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA").unwrap(),
        payload: vec![1],
    }
}

#[track_caller]
fn untrusted(r: circlepost_core::HttpResponse, op: &Operation, msg: &str) {
    match validate(&r, op) {
        Err(e @ CirclePostError::UntrustedResponse(_)) => assert!(e.outcome_unknown(), "{msg}"),
        other => panic!("{msg}: expected untrusted, got {other:?}"),
    }
}

#[track_caller]
fn problem_of(r: circlepost_core::HttpResponse, op: &Operation) -> (Problem, Option<u64>) {
    match validate(&r, op) {
        Err(CirclePostError::Problem { problem, retry_after_seconds }) => (*problem, retry_after_seconds),
        other => panic!("expected problem, got {other:?}"),
    }
}

#[test]
fn policy_constants_match_the_spec() {
    let p = fixture_json("http-policy-boundaries.json");
    assert_eq!(p["responseCacheControl"], RESPONSE_CACHE_CONTROL);
    assert_eq!(p["requestCacheControl"], REQUEST_CACHE_CONTROL);
    assert_eq!(p["challenge"], CHALLENGE);
    assert_eq!(p["signatureSeconds"], 300);
}

#[test]
fn success() {
    let body = fixture("log-head-closed.json");
    let v = validate(&json(200, body.clone()), &head()).unwrap();
    assert_eq!(v.status, 200);
    assert!(LogHead::from_json(v.body.as_ref().unwrap()).is_ok());
    // Header names are case-insensitive; the directive is compared case-insensitively.
    let mixed = response(200, &[("cache-control", "No-Store"), ("CONTENT-TYPE", "application/json")], body);
    assert!(validate(&mixed, &head()).is_ok());
}

#[test]
fn bodyless_success() {
    let unregister = Operation::UnregisterPushSubscription { circle_id: circle(), subscription_id: circle() };
    let ok = response(204, &[("Cache-Control", "no-store")], vec![]);
    assert_eq!(validate(&ok, &unregister).unwrap().body, None);
    untrusted(response(204, &[("Cache-Control", "no-store")], b"x".to_vec()), &unregister, "body on 204");
}

#[test]
fn cache_contract() {
    let body = fixture("log-head-closed.json");
    untrusted(response(200, &[("Content-Type", "application/json")], body.clone()), &head(), "missing no-store");
    untrusted(json_with(200, body.clone(), "application/json", &[("Cache-Control", "max-age=60")]), &head(), "cacheable");
    untrusted(json_with(200, body.clone(), "application/json", &[("Cache-Control", "no-store")]), &head(), "combined duplicate");
    untrusted(json_with(200, body, "application/json", &[("Content-Encoding", "gzip")]), &head(), "content coding");
}

#[test]
fn status_and_media_contract() {
    let body = fixture("log-head-closed.json");
    untrusted(json_with(302, "", "application/json", &[("Location", "https://elsewhere.example/")]), &head(), "redirect");
    untrusted(json(201, body.clone()), &head(), "status not in contract for Head");
    untrusted(json(304, ""), &head(), "conditional");
    untrusted(json_with(200, body.clone(), "application/json; charset=utf-8", &[]), &head(), "media parameters");
    untrusted(json_with(200, body, "text/html", &[]), &head(), "media type");
    untrusted(json(200, r#"{"state":"closed","state":"active"}"#), &head(), "duplicate member");
    untrusted(json(200, vec![b' '; 16_385]), &head(), "oversize");
}

#[test]
fn problem_contract() {
    let (p, retry) = problem_of(problem(404, "circlepost.resource_not_found", "", &[]), &head());
    assert_eq!(p.code, "circlepost.resource_not_found");
    assert_eq!(retry, None);
    untrusted(problem(404, "circlepost.circle_closed", "", &[]), &head(), "code not allowed for status");
    untrusted(problem(409, "circlepost.head_changed", "", &[]), &head(), "status not allowed for Head");
    untrusted(
        json_with(404, r#"{"type":"about:blank","title":"t","status":400,"code":"circlepost.resource_not_found"}"#, "application/problem+json", &[]),
        &head(),
        "status mismatch",
    );
    untrusted(problem(404, "circlepost.resource_not_found", r#","unknown":1"#, &[]), &head(), "unknown member");
    untrusted(problem(404, "circlepost.resource_not_found", r#","head":"4""#, &[]), &head(), "cursor field on other code");
    untrusted(
        json(404, r#"{"type":"about:blank","title":"t","status":404,"code":"circlepost.resource_not_found"}"#),
        &head(),
        "problem with application/json",
    );
    assert_eq!(problem_of(problem(409, "circlepost.head_changed", "", &[]), &append()).0.code, "circlepost.head_changed");
}

/// An HTTP component before the Delivery Service may refuse a malformed
/// message itself: no evidence about the effect (CP-AP-001 §13, CP-E11).
#[test]
fn a_400_without_a_problem_body_leaves_the_outcome_unknown() {
    for bare in [response(400, &[], ""), response(400, &[("Content-Type", "text/html"), ("Cache-Control", "no-store")], "<h1>Bad Request</h1>")] {
        assert!(validate(&bare, &append()).unwrap_err().outcome_unknown());
    }
}

#[test]
fn cursor_expired() {
    let body = fixture("cursor-expired.json");
    let (p, _) = problem_of(json_with(410, body.clone(), "application/problem+json", &[]), &fetch());
    assert!(p.is_cursor_expired());
    assert_eq!((p.requested_cursor, p.retention_floor, p.head), (Some(12), Some(21), Some(47)));
    untrusted(json_with(410, body, "application/problem+json", &[]), &append(), "cursor_expired not allowed for Append");
    untrusted(problem(410, "circlepost.cursor_expired", r#","requestedCursor":"12""#, &[]), &fetch(), "partial cursor fields");
}

#[test]
fn challenge() {
    let c = [("WWW-Authenticate", CHALLENGE)];
    assert_eq!(problem_of(problem(401, "circlepost.authentication_failed", "", &c), &head()).0.status, 401);
    problem_of(
        problem(401, "circlepost.nonce_replayed", "", &[("WWW-Authenticate", r#"circlepost-signature realm="circlepost-v1""#)]),
        &head(),
    );
    untrusted(problem(401, "circlepost.authentication_failed", "", &[]), &head(), "401 without challenge");
    untrusted(problem(401, "circlepost.authentication_failed", "", &[("WWW-Authenticate", "Bearer")]), &head(), "bearer");
    untrusted(
        problem(401, "circlepost.authentication_failed", "", &[("WWW-Authenticate", r#"CirclePost-Signature realm="other""#)]),
        &head(),
        "realm",
    );
    untrusted(
        problem(
            401,
            "circlepost.authentication_failed",
            "",
            &[("WWW-Authenticate", r#"CirclePost-Signature realm="circlepost-v1", Basic"#)],
        ),
        &head(),
        "two challenges",
    );
    untrusted(problem(401, "circlepost.authentication_failed", "", &[c[0], c[0]]), &head(), "duplicated challenge field");
    untrusted(problem(403, "circlepost.member_not_authorized", "", &c), &head(), "challenge on 403");
}

#[test]
fn retry_after() {
    assert_eq!(problem_of(problem(429, "circlepost.rate_limited", "", &[("Retry-After", "17")]), &head()).1, Some(17));
    assert_eq!(problem_of(problem(429, "circlepost.circle_capacity", "", &[("Retry-After", "3600")]), &append()).1, Some(3600));
    for bad in ["0", "07", "1.5", "Wed, 09 Dec 2026 10:00:00 GMT", " 5"] {
        untrusted(problem(429, "circlepost.rate_limited", "", &[("Retry-After", bad)]), &head(), bad);
    }
    untrusted(problem(429, "circlepost.rate_limited", "", &[]), &head(), "429 without Retry-After");
    assert_eq!(problem_of(problem(503, "circlepost.delivery_service_unavailable", "", &[]), &head()).1, None);
    assert_eq!(
        problem_of(problem(503, "circlepost.delivery_service_unavailable", "", &[("Retry-After", "30")]), &head()).1,
        Some(30)
    );
    untrusted(problem(503, "circlepost.delivery_service_unavailable", "", &[("Retry-After", "0")]), &head(), "503 zero");
}

#[test]
fn admission_problems() {
    let provision = Operation::ProvisionCircle { formation_id: circle(), body: b"{}".to_vec() };
    assert_eq!(problem_of(problem(403, "circlepost.admission_required", "", &[]), &provision).0.code, "circlepost.admission_required");
    untrusted(problem(403, "circlepost.admission_rejected", "", &[]), &provision, "rejected is an issuance code");
    let issue = Operation::IssueAdmissionTokens { body: b"{}".to_vec() };
    assert_eq!(problem_of(problem(403, "circlepost.admission_rejected", "", &[]), &issue).0.code, "circlepost.admission_rejected");
}

#[test]
fn response_limits() {
    assert_eq!(fetch().response_limit(), 1_048_576);
    assert_eq!(head().response_limit(), 16_384);
    assert_eq!(append().response_limit(), 16_384);
}

// MARK: wire objects

#[test]
fn decodes_the_fixtures() {
    let page = MessagePage::decode(&fixture("message-page.json")).unwrap();
    assert_eq!(page.messages.iter().map(|m| m.sequence).collect::<Vec<_>>(), [41, 42]);
    assert_eq!(page.messages[0].payload, [1, 2, 3, 4]);
    assert_eq!(page.head_at_read, 47);
    assert!(page.has_more);

    let closed = MessagePage::decode(&fixture("message-page-closed.json")).unwrap();
    assert_eq!(closed.state_at_read, CircleState::Closed);
    assert!(closed.closed_at.is_some());

    let receipt = AppendReceipt::decode(&fixture("append-receipt.json")).unwrap();
    assert_eq!(receipt.sequence, 42);

    let head = LogHead::decode(&fixture("log-head-closed.json")).unwrap();
    assert_eq!(head.head, 9_007_199_254_740_993, "beyond 2^53 kept exact as a decimal string");
    assert_eq!(head.state, CircleState::Closed);

    for name in ["leave-receipt-first.json", "leave-receipt-later.json"] {
        let leave = LeaveReceipt::decode(&fixture(name)).unwrap();
        assert_eq!(leave.receipt_expires_at, leave.departed_at + 86_400, "{name}");
    }

    let problem = Problem::decode(&fixture("cursor-expired.json")).unwrap();
    assert_eq!(problem.code, "circlepost.cursor_expired");
    assert_eq!(problem.retention_floor, Some(21));
}

#[test]
fn rejects_unknown_members_and_inconsistent_state() {
    for body in [
        r#"{"state":"active","head":"1","retentionFloor":"1","minimumRetentionSeconds":7776000,"extra":1}"#,
        r#"{"state":"active","head":"1","retentionFloor":"1","minimumRetentionSeconds":7776000,"closedAt":5}"#,
        r#"{"state":"active","head":1,"retentionFloor":"1","minimumRetentionSeconds":7776000}"#,
        r#"{"state":"active","head":"1","retentionFloor":"0","minimumRetentionSeconds":7776000}"#,
        r#"{"state":"active","head":"1","retentionFloor":"1","minimumRetentionSeconds":86460}"#,
    ] {
        assert!(LogHead::decode(body.as_bytes()).is_err(), "{body}");
    }
}

fn mutate(name: &str, change: impl FnOnce(&mut Value)) -> circlepost_core::json::JsonValue {
    let mut v = fixture_json(name);
    change(&mut v);
    strict(&v)
}

#[test]
fn capabilities_core_and_push() {
    let caps = Capabilities::decode(&fixture("capabilities-core.json")).unwrap();
    assert_eq!(caps.push, None);
    assert!(caps.supported_optional_features.is_empty());
    assert_eq!(caps.pinned_offer().retention_seconds, 7_776_000);
    assert_eq!(caps.pinned_offer().data_requests_per_member_per_minute, 60);
    assert_eq!(caps.max_live_circles, 100);
    assert_eq!(caps.client_admission, None);

    let push = Capabilities::decode(&fixture("capabilities-push.json")).unwrap().push.unwrap();
    assert_eq!(push.platforms.iter().map(String::as_str).collect::<Vec<_>>(), ["apns", "fcm"]);
    assert_eq!(push.modes.len(), 2);
}

#[test]
fn incompatible_capabilities() {
    type Change = Box<dyn Fn(&mut Value)>;
    let cases: Vec<(&str, Change)> = vec![
        ("older edition", Box::new(|o| o["version"] = json!("0.1.0-draft.19"))),
        ("release edition", Box::new(|o| o["version"] = json!("1.0.0"))),
        ("draft.22 edition", Box::new(|o| o["version"] = json!("0.1.0-draft.22"))),
        ("fixed limit", Box::new(|o| o["limits"]["maxMembers"] = json!(9))),
        ("page size", Box::new(|o| o["limits"]["maxPageSize"] = json!(200))),
        (
            "retention too short",
            Box::new(|o| {
                o["limits"]["minimumRetentionSeconds"] = json!(86_460);
                o["retention"]["minimumSeconds"] = json!(86_460);
                o["retention"]["maximumSeconds"] = json!(86_460);
            }),
        ),
        ("retention mismatch", Box::new(|o| o["retention"]["maximumSeconds"] = json!(86_461))),
        ("first admission", Box::new(|o| o["retention"]["firstAdmissionSeconds"] = json!(3_600))),
        (
            "rate envelope",
            Box::new(|o| {
                o["limits"]["dataRequestsPerMemberPerMinute"] = json!(187_649_984_473_769u64);
                o["limits"]["controlRequestsPerMemberPerMinute"] = json!(187_649_984_473_769u64);
            }),
        ),
        ("unknown limit", Box::new(|o| o["limits"]["maxCircles"] = json!(1))),
        ("welcome", Box::new(|o| o["welcomeDelivery"] = json!({"supported": true}))),
        (
            "missing core feature",
            Box::new(|o| {
                o["supportedCoreFeatures"].as_array_mut().unwrap().pop();
            }),
        ),
        ("receipt feature", Box::new(|o| o["supportedOptionalFeatures"] = json!(["read-receipts"]))),
        ("optional overlaps core", Box::new(|o| o["supportedOptionalFeatures"] = json!(["ordered-log"]))),
        ("push name without push", Box::new(|o| o["supportedOptionalFeatures"] = json!(["push"]))),
        ("negative push with fields", Box::new(|o| o["push"] = json!({"supported": false, "modes": ["generic-alert"]}))),
        ("formation profile", Box::new(|o| o["formationProfiles"] = json!(["cda-formation-v0"]))),
        ("namespace zero", Box::new(|o| o["namespaceCapacity"] = json!({"maxLiveCircles": 0}))),
        (
            "lifetime ceiling",
            Box::new(|o| o["namespaceCapacity"] = json!({"maxLiveCircles": 100, "maxLifetimeCircleIDs": 10_000})),
        ),
        ("deliveryReceipts", Box::new(|o| o["deliveryReceipts"] = json!({"supported": false}))),
        ("admission name without object", Box::new(|o| o["supportedOptionalFeatures"] = json!(["client-admission"]))),
        ("admission object without name", Box::new(|o| o["clientAdmission"] = client_admission(|_| {}))),
    ];
    for (label, change) in cases {
        assert!(Capabilities::from_json(&mutate("capabilities-core.json", change)).is_err(), "{label}");
    }
    assert!(Capabilities::from_json(&mutate("capabilities-push.json", |o| o["supportedOptionalFeatures"] = json!([]))).is_err());
    assert!(
        Capabilities::from_json(&mutate("capabilities-push.json", |o| o["push"]["platforms"] = json!(["apns", "apns"]))).is_err(),
        "duplicate platform"
    );
    // An unknown, non-prohibited optional feature may be ignored.
    assert!(Capabilities::from_json(&mutate("capabilities-core.json", |o| o["supportedOptionalFeatures"] = json!(["future-thing"])))
        .is_ok());
}

/// A valid CP-CA-001 §2 object; the "DER" is opaque, only tokenKeyID =
/// SHA-256(DER) is checked.
fn client_admission(change: impl FnOnce(&mut Value)) -> Value {
    let der: Vec<u8> = (0..294).map(|i| (i % 251) as u8).collect();
    let id = circlepost_core::encoding::base64url::encode(&Sha256::digest(&der));
    let mut o = json!({
        "profile": "circlepost-client-admission-v1",
        "required": ["provision"],
        "attesters": ["apple-app-attest", "enrollment-token"],
        "tokenType": 2,
        "issuerKeys": [{"tokenKeyID": id, "publicKey": circlepost_core::encoding::base64url::encode(&der), "notAfter": 1_767_225_600}],
        "issuance": {"maxTokensPerRequest": 8, "tokensPerCredentialPerDay": 20, "requestsPerMinute": 600},
        "newCirclesPerHour": 1000
    });
    change(&mut o);
    o
}

fn with_admission(change: impl FnOnce(&mut Value)) -> Result<Capabilities, circlepost_core::encoding::EncodingError> {
    let admission = client_admission(change);
    Capabilities::from_json(&mutate("capabilities-core.json", |o| {
        o["supportedOptionalFeatures"] = json!(["client-admission"]);
        o["clientAdmission"] = admission;
    }))
}

#[test]
fn client_admission_capability() {
    let a = with_admission(|_| {}).unwrap().client_admission.unwrap();
    assert_eq!(a.required, ["provision"]);
    assert!(!a.required_for_activation());
    assert_eq!(a.attesters.len(), 2);
    assert_eq!(a.issuer_keys.len(), 1);
    assert_eq!(a.new_circles_per_hour, 1000);
    let both = with_admission(|o| o["required"] = json!(["provision", "activation"])).unwrap();
    assert!(both.client_admission.unwrap().required_for_activation());

    type Change = Box<dyn FnOnce(&mut Value)>;
    let bad: Vec<(&str, Change)> = vec![
        ("profile", Box::new(|o| o["profile"] = json!("cda-client-admission-v2"))),
        ("required activation only", Box::new(|o| o["required"] = json!(["activation"]))),
        ("required order", Box::new(|o| o["required"] = json!(["activation", "provision"]))),
        ("no attester", Box::new(|o| o["attesters"] = json!([]))),
        ("unknown attester", Box::new(|o| o["attesters"] = json!(["play-integrity"]))),
        ("duplicate attester", Box::new(|o| o["attesters"] = json!(["enrollment-token", "enrollment-token"]))),
        ("token type", Box::new(|o| o["tokenType"] = json!(1))),
        ("no key", Box::new(|o| o["issuerKeys"] = json!([]))),
        ("key id", Box::new(|o| o["issuerKeys"][0]["tokenKeyID"] = json!("A".repeat(43)))),
        (
            "three keys",
            Box::new(|o| {
                let k = o["issuerKeys"][0].clone();
                o["issuerKeys"] = json!([k.clone(), k.clone(), k]);
            }),
        ),
        (
            "key order",
            Box::new(|o| {
                let mut a = o["issuerKeys"][0].clone();
                let mut b = a.clone();
                a["notAfter"] = json!(1_767_225_601);
                b["notAfter"] = json!(1_767_225_600);
                o["issuerKeys"] = json!([a, b]);
            }),
        ),
        (
            "issuance zero",
            Box::new(|o| o["issuance"] = json!({"maxTokensPerRequest": 0, "tokensPerCredentialPerDay": 20, "requestsPerMinute": 600})),
        ),
        ("circles per hour", Box::new(|o| o["newCirclesPerHour"] = json!(0))),
        ("unknown member", Box::new(|o| o["extra"] = json!(true))),
    ];
    for (label, change) in bad {
        assert!(with_admission(change).is_err(), "{label}");
    }
}

#[test]
fn circle_status() {
    let status = |change: &dyn Fn(&mut Value)| {
        let mut o = json!({
            "circleID": "AAECAwQFBgcICQoLDA0ODw", "state": "pending", "rosterCommitment": "A".repeat(43),
            "rosterSize": 3, "confirmationsReceived": 1, "formationID": "EBESExQVFhcYGRobHB0eHw",
            "expiresAt": 1_796_126_400, "formationOutcome": "pending"
        });
        change(&mut o);
        CircleStatus::from_json(&strict(&o))
    };
    assert_eq!(status(&|_| {}).unwrap().roster_commitment, [0; 32]);
    assert!(status(&|o| {
        o["state"] = json!("closed");
        o["formationOutcome"] = json!("expired");
    })
    .is_ok());
    assert!(status(&|o| o["state"] = json!("active")).is_err(), "active must be activated");
    assert!(status(&|o| o["state"] = json!("closed")).is_err(), "closed cannot be pending");
    assert!(status(&|o| o["rosterSize"] = json!(1)).is_err());
    assert!(status(&|o| o["rosterSize"] = json!(9)).is_err());
    assert!(status(&|o| o["confirmationsReceived"] = json!(4)).is_err());
    assert!(status(&|o| o["rosterCommitment"] = json!("A".repeat(42) + "B")).is_err(), "noncanonical");
}

#[test]
fn rotation_status() {
    let status = |change: &dyn Fn(&mut Value)| {
        let mut o = json!({
            "memberID": "EBESExQVFhcYGRobHB0eHw", "oldKeyID": "AAECAwQFBgcICQoLDA0ODw", "newKeyID": "MDEyMzQ1Njc4OTo7PD0-Pw",
            "state": "confirmed", "createdAt": "2026-11-30T12:00:00Z", "expiresAt": "2026-11-30T12:05:00Z",
            "confirmedAt": "2026-11-30T12:02:00Z"
        });
        change(&mut o);
        AuthorizationKeyRotationStatus::from_json(&strict(&o))
    };
    assert_eq!(status(&|_| {}).unwrap().state, RotationState::Confirmed);
    assert!(status(&|o| {
        o.as_object_mut().unwrap().remove("confirmedAt");
    })
    .is_err(), "confirmed requires confirmedAt");
    assert!(status(&|o| o["state"] = json!("pending")).is_err(), "pending forbids confirmedAt");
    assert!(status(&|o| o["createdAt"] = json!("2026-02-30T12:00:00Z")).is_err(), "impossible date");
    assert!(status(&|o| o["newKeyID"] = json!("AAECAwQFBgcICQoLDA0ODw")).is_err(), "same key");
}
