//! The formation delivery exchange (SDK-D18 §2): a due step becomes the
//! exact signed CirclePost request, and every completed call maps to the
//! outcome the Swift `FormationDeliveryDriver` reported before S15b.

mod common;

use circlepost_core::encoding::{DeliveryOrigin, Id16};
use circlepost_core::formation::delivery::{Op, Outcome, Step};
use circlepost_core::formation::exchange::{outcome, prepare};
use circlepost_core::http::TransportFailure;
use circlepost_core::rng::CountingRng;
use circlepost_core::{CirclePostClient, Credential, Ed25519AuthorizationKey};
use common::*;

const NOW: u64 = 1_796_040_000;

fn id(s: &str) -> Id16 {
    Id16::parse(s).unwrap()
}
fn client() -> CirclePostClient {
    CirclePostClient::new(DeliveryOrigin::parse("https://delivery.example").unwrap())
}
fn status(code: u16, circle: &str, formation: &str, state: &str, outcome: &str) -> circlepost_core::HttpResponse {
    json(
        code,
        format!(
            r#"{{"circleID":"{circle}","state":"{state}","rosterCommitment":"{}","rosterSize":2,"confirmationsReceived":1,"formationID":"{formation}","expiresAt":1796126400,"formationOutcome":"{outcome}"}}"#,
            "A".repeat(43)
        ),
    )
}

const FORMATION: &str = "v9ka8LHbOyB33Xld05-LcQ";
const CIRCLE: &str = "TRjm85alm3_OKH87tozdHg";

#[test]
fn wait_and_idle_steps_send_nothing() {
    let k = Ed25519AuthorizationKey::generate(&mut CountingRng::starting_at(7));
    let cred = Credential { member_id: id("EBESExQVFhcYGRobHB0eHw"), signer: &k };
    let rng = &mut CountingRng::default();
    assert!(prepare(&client(), &Step::Wait(NOW + 5), id(FORMATION), cred, None, NOW, rng).unwrap().is_none());
    assert!(prepare(&client(), &Step::Idle("done".into()), id(FORMATION), cred, None, NOW, rng).unwrap().is_none());
}

#[test]
fn each_operation_uses_its_route_and_the_exact_body() {
    let k = Ed25519AuthorizationKey::generate(&mut CountingRng::starting_at(7));
    let cred = Credential { member_id: id("EBESExQVFhcYGRobHB0eHw"), signer: &k };
    let body = fixture("circle-provision.jcs.json");
    let cases = [
        (Op::Provision, "PUT", "https://delivery.example/v1/formations/v9ka8LHbOyB33Xld05-LcQ", true),
        (Op::Activate, "POST", "https://delivery.example/v1/formations/v9ka8LHbOyB33Xld05-LcQ/activation", true),
        (Op::Abort, "POST", "https://delivery.example/v1/formations/v9ka8LHbOyB33Xld05-LcQ/formation-abort", false),
    ];
    for (i, (op, method, uri, takes_token)) in cases.into_iter().enumerate() {
        let step = Step::Send { dispatch: i as u64 + 1, op, body: body.clone() };
        let mut raw = vec![0u8; 354];
        raw[1] = 2;
        let token = circlepost_core::encoding::base64url::encode(&raw);
        let token = takes_token.then_some(token.as_str());
        let call = prepare(&client(), &step, id(FORMATION), cred, token, NOW, &mut CountingRng::default()).unwrap().unwrap();
        assert_eq!(call.call.request.header(circlepost_core::client::ADMISSION_TOKEN_HEADER), token);
        assert_eq!(call.dispatch, i as u64 + 1);
        assert_eq!(call.op, op);
        assert_eq!(call.call.request.method, method);
        assert_eq!(call.call.request.target_uri, uri);
        assert_eq!(call.call.request.body.as_deref(), Some(body.as_slice()));
        assert!(call.call.request.header("Signature").is_some());
        assert_eq!(call.call.request.header("CirclePost-Member-ID"), Some("EBESExQVFhcYGRobHB0eHw"));
    }
}

#[test]
fn outcomes_map_like_the_platform_drivers() {
    let k = Ed25519AuthorizationKey::generate(&mut CountingRng::starting_at(7));
    let cred = Credential { member_id: id("EBESExQVFhcYGRobHB0eHw"), signer: &k };
    let step = Step::Send { dispatch: 1, op: Op::Provision, body: fixture("circle-provision.jcs.json") };
    let call = prepare(&client(), &step, id(FORMATION), cred, None, NOW, &mut CountingRng::default()).unwrap().unwrap().call;

    // A validated CircleStatus, with the local CircleID check.
    match outcome(call.complete(Ok(status(201, CIRCLE, FORMATION, "pending", "pending"))), |c| c == CIRCLE) {
        Outcome::Status { http, status } => {
            assert_eq!(http, 201);
            assert_eq!(status.circle_id, CIRCLE);
            assert!(status.circle_id_taken);
            assert_eq!(status.formation_id, FORMATION);
            assert_eq!(status.roster_commitment, "A".repeat(43));
            assert_eq!((status.roster_size, status.confirmations_received), (2, 1));
            assert_eq!((status.state.as_str(), status.formation_outcome.as_str()), ("pending", "pending"));
        }
        _ => panic!("expected a status"),
    }

    // A conforming Problem keeps its code and Retry-After.
    let p = problem(429, "circlepost.rate_limited", "", &[("Retry-After", "30")]);
    match outcome(call.complete(Ok(p)), |_| false) {
        Outcome::Problem { http, code, retry_after } => {
            assert_eq!(http, 429);
            assert_eq!(code, "circlepost.rate_limited");
            assert_eq!(retry_after, Some(30));
        }
        _ => panic!("expected a problem"),
    }

    // Transport failures, untrusted and inconsistent answers are unknown.
    let unknown = |o: Outcome| matches!(o, Outcome::Unknown);
    assert!(unknown(outcome(call.complete(Err(TransportFailure::Network("reset".into()))), |_| false)));
    assert!(unknown(outcome(call.complete(Ok(json(201, "{}"))), |_| false)));
    let other_formation = status(201, CIRCLE, "AAECAwQFBgcICQoLDA0ODw", "pending", "pending");
    assert!(unknown(outcome(call.complete(Ok(other_formation)), |_| false)));
}
