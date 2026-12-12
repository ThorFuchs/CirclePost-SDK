//! The sans-I/O client and the effect loop: requests are prepared and
//! signed, answers are checked against the request. Port of the Swift
//! `ClientTests` with the transport replaced by explicit responses.

mod common;

use circlepost_core::client::{check_page, ADMISSION_TOKEN_HEADER};
use circlepost_core::encoding::{base64url, DeliveryOrigin, Id16, MessageId};
use circlepost_core::http::TransportFailure;
use circlepost_core::model::{CircleState, MessagePage, WireObject};
use circlepost_core::rng::CountingRng;
use circlepost_core::{
    AuthorizationSigner, CirclePostClient, CirclePostError, Credential, Ed25519AuthorizationKey, Effect, Exchanges, Reply,
};
use common::*;
use sha2::{Digest, Sha256};

const NOW: u64 = 1_796_040_000;

fn id(s: &str) -> Id16 {
    Id16::parse(s).unwrap()
}
fn client() -> CirclePostClient {
    CirclePostClient::new(DeliveryOrigin::parse("https://delivery.example").unwrap())
}
fn key() -> Ed25519AuthorizationKey {
    Ed25519AuthorizationKey::generate(&mut CountingRng::starting_at(7))
}
fn member() -> Id16 {
    id("EBESExQVFhcYGRobHB0eHw")
}
fn circle() -> Id16 {
    id("AAECAwQFBgcICQoLDA0ODw")
}
fn message_id() -> MessageId {
    MessageId::parse("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA").unwrap()
}
const PAYLOAD: &[u8] = b"opaque-mls-private-message";

fn receipt(sequence: u64, payload: &[u8], message_id: &str) -> circlepost_core::HttpResponse {
    let digest = base64url::encode(&Sha256::digest(payload));
    json(
        201,
        format!(
            r#"{{"messageID":"{message_id}","sequence":"{sequence}","payloadDigest":{{"algorithm":"sha-256","value":"{digest}"}},"storedAt":"2026-11-30T12:00:00Z"}}"#
        ),
    )
}

#[test]
fn discovery_is_unsigned_and_no_store() {
    let call = client().capabilities(NOW, &mut CountingRng::default()).unwrap();
    let r = &call.request;
    assert_eq!(r.method, "GET");
    assert_eq!(r.target_uri, "https://delivery.example/v1/capabilities");
    assert_eq!(r.headers, [("Cache-Control".to_string(), "no-store, no-cache".to_string())]);
    assert_eq!(r.body, None);
    assert_eq!(r.signature_base, "");
    match call.complete(Ok(json(200, fixture("capabilities-core.json")))).unwrap() {
        Reply::Capabilities(c) => assert_eq!(c.pinned_offer().retention_seconds, 7_776_000),
        other => panic!("{other:?}"),
    }
}

#[test]
fn incompatible_discovery_is_untrusted() {
    let old = String::from_utf8(fixture("capabilities-core.json")).unwrap().replace("draft.23", "draft.22");
    let call = client().capabilities(NOW, &mut CountingRng::default()).unwrap();
    match call.complete(Ok(json(200, old))) {
        Err(CirclePostError::UntrustedResponse(reason)) => assert!(reason.contains("version"), "{reason}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn append_signs_and_checks_the_receipt() {
    let k = key();
    let cred = Credential { member_id: member(), signer: &k };
    let call = client().append(circle(), 41, message_id(), PAYLOAD.to_vec(), cred, NOW, &mut CountingRng::default()).unwrap();
    let r = &call.request;
    assert_eq!(r.response_limit, 16_384);
    assert_eq!(r.target_uri, "https://delivery.example/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?atHead=41");
    assert_eq!(r.header("CirclePost-Message-ID"), Some(message_id().text().as_str()));
    assert_eq!(r.header("Content-Type"), Some("application/octet-stream"));
    assert!(r.header("Signature-Input").unwrap().contains(";created=1796040000;expires=1796040300;"));
    // The nonce comes from the injected randomness.
    assert!(r.header("Signature-Input").unwrap().contains("nonce=\"AAECAwQFBgcICQoLDA0ODw\""));
    assert_eq!(r.body.as_deref(), Some(PAYLOAD));

    match call.complete(Ok(receipt(42, PAYLOAD, &message_id().text()))).unwrap() {
        Reply::Appended { receipt, created } => {
            assert!(created);
            assert_eq!(receipt.sequence, 42);
        }
        other => panic!("{other:?}"),
    }
    let other_id = "m1.1796040000.AQAAAAAAAAAAAAAAAAAAAA";
    for (label, response) in [
        ("wrong sequence", receipt(43, PAYLOAD, &message_id().text())),
        ("wrong digest", receipt(42, b"other", &message_id().text())),
        ("wrong MessageID", receipt(42, PAYLOAD, other_id)),
    ] {
        match call.complete(Ok(response)) {
            Err(e @ CirclePostError::InconsistentResponse(_)) => assert!(e.outcome_unknown(), "{label}"),
            other => panic!("{label}: {other:?}"),
        }
    }
}

#[test]
fn append_problem_and_unknown_outcome() {
    let k = key();
    let cred = Credential { member_id: member(), signer: &k };
    let call = client().append(circle(), 41, message_id(), PAYLOAD.to_vec(), cred, NOW, &mut CountingRng::default()).unwrap();
    let err = call.complete(Ok(problem(409, "circlepost.head_changed", "", &[]))).unwrap_err();
    assert_eq!(err.problem().unwrap().code, "circlepost.head_changed");
    assert!(!err.outcome_unknown());
    let err = call.complete(Err(TransportFailure::Network("connection reset".into()))).unwrap_err();
    assert_eq!(err, CirclePostError::Transport(TransportFailure::Network("connection reset".into())));
    assert!(err.outcome_unknown());
}

#[test]
fn request_bounds_are_checked_before_sending() {
    let k = key();
    let cred = Credential { member_id: member(), signer: &k };
    let c = client();
    let rng = &mut CountingRng::default();
    let invalid = |r: Result<_, CirclePostError>| matches!(r, Err(CirclePostError::InvalidRequest(_)));
    assert!(invalid(c.append(circle(), 41, message_id(), vec![], cred, NOW, rng)));
    assert!(invalid(c.append(circle(), 41, message_id(), vec![0; 65_537], cred, NOW, rng)));
    assert!(invalid(c.append(circle(), u64::MAX - 1, message_id(), vec![1], cred, NOW, rng)));
    assert!(invalid(c.provision_circle(circle(), vec![b' '; 16_385], cred, None, None, NOW, rng)));
    assert!(invalid(c.fetch(circle(), 0, Some(0), cred, NOW, rng)));
    assert!(c.append(circle(), u64::MAX - 2, message_id(), vec![0; 65_536], cred, NOW, rng).is_ok());
}

#[test]
fn provision_uses_the_formation_route_and_pins_the_assigned_circle_id() {
    let k = key();
    let cred = Credential { member_id: member(), signer: &k };
    let formation = id("v9ka8LHbOyB33Xld05-LcQ");
    let assigned = id("TRjm85alm3_OKH87tozdHg");
    let status = |circle_id: &Id16, state: &str, outcome: &str| {
        json(
            201,
            format!(
                r#"{{"circleID":"{circle_id}","state":"{state}","rosterCommitment":"{}","rosterSize":2,"confirmationsReceived":0,"formationID":"{formation}","expiresAt":1796126400,"formationOutcome":"{outcome}"}}"#,
                "A".repeat(43)
            ),
        )
    };
    let body = fixture("circle-provision.jcs.json");
    let call = client().provision_circle(formation, body.clone(), cred, None, None, NOW, &mut CountingRng::default()).unwrap();
    assert_eq!(call.request.method, "PUT");
    assert_eq!(call.request.target_uri, "https://delivery.example/v1/formations/v9ka8LHbOyB33Xld05-LcQ");
    assert_eq!(call.request.header(ADMISSION_TOKEN_HEADER), None);
    match call.complete(Ok(status(&assigned, "pending", "pending"))).unwrap() {
        Reply::CircleStatus { status, http_status } => {
            assert_eq!(http_status, 201);
            assert_eq!(status.circle_id, assigned);
            assert_eq!(status.formation_id, formation);
        }
        other => panic!("{other:?}"),
    }

    // A later answer with another CircleID is a sticky conflict, not an unknown outcome.
    let pinned = client().provision_circle(formation, body, cred, Some(assigned), None, NOW, &mut CountingRng::default()).unwrap();
    let err = pinned.complete(Ok(status(&circle(), "pending", "pending"))).unwrap_err();
    assert_eq!(err, CirclePostError::CircleIdConflict { pinned: assigned, received: circle() });
    assert!(!err.outcome_unknown());

    // Activation: 202 only while pending.
    let activation =
        client().confirm_activation(formation, b"{}".to_vec(), cred, Some(assigned), None, NOW, &mut CountingRng::default()).unwrap();
    assert_eq!(activation.request.target_uri, "https://delivery.example/v1/formations/v9ka8LHbOyB33Xld05-LcQ/activation");
    let mut active = status(&assigned, "active", "activated");
    active.status = 202;
    assert!(matches!(activation.complete(Ok(active)), Err(CirclePostError::InconsistentResponse(_))));
    let mut active = status(&assigned, "active", "activated");
    active.status = 200;
    assert!(activation.complete(Ok(active)).is_ok());
}

#[test]
fn admission_token_rides_outside_the_signature() {
    let k = key();
    let cred = Credential { member_id: member(), signer: &k };
    let mut raw = vec![0u8; 354];
    raw[1] = 2;
    let token = base64url::encode(&raw);
    assert_eq!(token.len(), 472);
    let formation = id("v9ka8LHbOyB33Xld05-LcQ");
    let call = client()
        .provision_circle(formation, b"{}".to_vec(), cred, None, Some(&token), NOW, &mut CountingRng::default())
        .unwrap();
    assert_eq!(call.request.header(ADMISSION_TOKEN_HEADER), Some(token.as_str()));
    assert!(!call.request.signature_base.to_ascii_lowercase().contains("admission"));

    let rng = &mut CountingRng::default();
    let mut type1 = raw.clone();
    type1[1] = 1;
    for bad in [base64url::encode(&type1), token[..471].to_string(), String::new()] {
        assert!(matches!(
            client().provision_circle(formation, b"{}".to_vec(), cred, None, Some(&bad), NOW, rng),
            Err(CirclePostError::InvalidRequest(_))
        ));
    }
    let head = client().head(circle(), cred, None, NOW, rng).unwrap();
    assert_eq!(head.request.header(ADMISSION_TOKEN_HEADER), None);
}

#[test]
fn fetch_page_checks() {
    let k = key();
    let cred = Credential { member_id: member(), signer: &k };
    let call = client().fetch(circle(), 40, Some(2), cred, NOW, &mut CountingRng::default()).unwrap();
    assert_eq!(call.request.response_limit, 1_048_576);
    assert_eq!(call.request.target_uri, "https://delivery.example/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?after=40&limit=2");
    match call.complete(Ok(json(200, fixture("message-page.json")))).unwrap() {
        Reply::Page(p) => assert_eq!(p.messages.iter().map(|m| m.sequence).collect::<Vec<_>>(), [41, 42]),
        other => panic!("{other:?}"),
    }
    // The same page answers a different cursor inconsistently.
    let wrong = client().fetch(circle(), 39, Some(2), cred, NOW, &mut CountingRng::default()).unwrap();
    assert!(matches!(wrong.complete(Ok(json(200, fixture("message-page.json")))), Err(CirclePostError::InconsistentResponse(_))));
    let one = client().fetch(circle(), 40, Some(1), cred, NOW, &mut CountingRng::default()).unwrap();
    assert!(matches!(one.complete(Ok(json(200, fixture("message-page.json")))), Err(CirclePostError::InconsistentResponse(_))));
}

#[test]
fn fetch_page_rules() {
    let page = |next: u64, head: u64, floor: u64, more: bool| {
        MessagePage::decode(
            format!(
                r#"{{"messages":[],"nextCursor":"{next}","headAtRead":"{head}","retentionFloorAtRead":"{floor}","hasMore":{more},"stateAtRead":"active"}}"#
            )
            .as_bytes(),
        )
        .unwrap()
    };
    let at_head = page(47, 47, 21, false);
    assert_eq!(at_head.state_at_read, CircleState::Active);
    assert!(check_page(&at_head, 47, None).is_ok());
    assert!(check_page(&at_head, 46, None).is_err(), "empty before head");
    assert!(check_page(&page(47, 47, 21, true), 47, None).is_err(), "hasMore at head");
    let floor_ahead = page(47, 47, 48, false);
    assert!(check_page(&floor_ahead, 47, None).is_ok(), "empty retained suffix at head");
    assert!(check_page(&floor_ahead, 45, None).is_err(), "floor beyond cursor");
}

#[test]
fn head_against_the_pinned_offer() {
    let k = key();
    let cred = Credential { member_id: member(), signer: &k };
    let caps = circlepost_core::model::Capabilities::decode(&fixture("capabilities-core.json")).unwrap();
    let mut offer = caps.pinned_offer();
    let call = client().head(circle(), cred, Some(offer), NOW, &mut CountingRng::default()).unwrap();
    match call.complete(Ok(json(200, fixture("log-head-closed.json")))).unwrap() {
        Reply::Head(h) => assert_eq!(h.head, 9_007_199_254_740_993),
        other => panic!("{other:?}"),
    }
    offer.retention_seconds = 86_461;
    let call = client().head(circle(), cred, Some(offer), NOW, &mut CountingRng::default()).unwrap();
    assert!(matches!(call.complete(Ok(json(200, fixture("log-head-closed.json")))), Err(CirclePostError::InconsistentResponse(_))));
}

#[test]
fn leave_receipt_must_match_the_member() {
    let v = fixture_json("leave-receipt-first.json");
    let receipt_circle = id(v["circleID"].as_str().unwrap());
    let receipt_member = id(v["memberID"].as_str().unwrap());
    let k = key();
    let mine = Credential { member_id: receipt_member, signer: &k };
    let call = client().leave(receipt_circle, mine, NOW, &mut CountingRng::default()).unwrap();
    assert!(matches!(call.complete(Ok(json(200, fixture("leave-receipt-first.json")))), Ok(Reply::Left(_))));
    let other = Credential { member_id: Id16::from_bytes([9; 16]), signer: &k };
    let call = client().leave(receipt_circle, other, NOW, &mut CountingRng::default()).unwrap();
    assert!(matches!(call.complete(Ok(json(200, fixture("leave-receipt-first.json")))), Err(CirclePostError::InconsistentResponse(_))));
}

#[test]
fn confirm_rotation_signs_with_the_new_key() {
    let new_key = Ed25519AuthorizationKey::generate(&mut CountingRng::starting_at(100));
    let cred = Credential { member_id: member(), signer: &new_key };
    let call = client().confirm_key_rotation(circle(), cred, NOW, &mut CountingRng::default()).unwrap();
    let new_id = new_key.key_id().text();
    assert!(call.request.target_uri.ends_with(&format!("/authorization-key-rotations/{new_id}/confirm")));
    assert!(call.request.header("Signature-Input").unwrap().contains(&format!("keyid=\"{new_id}\"")));
    let body = format!(
        r#"{{"memberID":"{}","oldKeyID":"MDEyMzQ1Njc4OTo7PD0-Pw","newKeyID":"{new_id}","state":"confirmed","createdAt":"2026-11-30T12:00:00Z","expiresAt":"2026-11-30T12:05:00Z","confirmedAt":"2026-11-30T12:02:00Z"}}"#,
        member()
    );
    assert!(matches!(call.complete(Ok(json(200, body))), Ok(Reply::Rotation(_))));
}

#[test]
fn the_effect_loop_routes_answers_to_their_calls() {
    let k = key();
    let cred = Credential { member_id: member(), signer: &k };
    let rng = &mut CountingRng::default();
    let mut exchanges = Exchanges::new();
    let Effect::Send { id: discovery, request } = exchanges.start(client().capabilities(NOW, rng).unwrap()) else {
        panic!()
    };
    assert!(request.target_uri.ends_with("/v1/capabilities"));
    let Effect::Send { id: head, .. } = exchanges.start(client().head(circle(), cred, None, NOW, rng).unwrap()) else {
        panic!()
    };
    assert_ne!(discovery, head);
    assert_eq!(exchanges.in_flight(), 2);

    // Answers arrive out of order.
    let (_, reply) = exchanges.complete(head, Ok(json(200, fixture("log-head-closed.json")))).unwrap();
    assert!(matches!(reply, Ok(Reply::Head(_))));
    let (call, reply) = exchanges.complete(discovery, Ok(json(200, fixture("capabilities-core.json")))).unwrap();
    assert_eq!(call.operation.operation_id(), "getCapabilities");
    assert!(matches!(reply, Ok(Reply::Capabilities(_))));
    // A duplicate or stale answer is ignored.
    assert!(exchanges.complete(head, Ok(json(200, fixture("log-head-closed.json")))).is_none());
    assert_eq!(exchanges.in_flight(), 0);
}
