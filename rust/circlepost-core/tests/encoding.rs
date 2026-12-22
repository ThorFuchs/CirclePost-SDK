//! Wire domains, strict JSON and JCS. Ports of the Swift `EncodingTests`
//! and `JSONTests` plus the CirclePost-Spec JCS fixture.

mod common;

use circlepost_core::contract::{WireContract, WIRE_CONTRACT_JSON, WIRE_CONTRACT_SHA256};
use circlepost_core::encoding::{base64url, decimal, utc_timestamp_seconds, CanonicalTarget, DeliveryOrigin, Id16, MessageId};
use circlepost_core::json::{canonicalize, JsonValue};
use circlepost_core::operation::Operation;
use circlepost_core::rng::{CountingRng, OsRng};
use common::*;
use sha2::{Digest, Sha256};

fn id(s: &str) -> Id16 {
    Id16::parse(s).unwrap()
}

#[test]
fn base64url_is_canonical() {
    assert_eq!(base64url::encode(&[0xFB, 0xFF]), "-_8");
    assert_eq!(base64url::decode("-_8"), Some(vec![0xFB, 0xFF]));
    assert_eq!(base64url::decode("-_8="), None, "padding");
    assert_eq!(base64url::decode("-_9"), None, "nonzero trailing bits");
    assert_eq!(base64url::decode("+/8"), None, "standard alphabet");
    assert_eq!(base64url::decode("A"), None, "impossible length");
}

#[test]
fn identifier16() {
    assert_eq!(id("TRjm85alm3_OKH87tozdHg").bytes().len(), 16);
    assert!(Id16::parse("TRjm85alm3_OKH87tozdHh").is_err(), "noncanonical last char");
    assert!(Id16::parse("TRjm85alm3_OKH87tozdH").is_err(), "length");
    let (a, b) = (Id16::random(&mut OsRng), Id16::random(&mut OsRng));
    assert_eq!(a.text().len(), 22);
    assert_ne!(a, b);
    assert_eq!(Id16::random(&mut CountingRng::default()).text(), "AAECAwQFBgcICQoLDA0ODw");
}

#[test]
fn canonical_decimal() {
    assert_eq!(decimal::parse("0").unwrap(), 0);
    assert_eq!(decimal::parse("18446744073709551615").unwrap(), u64::MAX);
    for bad in ["", "01", "+1", "-1", " 1", "1.0", "18446744073709551616", "1e3"] {
        assert!(decimal::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn message_id() {
    let m = MessageId::parse("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA").unwrap();
    assert_eq!(m.issued_at, 1_796_040_000);
    assert_eq!(m.text(), "m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA");
    for bad in [
        "m2.1.AAAAAAAAAAAAAAAAAAAAAA",
        "m1.01.AAAAAAAAAAAAAAAAAAAAAA",
        "m1.1000000000000.AAAAAAAAAAAAAAAAAAAAAA",
        "m1.1.AAAAAAAAAAAAAAAAAAAAAB",
        "m1.1.AAAAAAAAAAAAAAAAAAAAAA.x",
    ] {
        assert!(MessageId::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn canonical_target_grammar() {
    let t = CanonicalTarget::new("/v1/circles/abc_-1/messages", Some("after=0&limit=5")).unwrap();
    assert_eq!(t.origin_form(), "/v1/circles/abc_-1/messages?after=0&limit=5");
    for bad in ["v1/x", "/", "/v1//x", "/v1/x/", "/v1/./x", "/v1/%41", "/v1/x y", "/v1/ä", "/v1\\x"] {
        assert!(CanonicalTarget::new(bad, None).is_err(), "{bad}");
    }
    for bad in ["", "a=b?c", "a=%20"] {
        assert!(CanonicalTarget::new("/v1/x", Some(bad)).is_err(), "{bad}");
    }
}

#[test]
fn delivery_origin() {
    assert!(DeliveryOrigin::parse("https://delivery.example").is_ok());
    let o = DeliveryOrigin::parse("https://delivery.example:8443").unwrap();
    assert_eq!(o.authority(), "delivery.example:8443");
    for bad in [
        "http://delivery.example",
        "https://Delivery.example",
        "https://delivery.example/",
        "https://delivery.example:443",
        "https://delivery.example:08443",
        "https://user@delivery.example",
        "https://",
        "https://a:1:2",
    ] {
        assert!(DeliveryOrigin::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn operation_targets() {
    let (c, m, k) = (id("TRjm85alm3_OKH87tozdHg"), id("mHqOP0UDsBs9coPXk4yuyA"), id("0bnwbok6fz9vBeKOnjKjXQ"));
    let f = id("v9ka8LHbOyB33Xld05-LcQ");
    let b = || b"{}".to_vec();
    let cases = [
        (Operation::GetCapabilities, "GET", "/v1/capabilities".to_string()),
        (Operation::ProvisionCircle { formation_id: f, body: b() }, "PUT", format!("/v1/formations/{f}")),
        (Operation::ConfirmCircleActivation { formation_id: f, body: b() }, "POST", format!("/v1/formations/{f}/activation")),
        (Operation::GetCircleHead { circle_id: c }, "GET", format!("/v1/circles/{c}/head")),
        (Operation::FetchMessages { circle_id: c, after: 0, limit: None }, "GET", format!("/v1/circles/{c}/messages?after=0")),
        (
            Operation::FetchMessages { circle_id: c, after: 41, limit: Some(100) },
            "GET",
            format!("/v1/circles/{c}/messages?after=41&limit=100"),
        ),
        (Operation::LeaveCircle { circle_id: c }, "POST", format!("/v1/circles/{c}/leave")),
        (
            Operation::UnregisterPushSubscription { circle_id: c, subscription_id: k },
            "DELETE",
            format!("/v1/circles/{c}/push-subscriptions/{k}"),
        ),
        (
            Operation::RegisterAuthorizationKeyRotation { circle_id: c, member_id: m, new_key_id: k, body: b() },
            "PUT",
            format!("/v1/circles/{c}/members/{m}/authorization-key-rotations/{k}"),
        ),
        (
            Operation::ConfirmAuthorizationKeyRotation { circle_id: c, member_id: m, new_key_id: k },
            "POST",
            format!("/v1/circles/{c}/members/{m}/authorization-key-rotations/{k}/confirm"),
        ),
        (Operation::AbortCircleFormation { formation_id: f, body: b() }, "POST", format!("/v1/formations/{f}/formation-abort")),
        (Operation::IssueAdmissionTokens { body: b() }, "POST", "/v1/admission/tokens".to_string()),
    ];
    for (op, method, target) in cases {
        assert_eq!(op.method(), method);
        assert_eq!(op.target().unwrap().origin_form(), target);
        // Method and path template agree with the wire contract.
        let contract = op.contract();
        assert_eq!(contract.method, method, "{}", contract.id);
        let template = contract.path.split('/').count();
        assert_eq!(template, target.split('?').next().unwrap().split('/').count(), "{}", contract.id);
    }
    assert!(Operation::FetchMessages { circle_id: c, after: 0, limit: Some(0) }.target().is_err());
}

#[test]
fn wire_contract_is_the_spec_copy() {
    assert_eq!(hex_digest(WIRE_CONTRACT_JSON.as_bytes()), WIRE_CONTRACT_SHA256);
    assert_eq!(fixture_digest("../../contract/wire-contract.json"), WIRE_CONTRACT_SHA256);
    let c = WireContract::get();
    assert_eq!(c.edition, circlepost_core::EDITION);
    assert_eq!(c.operations.len(), 13, "12 core operations and CP-CA-001 issuance");
    assert_eq!(c.max_page_response_bytes, 1_048_576);
    assert_eq!(c.max_other_response_bytes, 16_384);
    assert_eq!(c.required_core_features.len(), 10);
    // CP-CA-001: provision and activation may answer admission_required;
    // issuance answers admission_rejected (CP-E02 §4.5).
    for op in ["provisionCircle", "confirmCircleActivation"] {
        assert!(c.operations[op].responses[&403].codes.contains("circlepost.admission_required"), "{op}");
    }
    assert!(c.operations["issueAdmissionTokens"].responses[&403].codes.contains("circlepost.admission_rejected"));
}

fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn fixture_digest(name: &str) -> String {
    hex_digest(&fixture(name))
}

/// Every fixture is the byte-exact copy listed in tests/fixtures/README.md.
#[test]
fn fixtures_match_the_pinned_digests() {
    let readme = String::from_utf8(fixture("README.md")).unwrap();
    let mut checked = 0;
    for line in readme.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() == 2 && parts[0].len() == 64 && parts[1].ends_with(".json") {
            assert_eq!(fixture_digest(parts[1]), parts[0], "{}", parts[1]);
            checked += 1;
        }
    }
    assert_eq!(checked, 14);
}

#[test]
fn jcs_fixture_is_a_fixed_point_and_matches_the_source() {
    let mut canonical = fixture("circle-provision.jcs.json");
    if canonical.last() == Some(&b'\n') {
        canonical.pop();
    }
    assert_eq!(canonicalize(&canonical).unwrap(), canonical);
    assert_eq!(canonicalize(&fixture("circle-provision.json")).unwrap(), canonical);
}

#[test]
fn jcs_ordering_and_escaping() {
    // RFC 8785 §3.2.3 sorts by UTF-16 code units.
    let input = r#"{"\u20ac":1,"\r":2,"\ud83d\ude00":3,"1":4,"a":"\u000f\"\\/é"}"#;
    let expected = "{\"\\r\":2,\"1\":4,\"a\":\"\\u000f\\\"\\\\/é\",\"€\":1,\"😀\":3}";
    assert_eq!(String::from_utf8(canonicalize(input.as_bytes()).unwrap()).unwrap(), expected);
    // U+FFFF sorts after U+1F600 in UTF-16 (D83D < FFFF) though not in UTF-8 or scalar order.
    let input = "{\"\u{FFFF}\":1,\"\u{1F600}\":2}";
    assert_eq!(String::from_utf8(canonicalize(input.as_bytes()).unwrap()).unwrap(), "{\"\u{1F600}\":2,\"\u{FFFF}\":1}");
}

#[test]
fn strict_parser_rejections() {
    let deep = |n: usize| "[".repeat(n) + &"]".repeat(n);
    let bad = [
        r#"{"a":1,"a":2}"#.to_string(),
        r#"{"a":1.0}"#.into(),
        r#"{"a":-1}"#.into(),
        r#"{"a":01}"#.into(),
        r#"{"a":9007199254740992}"#.into(),
        r#"{"a":"\ud800"}"#.into(),
        r#"{"a":"\udc00"}"#.into(),
        "\u{FEFF}{}".into(),
        r#"{"a":1} x"#.into(),
        r#"{"a":"x"#.into(),
        "{\"a\":\"\t\"}".into(),
        r#"{"a":"\x"}"#.into(),
        deep(17),
    ];
    for text in &bad {
        assert!(JsonValue::parse(text.as_bytes()).is_err(), "{text}");
    }
    assert!(JsonValue::parse(&[b'"', 0xC0, 0x80, b'"']).is_err(), "overlong UTF-8");
    assert!(JsonValue::parse(deep(16).as_bytes()).is_ok());
    let many = format!("[{}]", vec!["0"; 129].join(","));
    assert!(JsonValue::parse(many.as_bytes()).is_err());
    assert_eq!(JsonValue::parse(b"9007199254740991").unwrap(), JsonValue::Integer(9_007_199_254_740_991));
}

/// CP-0001 G: duplicate names are compared after unescaping, with no
/// normalization. Canonically equivalent but distinct names are two
/// members; an escaped and a literal spelling of the same name are one.
#[test]
fn member_names_are_not_normalized() {
    let two = JsonValue::parse("{\"\u{E9}\":1,\"e\u{301}\":2}".as_bytes()).unwrap();
    let JsonValue::Object(members) = &two else { panic!() };
    assert_eq!(members.len(), 2);
    assert_eq!(String::from_utf8(two.canonical()).unwrap(), "{\"e\u{301}\":2,\"\u{E9}\":1}");
    assert!(JsonValue::parse(r#"{"\u00e9":1,"\u00E9":2}"#.as_bytes()).is_err());
    assert!(JsonValue::parse("{\"\u{E9}\":1,\"\\u00e9\":2}".as_bytes()).is_err());
}

#[test]
fn utc_timestamps() {
    assert_eq!(utc_timestamp_seconds("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(utc_timestamp_seconds("2026-11-30T12:00:00Z"), Some(1_796_040_000));
    assert_eq!(utc_timestamp_seconds("9999-12-31T23:59:59Z"), Some(253_402_300_799));
    assert_eq!(utc_timestamp_seconds("2024-02-29T00:00:00Z"), Some(1_709_164_800));
    for bad in [
        "2023-02-29T00:00:00Z",
        "2100-02-29T00:00:00Z",
        "2026-12-09T24:00:00Z",
        "2026-12-09T23:59:60Z",
        "2026-12-09t10:00:00Z",
        "2026-12-09T10:00:00+00:00",
        "2026-12-09T10:00:00.5Z",
        "1969-12-31T23:59:59Z",
        "2026-13-01T00:00:00Z",
        "2026-04-31T00:00:00Z",
        "2026-04-3aT00:00:00Z",
    ] {
        assert_eq!(utc_timestamp_seconds(bad), None, "{bad}");
    }
}
