//! CP-CA-001 token core (CSDK-CA-001 CA-4) against RFC 9474 A.3 and
//! RFC 9578 A.2 vectors, and the CirclePost request digest against an
//! independent Python computation (tests/fixtures/admission/README.md).

use blind_rsa_signatures::{
    BlindMessage, BlindSignature, BlindingResult, Deterministic, PublicKey, Secret, SecretKey,
    Sha384, Signature, PSS,
};
use circlepost_mls::*;
use serde_json::Value;
use sha2::{Digest, Sha256};

type Pk = PublicKey<Sha384, PSS, Deterministic>;
type Sk = SecretKey<Sha384, PSS, Deterministic>;

fn vectors() -> Value {
    serde_json::from_str(include_str!("fixtures/admission/rfc-vectors.json")).unwrap()
}

fn hex(v: &Value) -> Vec<u8> {
    let s = v.as_str().expect("hex string");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn issuer() -> (Vec<u8>, Sk) {
    let v = &vectors()["rfc9578_A2"][0];
    let pem = String::from_utf8(hex(&v["skI"])).unwrap();
    (hex(&v["pkI"]), Sk::from_pem(&pem).expect("RFC 9578 skI"))
}

#[test]
fn rfc9474_a3_deterministic_sign_finalize_verify() {
    let v = &vectors()["rfc9474_A3_deterministic"];
    let pk = Pk::from_der(&hex(&v["derived_pkcs1_public_der"])).unwrap();
    let sk = Sk::from_der(&hex(&v["derived_pkcs1_private_der"])).unwrap();
    assert_eq!(
        hex(&v["msg_prefix"]),
        Vec::<u8>::new(),
        "deterministic variant: no randomizer"
    );
    assert_eq!(hex(&v["salt"]).len(), 48);
    // BlindSign is deterministic RSA: the vector's blinded message signs to its blind_sig.
    let blind_sig = sk.blind_sign(hex(&v["blinded_msg"])).unwrap();
    assert_eq!(blind_sig.0, hex(&v["blind_sig"]));
    // Finalize with the vector's inverse yields the vector's signature and verifies it.
    let blinding = BlindingResult {
        blind_message: BlindMessage(hex(&v["blinded_msg"])),
        secret: Secret(hex(&v["inv"])),
        msg_randomizer: None,
    };
    let sig = pk.finalize(&blind_sig, &blinding, hex(&v["msg"])).unwrap();
    assert_eq!(sig.0, hex(&v["sig"]));
    pk.verify(&Signature(hex(&v["sig"])), None, hex(&v["msg"]))
        .unwrap();
    let mut bad = hex(&v["msg"]);
    bad[0] ^= 1;
    assert!(pk.verify(&Signature(hex(&v["sig"])), None, bad).is_err());
}

#[test]
fn rfc9578_a2_issuance_protocol_2() {
    let all = vectors();
    let list = all["rfc9578_A2"].as_array().unwrap();
    assert_eq!(list.len(), 5);
    for v in list {
        let pk_spki = hex(&v["pkI"]);
        let sk = Sk::from_pem(&String::from_utf8(hex(&v["skI"])).unwrap()).unwrap();
        let token = hex(&v["token"]);
        let request = hex(&v["token_request"]);
        let key_id = admission_token_key_id(pk_spki.clone()).unwrap();
        assert_eq!(key_id, Sha256::digest(&pk_spki).to_vec());
        // Token = type ‖ nonce ‖ challenge_digest ‖ token_key_id ‖ authenticator.
        assert_eq!(token.len(), 354);
        assert_eq!(&token[..2], &[0, 2]);
        assert_eq!(token[2..34], hex(&v["nonce"])[..]);
        assert_eq!(
            token[34..66],
            Sha256::digest(hex(&v["token_challenge"]))[..]
        );
        assert_eq!(token[66..98], key_id[..]);
        // TokenRequest = type ‖ truncated_token_key_id ‖ blinded_msg.
        assert_eq!(&request[..2], &[0, 2]);
        assert_eq!(request[2], key_id[31]);
        let blinded = request[3..].to_vec();
        let response = sk.blind_sign(&blinded).unwrap();
        assert_eq!(response.0, hex(&v["token_response"]));
        // Finalize (with the inverse of the vector's blind) reproduces the authenticator.
        let pk = Pk::from_spki(&pk_spki).unwrap();
        let blinding = BlindingResult {
            blind_message: BlindMessage(blinded),
            secret: Secret(hex(&v["derived_blind_inverse"])),
            msg_randomizer: None,
        };
        let sig = pk
            .finalize(&BlindSignature(response.0), &blinding, &token[..98])
            .unwrap();
        assert_eq!(sig.0, token[98..]);
    }
}

#[test]
fn circlepost_challenge_and_request_digest() {
    let all = vectors();
    let c = &all["circlepost"];
    let authority = c["origin_authority"].as_str().unwrap().to_owned();
    assert_eq!(
        admission_token_challenge(authority.clone()).unwrap(),
        hex(&c["token_challenge"])
    );
    let i = &c["issuance"];
    let bms: Vec<Vec<u8>> = i["blindedMessages"]
        .as_array()
        .unwrap()
        .iter()
        .map(hex)
        .collect();
    let digest = admission_request_digest(
        i["attester"].as_str().unwrap().into(),
        i["issuedAt"].as_u64().unwrap(),
        hex(&i["tokenKeyID"]),
        bms.clone(),
    )
    .unwrap();
    assert_eq!(digest, hex(&i["request_digest"]));
    let body = admission_issuance_body(
        i["attester"].as_str().unwrap().into(),
        i["issuedAt"].as_u64().unwrap(),
        hex(&i["tokenKeyID"]),
        bms.clone(),
        i["evidence_json"].as_str().unwrap().into(),
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(body).unwrap(),
        i["body"].as_str().unwrap()
    );
    // Domain rules.
    assert!(
        admission_request_digest("passkey".into(), 1, hex(&i["tokenKeyID"]), bms.clone()).is_err()
    );
    assert!(
        admission_request_digest("enrollment-token".into(), 1, vec![0; 31], bms.clone()).is_err()
    );
    assert!(
        admission_request_digest("enrollment-token".into(), 1, hex(&i["tokenKeyID"]), vec![])
            .is_err()
    );
    assert!(admission_request_digest(
        "enrollment-token".into(),
        1,
        hex(&i["tokenKeyID"]),
        vec![vec![0; 255]]
    )
    .is_err());
    for bad in [
        "",
        "Delivery.example",
        "https://delivery.example",
        "a/b",
        "user@host",
    ] {
        assert!(admission_token_challenge(bad.into()).is_err(), "{bad}");
    }
}

#[test]
fn wallet_round_trip_against_the_rfc_issuer_key() {
    let (spki, sk) = issuer();
    let authority = "delivery.example".to_owned();
    let pending = admission_blind(spki.clone(), authority.clone(), 3).unwrap();
    assert_eq!(pending.len(), 3);
    let key_id = admission_token_key_id(spki.clone()).unwrap();
    // Distinct nonces and blinded messages; the request digest covers them.
    assert_ne!(pending[0].nonce, pending[1].nonce);
    assert_ne!(pending[0].blinded_message, pending[1].blinded_message);
    let bms: Vec<Vec<u8>> = pending.iter().map(|p| p.blinded_message.clone()).collect();
    let d1 = admission_request_digest(
        "enrollment-token".into(),
        1765450000,
        key_id.clone(),
        bms.clone(),
    )
    .unwrap();
    let d2 = admission_request_digest(
        "enrollment-token".into(),
        1765450001,
        key_id.clone(),
        bms.clone(),
    )
    .unwrap();
    assert_ne!(d1, d2);

    // The issuer's response, as JSON, parsed and checked against the request.
    let sigs: Vec<Vec<u8>> = bms.iter().map(|b| sk.blind_sign(b).unwrap().0).collect();
    let b64 = |b: &[u8]| {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
    };
    let json = serde_json::json!({"tokenKeyID": b64(&key_id), "blindSignatures": sigs.iter().map(|s| b64(s)).collect::<Vec<_>>()}).to_string();
    let parsed = admission_parse_issuance_response(json.clone(), key_id.clone(), 3).unwrap();
    assert_eq!(parsed, sigs);
    assert!(admission_parse_issuance_response(json.clone(), key_id.clone(), 2).is_err());
    assert!(admission_parse_issuance_response(json, vec![0; 32], 3).is_err());

    for (p, s) in pending.iter().zip(&sigs) {
        let token =
            admission_finalize(spki.clone(), authority.clone(), p.clone(), s.clone()).unwrap();
        assert_eq!(token.len(), 354);
        admission_verify_token(spki.clone(), authority.clone(), token.clone()).unwrap();
        assert_eq!(admission_token_header(token.clone()).unwrap().len(), 472);
        // Another origin's challenge, a flipped authenticator bit, another key ID: rejected.
        assert!(
            admission_verify_token(spki.clone(), "other.example".into(), token.clone()).is_err()
        );
        let mut bad = token.clone();
        bad[353] ^= 1;
        assert!(admission_verify_token(spki.clone(), authority.clone(), bad).is_err());
        let mut bad = token.clone();
        bad[70] ^= 1;
        assert!(admission_verify_token(spki.clone(), authority.clone(), bad).is_err());
    }
    // A signature for another blinded message does not finalize.
    assert!(admission_finalize(
        spki.clone(),
        authority.clone(),
        pending[0].clone(),
        sigs[1].clone()
    )
    .is_err());
    // Finalizing for another origin fails the verification step.
    assert!(admission_finalize(
        spki.clone(),
        "other.example".into(),
        pending[0].clone(),
        sigs[0].clone()
    )
    .is_err());
}

#[test]
fn issuer_key_must_be_the_rfc9578_encoding() {
    let (spki, _) = issuer();
    assert_eq!(admission_token_key_id(spki.clone()).unwrap().len(), 32);
    // A trailing byte, or salt length 32 instead of 48: refused.
    let mut longer = spki.clone();
    longer.push(0);
    assert!(admission_token_key_id(longer).is_err());
    let mut salt = spki.clone();
    assert_eq!(salt[66], 0x30);
    salt[66] = 0x20;
    assert!(admission_token_key_id(salt).is_err());
    assert!(admission_blind(spki.clone(), "delivery.example".into(), 0).is_err());
    assert!(admission_blind(spki, "delivery.example".into(), 65).is_err());
}
