//! RFC 9421 request signing against CirclePost-Spec
//! `http-signature-request.json` (RFC 8032 test seed #1), and the component
//! rules of CP-AP-001 §4–8. Port of the Swift `SigningTests`.

mod common;

use base64::Engine;
use circlepost_core::encoding::{DeliveryOrigin, Id16, MessageId};
use circlepost_core::operation::{Operation, RequestContent};
use circlepost_core::rng::{CountingRng, OsRng};
use circlepost_core::signing::{content_digest, sign_operation, sign_request, Ed25519AuthorizationKey, SignatureParams, SigningError};
use common::*;
use ed25519_dalek::{Signature, Verifier};

fn id(s: &str) -> Id16 {
    Id16::parse(s).unwrap()
}

#[test]
fn reproduces_the_specification_signature_vector() {
    let v = fixture_json("http-signature-request.json");
    let scope = &v["circleScope"];
    let request = &v["request"];
    let headers = &request["headers"];
    let h = |name: &str| headers[name].as_str().unwrap().to_string();

    let seed: [u8; 32] = hex(v["testPrivateSeedHex"].as_str().unwrap()).try_into().unwrap();
    let key = Ed25519AuthorizationKey::from_seed(id(scope["keyID"].as_str().unwrap()), &seed);
    assert_eq!(key.public_key_base64url(), v["publicKeyRawBase64url"].as_str().unwrap());

    let signed = sign_request(
        request["method"].as_str().unwrap(),
        request["targetURI"].as_str().unwrap(),
        &h("CirclePost-Member-ID"),
        &RequestContent::OctetStream(hex(request["contentBytesHex"].as_str().unwrap())),
        Some(&h("CirclePost-Message-ID")),
        &key,
        SignatureParams { created: 1_796_040_000, expires: 1_796_040_300, nonce: id("EBESExQVFhcYGRobHB0eHw") },
        "sig",
        16_384,
    )
    .unwrap();

    assert_eq!(signed.signature_base, v["signatureBase"].as_str().unwrap());
    for name in ["CirclePost-Member-ID", "Content-Type", "Content-Digest", "CirclePost-Message-ID", "Signature-Input"] {
        assert_eq!(signed.header(name), Some(h(name).as_str()), "{name}");
    }
    // ed25519-dalek is RFC 8032 deterministic: the exact Signature field.
    assert_eq!(signed.header("Signature"), Some(h("Signature").as_str()));
    assert_eq!(signed.header("Cache-Control"), Some("no-store, no-cache"));
    assert_eq!(signed.header("Content-Encoding"), None);

    let expected = base64::engine::general_purpose::STANDARD.decode(v["signatureValueBase64"].as_str().unwrap()).unwrap();
    let signature = Signature::from_slice(&expected).unwrap();
    assert!(key.verifying_key().verify(signed.signature_base.as_bytes(), &signature).is_ok());
    assert_eq!(content_digest(&[1, 2, 3, 4]), h("Content-Digest"));
}

#[test]
fn bodyless_request_covers_only_the_base_components() {
    let key = Ed25519AuthorizationKey::generate(&mut OsRng);
    let op = Operation::GetCircleHead { circle_id: id("TRjm85alm3_OKH87tozdHg") };
    let params = SignatureParams { created: 1_796_040_000, expires: 1_796_040_300, nonce: Id16::random(&mut OsRng) };
    let signed = sign_operation(
        &op,
        &DeliveryOrigin::parse("https://delivery.example").unwrap(),
        &id("mHqOP0UDsBs9coPXk4yuyA"),
        &key,
        params,
    )
    .unwrap();
    assert_eq!(signed.method, "GET");
    assert_eq!(signed.target_uri, "https://delivery.example/v1/circles/TRjm85alm3_OKH87tozdHg/head");
    assert_eq!(signed.body, None);
    assert_eq!(signed.header("Content-Digest"), None);
    assert_eq!(signed.header("Content-Type"), None);
    let input = signed.header("Signature-Input").unwrap();
    assert!(input.starts_with(
        "sig=(\"@method\" \"@target-uri\" \"circlepost-member-id\");created=1796040000;expires=1796040300;keyid=\""
    ));
    assert!(input.ends_with(";tag=\"circlepost-v1\""));
    assert!(!input.contains("alg="));
    let names: Vec<&str> = signed.headers.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["CirclePost-Member-ID", "Signature-Input", "Signature", "Cache-Control"]);
}

#[test]
fn append_covers_digest_type_and_message_id() {
    let key = Ed25519AuthorizationKey::generate(&mut OsRng);
    let message_id = MessageId::new(1_796_040_000, Id16::random(&mut OsRng)).unwrap();
    let op = Operation::AppendMessage {
        circle_id: id("TRjm85alm3_OKH87tozdHg"),
        at_head: 41,
        message_id,
        payload: vec![1, 2, 3, 4],
    };
    let params = SignatureParams { created: 1_796_040_000, expires: 1_796_040_300, nonce: Id16::random(&mut OsRng) };
    let signed = sign_operation(
        &op,
        &DeliveryOrigin::parse("https://delivery.example").unwrap(),
        &id("mHqOP0UDsBs9coPXk4yuyA"),
        &key,
        params,
    )
    .unwrap();
    assert_eq!(signed.target_uri, "https://delivery.example/v1/circles/TRjm85alm3_OKH87tozdHg/messages?atHead=41");
    assert_eq!(signed.header("Content-Digest"), Some("sha-256=:n2SnR+G5fxMfq7a0Rylsm28CAeefs8U1bmx36JtqgGo=:"));
    assert_eq!(signed.header("CirclePost-Message-ID"), Some(message_id.text().as_str()));
    assert!(signed.signature_base.contains(&format!("\"circlepost-message-id\": {message_id}\n\"@signature-params\": ")));
    // No security field value may contain a comma (duplicate detection).
    for (name, value) in &signed.headers {
        if name != "Cache-Control" {
            assert!(!value.contains(','), "{name}");
        }
    }
}

#[test]
fn rejects_lifetime_outside_the_profile_and_bad_member_ids() {
    let key = Ed25519AuthorizationKey::generate(&mut CountingRng::default());
    let sign = |member: &str, created: u64, expires: u64| {
        sign_request(
            "GET",
            "https://p.example/v1/capabilities",
            member,
            &RequestContent::None,
            None,
            &key,
            SignatureParams { created, expires, nonce: Id16::from_bytes([0; 16]) },
            "sig",
            16_384,
        )
    };
    assert_eq!(sign("m", 100, 401).unwrap_err(), SigningError::InvalidLifetime(301));
    assert_eq!(sign("m", 100, 100).unwrap_err(), SigningError::InvalidLifetime(0));
    assert!(sign("m", 100, 400).is_ok());
    for bad in ["", "a,b", "a b", "ä"] {
        assert_eq!(sign(bad, 100, 400).unwrap_err(), SigningError::InvalidMemberId, "{bad}");
    }
}

#[test]
fn discovery_is_never_signed() {
    let key = Ed25519AuthorizationKey::generate(&mut OsRng);
    let params = SignatureParams { created: 1, expires: 2, nonce: Id16::from_bytes([0; 16]) };
    let origin = DeliveryOrigin::parse("https://delivery.example").unwrap();
    for op in [Operation::GetCapabilities, Operation::IssueAdmissionTokens { body: b"{}".to_vec() }] {
        assert_eq!(sign_operation(&op, &origin, &Id16::from_bytes([1; 16]), &key, params), Err(SigningError::NotProtected));
    }
}
