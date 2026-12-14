//! CP-FP-001 formation primitives against the draft.23 design vectors and
//! fixtures (CIR-F02A, CIR-F02B, CP-PC-001 and the formation/provision
//! fixtures, copied to tests/fixtures/formation). The deterministic keys are
//! public test seeds: never production material.

use circlepost_core::formation::commitment::{self, commit, digest, signing_input};
use circlepost_core::formation::envelope::{self, Recipient, Scope};
use circlepost_core::formation::jcs::{canonical, parse_exact, MAX_RECORD_BYTES};
use circlepost_core::formation::keys::{admit_ed25519_public, admit_signature, admit_x25519_public, verify_record, x25519_public, FormationSigner};
use circlepost_core::formation::records::{check_manifest, check_record};
use circlepost_core::formation::{qr, PROFILE};
use circlepost_core::formation::util::{decode_b64url, encode_b64url};
use hpke_rs::hpke_types::{AeadAlgorithm, KdfAlgorithm, KemAlgorithm};
use hpke_rs::rustcrypto::HpkeRustCrypto;
use hpke_rs::{Hpke, HpkePrivateKey, Mode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use circlepost_core::rng::OsRng;

const F02A: &str = include_str!("fixtures/formation/CIR-F02A-vectors.json");
const F02B: &str = include_str!("fixtures/formation/CIR-F02B-vectors.json");
const PC001: &str = include_str!("fixtures/formation/CP-PC-001-vectors.json");
const FORMATION_FIXTURE: &str = include_str!("fixtures/formation/formation-async-v1.json");
const PROVISION_JCS: &[u8] = include_bytes!("fixtures/formation/circle-provision.jcs.json");

// ---------------------------------------------------------------- recipe

fn seed(role: &str, i: usize) -> [u8; 32] {
    Sha256::digest(format!("CIR-F02A public test seed/{role}/{i}")).into()
}
fn signer(role: &str, i: usize) -> FormationSigner {
    FormationSigner::from_seed(&seed(role, i)).unwrap()
}
fn public(role: &str, i: usize) -> String {
    encode_b64url(&signer(role, i).public_key())
}
fn recipient_public(i: usize) -> String {
    encode_b64url(&x25519_public(&seed("recipient", i)))
}
fn id(role: &str, i: usize) -> String {
    encode_b64url(&seed(role, i)[..16])
}
fn fake(role: &str, i: usize) -> String {
    digest(&seed(&format!("synthetic MLS {role}"), i))
}
fn raw(v: &Value) -> Vec<u8> {
    canonical(v).unwrap()
}
fn h(label: &str, v: &Value) -> String {
    commit(label, v).unwrap()
}
fn with(base: &Value, extra: Value) -> Value {
    let mut out = base.clone();
    for (k, v) in extra.as_object().unwrap() {
        out[k] = v.clone();
    }
    out
}
fn sorted_by(mut items: Vec<Value>, key: impl Fn(&Value) -> String) -> Vec<Value> {
    items.sort_by_key(|v| key(v));
    items
}

struct Graph {
    checkpoints: Value,
    records: Value,
}

/// Port of graph(n) in CIR-F02A-check.py.
fn graph(n: usize) -> Graph {
    let hh: u64 = 1_796_040_000;
    let f = hh + 2 * 86_400;
    let e = f + 86_400;
    let fid = id("attempt", n);
    let mids: Vec<String> = (0..n).map(|i| id("member", i)).collect();
    let slots: Vec<String> = (0..n).map(|i| id("slot", i)).collect();
    let keys: Vec<FormationSigner> = (0..n).map(|i| signer("formation-sign", i)).collect();
    let labels = ["Anna", "Pe\u{301}tra", "P\u{e9}tra", "\u{10000}", "Claudia", "Mia", "Eva", "Anna"];
    let base = |kind: &str, i: usize| {
        json!({"type": kind, "formationProfile": PROFILE, "formationID": fid, "signerMemberID": mids[i]})
    };
    let signed = |body: Value, i: usize| {
        let record = keys[i].sign_record(body).unwrap();
        verify_record(&record, &keys[i].public_key()).unwrap();
        record
    };

    let manifest = json!({
        "formationProfile": PROFILE, "formationID": fid,
        "deliveryOrigin": "https://delivery.example", "membershipPolicy": "fixed",
        "creatorMemberID": mids[0], "initiatorSlotID": slots[0],
        "initiatorFormationSigningKey": public("formation-sign", 0),
        "initiatorRecipientKey": recipient_public(0),
        "humanIssuedAt": hh, "humanExpiresAt": hh + 604_800, "mlsVersion": 1, "cipherSuite": 1,
        "slots": sorted_by((0..n).map(|i| json!({"slotID": slots[i], "displayLabel": labels[i]})).collect(),
            |s| s["slotID"].as_str().unwrap().to_string()),
    });
    let i_ = h(commitment::INTENDED_MANIFEST, &manifest);

    let mut bindings = vec![];
    let mut roster = vec![];
    for i in 0..n {
        let invite = if i == 0 {
            Value::Null
        } else {
            signed(
                with(&base("invite", 0), json!({"intendedManifestCommitment": i_, "slotID": slots[i],
                    "invitationID": id("invite", i), "generation": 1, "issuedAt": hh, "expiresAt": hh + 604_800})),
                0,
            )
        };
        let ak = json!({"keyID": id("http-key", i), "algorithm": "ed25519", "publicKey": public("http", i)});
        let accept = signed(
            with(&base("accept", i), json!({
                "intendedManifestCommitment": i_, "slotID": slots[i],
                "invitationCommitment": if i == 0 { Value::Null } else { json!(h(commitment::INVITATION, &invite)) },
                "pairingTranscriptDigest": if i == 0 { Value::Null } else { json!(fake("pairing", i)) },
                "acceptedAt": hh + i as u64 * 60, "authorizationKey": ak,
                "mlsSignatureKey": public("mls", i), "formationSigningKey": public("formation-sign", i),
                "recipientKey": recipient_public(i),
            })),
            i,
        );
        let attest = signed(
            with(&base("attest", 0), json!({"intendedManifestCommitment": i_, "slotID": slots[i], "memberID": mids[i],
                "acceptanceCommitment": h(commitment::ACCEPTANCE, &accept), "boundAt": hh + i as u64 * 60})),
            0,
        );
        bindings.push(json!({"invitation": invite, "acceptance": accept, "attestation": attest}));
        roster.push(json!({"memberID": mids[i], "authorizationKey": ak}));
    }
    let bound = json!({"intendedManifestCommitment": i_,
        "bindings": sorted_by(bindings, |b| b["acceptance"]["body"]["slotID"].as_str().unwrap().to_string())});
    let b = h(commitment::BOUND_ROSTER, &bound);
    let start = signed(
        with(&base("start", 0), json!({"intendedManifestCommitment": i_, "boundRosterCommitment": b, "issuedAt": f, "expiresAt": e})),
        0,
    );
    let f0 = h(commitment::FINALIZATION_START, &start["body"]);
    let descriptor = json!({"formationProfile": PROFILE, "formationID": fid,
        "deliveryOrigin": manifest["deliveryOrigin"], "creatorMemberID": mids[0], "issuedAt": f, "expiresAt": e,
        "roster": sorted_by(roster, |m| m["memberID"].as_str().unwrap().to_string())});
    let r0 = h(commitment::ROUTING_ROSTER, &descriptor);
    let offers: Vec<Value> = (1..n)
        .map(|i| {
            signed(
                with(&base("offer", i), json!({"finalizationCommitment": f0, "slotID": slots[i], "revision": 1,
                    "offeredAt": f + 60, "keyPackageDigest": fake("package", i)})),
                i,
            )
        })
        .collect();
    let transcript = json!({"intendedManifestCommitment": i_, "boundRosterCommitment": b, "finalizationCommitment": f0,
        "routingCommitment": r0,
        "selectedOffers": sorted_by(offers.iter().map(|o| json!({"memberID": o["body"]["signerMemberID"],
            "offerCommitment": h(commitment::OFFER, o)})).collect(), |s| s["memberID"].as_str().unwrap().to_string()),
        "mlsGroupID": fid, "mlsEpoch": "1", "groupContextDigest": fake("context", n),
        "welcomeDigest": fake("welcome", n), "epochAuthenticator": fake("authenticator", n)});
    let c = h(commitment::FORMATION_CONTEXT, &transcript);
    let r = h(commitment::ROSTER_COMMITMENT, &json!({"descriptor": descriptor, "formationContextCommitment": c}));
    let mut ready = vec![];
    let mut contexts = vec![];
    for i in 0..n {
        contexts.push(json!({"formationProfile": PROFILE, "formationID": fid, "rosterCommitment": r, "memberID": mids[i]}));
        ready.push(signed(
            with(&base("ready", i), json!({"intendedManifestCommitment": i_, "rosterCommitment": r, "slotID": slots[i],
                "groupContextDigest": transcript["groupContextDigest"], "formationSigningKey": public("formation-sign", i),
                "issuedAt": f + 120, "exporterWitness": fake("exporter", i)})),
            i,
        ));
    }
    // A tampered ready statement must not verify.
    let mut bad = ready[0].clone();
    bad["body"]["rosterCommitment"] = json!(fake("wrong roster", 0));
    assert!(verify_record(&bad, &keys[0].public_key()).is_err());

    let records = json!({"manifest": manifest, "boundRoster": bound, "start": start, "descriptor": descriptor,
        "offers": offers, "transcript": transcript, "ready": ready, "exporterContexts": contexts});
    let provision = with(&descriptor, json!({"formationContextCommitment": c, "rosterCommitment": r}));
    let checkpoints = json!({"I": i_, "B": b, "F0": f0, "R0": r0, "C": c, "R": r,
        "graphDigest": digest(&raw(&records)), "ready0Signature": records["ready"][0]["signature"],
        "ready0PreimageDigest": digest(&signing_input(&records["ready"][0]["body"]).unwrap()),
        "provisionBytes": raw(&provision).len()});
    Graph { checkpoints, records }
}

// ---------------------------------------------------------------- F02A

#[test]
fn f02a_graph_checkpoints_match_frozen_vectors() {
    let vectors: Value = serde_json::from_str(F02A).unwrap();
    for n in [2usize, 3, 5, 8] {
        let g = graph(n);
        assert_eq!(g.checkpoints, vectors["checkpoints"][n.to_string()], "graph n={n}");
        // Canonical roundtrip of the large objects through the strict parser.
        for key in ["manifest", "boundRoster", "descriptor", "transcript"] {
            let bytes = raw(&g.records[key]);
            assert_eq!(parse_exact(&bytes, MAX_RECORD_BYTES).unwrap(), g.records[key]);
        }
    }
}

#[test]
fn formation_fixture_and_provision_body_match_the_two_member_graph() {
    let fixture: Value = serde_json::from_str(FORMATION_FIXTURE).unwrap();
    let g = graph(2);
    for key in ["manifest", "boundRoster", "start", "descriptor", "offers", "transcript", "ready", "exporterContexts"] {
        assert_eq!(g.records[key], fixture[key], "{key}");
    }
    assert_eq!(g.checkpoints, fixture["expected"]);
    // E04: no CircleID anywhere on the client side; group_id = FormationID.
    let fid = &g.records["manifest"]["formationID"];
    assert_eq!(&g.records["transcript"]["mlsGroupID"], fid);
    assert!(!String::from_utf8(raw(&g.records)).unwrap().contains("circleID"));
    let d = g.records["descriptor"].as_object().unwrap();
    assert_eq!(d.len(), 7, "seven-field routing descriptor");
    // The nine-field provision body (D flattened plus C and R), byte-exact.
    let provision = with(&g.records["descriptor"], json!({"formationContextCommitment": g.checkpoints["C"], "rosterCommitment": g.checkpoints["R"]}));
    assert_eq!(provision, fixture["provision"]);
    assert_eq!(raw(&provision), PROVISION_JCS);
    assert_eq!(json!({"formationID": fid, "rosterCommitment": g.checkpoints["R"]}), fixture["activation"]);
    // Draft.20 shapes (with circleID) are not admitted.
    let ready = &g.records["ready"][0];
    check_record(ready, "ready").unwrap();
    let mut old = ready.clone();
    old["body"]["circleID"] = json!(id("circle", 2));
    assert!(check_record(&old, "ready").is_err());
    check_manifest(&g.records["manifest"]).unwrap();
    assert!(check_manifest(&with(&g.records["manifest"], json!({"circleID": id("circle", 2)}))).is_err());
}

#[test]
fn pc001_qr_texts_are_the_draft23_roots() {
    // CP-PC-001 binds the code session to the exact F02B Q1/Q2 texts. The
    // code-pairing derivations themselves (CPace, HKDF, SAS, tags) are not
    // implemented in this crate (S16); this checks the shared QR layer.
    let v: Value = serde_json::from_str(PC001).unwrap();
    let p = pairing();
    let inputs = &v["inputs"];
    let (k1, q1) = qr::decode(inputs["qr1Text"].as_str().unwrap()).unwrap();
    let (k2, q2) = qr::decode(inputs["qr2Text"].as_str().unwrap()).unwrap();
    assert_eq!((k1, k2), (qr::QrKind::Init, qr::QrKind::Response));
    assert_eq!((&q1, &q2), (&p.q1, &p.q2));
    assert_eq!(inputs["qr1Text"], json!(qr::encode(&p.q1).unwrap()));
    assert_eq!(inputs["qr2Text"], json!(qr::encode(&p.q2).unwrap()));
    assert!(q1.get("circleID").is_none() && q2.get("circleID").is_none());
    assert_eq!(q2["q1Commitment"], json!(qr::q1_commitment(&q1).unwrap()));
    assert_eq!(v["qrModeQ"], json!(qr::pair_commitment(&q1, &q2).unwrap()));
    assert_ne!(v["qrModeQ"], v["expected"]["q"], "code-mode Q differs from QR-mode Q");
    // A draft.20 root (with circleID) is not admitted.
    let old = with(&q1, json!({"circleID": id("circle", 2)}));
    assert!(qr::encode(&old).is_err());
    assert!(qr::decode(&format!("CP1:{}", encode_b64url(&raw(&old)))).is_err());
}

#[test]
fn f02a_jcs_unicode_order_and_raw_rejections() {
    let vectors: Value = serde_json::from_str(F02A).unwrap();
    let sample = json!({"\u{e000}": "BMP", "\u{10000}": "supplementary", "a": "e\u{301}", "b": "\u{e9}"});
    let expected = vectors["unicodeCanonicalHex"].as_str().unwrap();
    assert_eq!(hex(&raw(&sample)), expected);
    assert_eq!(parse_exact(&unhex(expected), MAX_RECORD_BYTES).unwrap(), sample);

    let rejected = vectors["rejectedRawHex"].as_array().unwrap();
    assert_eq!(rejected.len(), 12);
    for bad in rejected {
        let bytes = unhex(bad.as_str().unwrap());
        assert!(parse_exact(&bytes, MAX_RECORD_BYTES).is_err(), "admitted {:?}", String::from_utf8_lossy(&bytes));
    }
}

#[test]
fn jcs_bounds_and_escapes() {
    // 16 levels admitted, 17 rejected; 128 items admitted, 129 rejected.
    let nest = |d: usize| format!("{}{}", "[".repeat(d), "]".repeat(d)).into_bytes();
    assert!(parse_exact(&nest(16), MAX_RECORD_BYTES).is_ok());
    assert!(parse_exact(&nest(17), MAX_RECORD_BYTES).is_err());
    let list = |k: usize| raw(&Value::Array(vec![json!(0); k]));
    assert!(parse_exact(&list(128), MAX_RECORD_BYTES).is_ok());
    assert!(parse_exact(&list(129), MAX_RECORD_BYTES).is_err());
    assert!(parse_exact(b"{}", 1).is_err());
    assert_eq!(raw(&json!("\"\\\u{8}\t\n\u{c}\r\u{1}\u{7f}")), b"\"\\\"\\\\\\b\\t\\n\\f\\r\\u0001\x7f\"".to_vec());
    assert!(canonical(&json!(9_007_199_254_740_992u64)).is_err());
    assert!(canonical(&json!(-1)).is_err());
    assert!(canonical(&json!(0.5)).is_err());
}

// ---------------------------------------------------------------- key admission

#[test]
fn x25519_admission_rejects_aliases_and_low_order_inputs() {
    let low_order = [
        "0000000000000000000000000000000000000000000000000000000000000000",
        "0100000000000000000000000000000000000000000000000000000000000000",
        "e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800",
        "5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157",
        "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    ];
    for k in low_order {
        assert!(admit_x25519_public(&unhex(k)).is_err(), "{k}");
    }
    // p, p+1 and 2^255-1 are nonminimal; any high bit is an alias.
    for k in [
        "edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    ] {
        assert!(admit_x25519_public(&unhex(k)).is_err(), "{k}");
    }
    let good = x25519_public(&seed("recipient", 0));
    assert!(admit_x25519_public(&good).is_ok());
    let mut alias = good;
    alias[31] |= 0x80;
    assert!(admit_x25519_public(&alias).is_err());
    assert!(admit_x25519_public(&good[..31]).is_err());
}

#[test]
fn ed25519_admission_rejects_identity_small_order_and_noncanonical() {
    // Identity (y = 1), a small-order point (y = 0, order 4) and a
    // noncanonical encoding of the identity (y = p + 1).
    let identity = unhex("0100000000000000000000000000000000000000000000000000000000000000");
    let order4 = unhex("0000000000000000000000000000000000000000000000000000000000000000");
    let noncanonical = unhex("eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f");
    for k in [&identity, &order4, &noncanonical] {
        assert!(admit_ed25519_public(k).is_err());
    }
    // A mixed-order point (valid key plus a torsion component) is rejected.
    use curve25519_dalek::edwards::CompressedEdwardsY;
    let valid = CompressedEdwardsY(signer("formation-sign", 0).public_key()).decompress().unwrap();
    let torsion = CompressedEdwardsY(order4.clone().try_into().unwrap()).decompress().unwrap();
    assert!(admit_ed25519_public((valid + torsion).compress().as_bytes()).is_err());
    assert!(admit_ed25519_public(&signer("formation-sign", 0).public_key()).is_ok());

    // Signatures: S >= L and a small-order R are rejected.
    let record = signer("formation-sign", 0)
        .sign_record(json!({"type": "start", "formationProfile": PROFILE}))
        .unwrap();
    let sig = decode_b64url(record["signature"].as_str().unwrap(), 64).unwrap();
    assert!(admit_signature(&sig).is_ok());
    let l = unhex("edd3f55c1a631258d69cf7a2def9de1400000000000000000000000000000010");
    let mut s_is_l = sig.clone();
    s_is_l[32..].copy_from_slice(&l);
    assert!(admit_signature(&s_is_l).is_err());
    let mut small_r = sig.clone();
    small_r[..32].copy_from_slice(&identity);
    assert!(admit_signature(&small_r).is_err());
    // S + L (same scalar mod L, noncanonical) must not verify.
    let mut s_plus_l = sig.clone();
    let mut carry = 0u16;
    for i in 0..32 {
        let v = sig[32 + i] as u16 + l[i] as u16 + carry;
        s_plus_l[32 + i] = v as u8;
        carry = v >> 8;
    }
    let mut forged = record.clone();
    forged["signature"] = json!(encode_b64url(&s_plus_l));
    assert!(verify_record(&forged, &signer("formation-sign", 0).public_key()).is_err());
    assert!(verify_record(&record, &signer("formation-sign", 0).public_key()).is_ok());
    assert!(verify_record(&record, &signer("formation-sign", 1).public_key()).is_err());
}

// ---------------------------------------------------------------- F02B

fn hpke() -> Hpke<HpkeRustCrypto> {
    Hpke::new(Mode::Base, KemAlgorithm::DhKem25519, KdfAlgorithm::HkdfSha256, AeadAlgorithm::Aes128Gcm)
}

/// RFC 9180 single-shot seal with a deterministic ephemeral IKM, built from
/// the public API: DeriveKeyPair(ikm) gives enc; the receiver context derived
/// from enc has the same key and base nonce as the sender's at sequence 0.
/// Test-only: production envelopes always use fresh randomness.
fn seal_deterministic(sk_r: &[u8], info: &[u8], aad: &[u8], pt: &[u8], ikm: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let hpke = hpke();
    let ephemeral = hpke.derive_key_pair(ikm).unwrap();
    let enc = ephemeral.public_key().as_slice().to_vec();
    let mut ctx = hpke.setup_receiver(&enc, &HpkePrivateKey::new(sk_r.to_vec()), info, None, None, None).unwrap();
    (enc.clone(), ctx.seal(aad, pt).unwrap())
}

#[test]
fn rfc9180_a11_known_answer() {
    let pk = unhex("3948cfe0ad1ddb695d780e59077195da6c56506b027329794ab02bca80815c4d");
    let sk = unhex("4612c550263fc8ad58375df3f557aac531d26850903e55a9f23f21d8534e8ac8");
    let ikm = unhex("7268600d403fce431561aef583ee1613527cff655c1343f29812e66706df3234");
    let info = unhex("4f6465206f6e2061204772656369616e2055726e");
    let aad = unhex("436f756e742d30");
    let pt = unhex("4265617574792069732074727574682c20747275746820626561757479");
    assert_eq!(x25519_public(&sk.clone().try_into().unwrap()).to_vec(), pk);
    let (enc, ct) = seal_deterministic(&sk, &info, &aad, &pt, &ikm);
    assert_eq!(hex(&enc), "37fda3567bdbd628e88668c3c8d7e97d1d1253b6d4ea6d44c150f741f1bf4431");
    assert_eq!(hex(&ct), "f938558b5d72f1a23810b4be2ab4f84331acc02fc97babc53a52ae8218a355a96d8770ac83d07bea87e13c512a");
    let opened = hpke().open(&enc, &HpkePrivateKey::new(sk), &info, &aad, &ct, None, None, None).unwrap();
    assert_eq!(opened, pt);
}

struct Pairing {
    scope: Scope,
    i_: String,
    a0: String,
    b0: String,
    q1: Value,
    q2: Value,
    transcript: String,
    records: Vec<Value>,
    envelopes: Vec<Value>,
    infos: Vec<String>,
    relay: Value,
    expires: u64,
}

fn hint(pk: &str) -> String {
    envelope::recipient_key_digest(&decode_b64url(pk, 32).unwrap()).unwrap()
}

/// wrap() of CIR-F02B-check.py with a deterministic ephemeral seed.
fn wrap(body: &Value, by: &FormationSigner, recipient_sk: &[u8; 32], scope: &Scope, ikm: &[u8]) -> (Value, String) {
    let record = by.sign_record(body.clone()).unwrap();
    let info = envelope::hpke_info(scope, body["recipientMemberID"].as_str().unwrap(),
        body["recipientKeyDigest"].as_str().unwrap(), body["envelopeID"].as_str().unwrap()).unwrap();
    let (enc, ct) = seal_deterministic(recipient_sk, &info, &[], &raw(&record), ikm);
    let env = json!({"format": "circlepost-oob-v1", "recipientKeyDigest": body["recipientKeyDigest"],
        "envelopeID": body["envelopeID"], "enc": encode_b64url(&enc), "ciphertext": encode_b64url(&ct)});
    (env, encode_b64url(&info))
}

/// Port of the pairing and relay construction in CIR-F02B-check.py.
fn pairing() -> Pairing {
    let g = graph(2);
    let m = &g.records["manifest"];
    let i_ = g.records["boundRoster"]["intendedManifestCommitment"].as_str().unwrap().to_string();
    let scope = Scope { formation_id: m["formationID"].as_str().unwrap().into() };
    let hh = m["humanIssuedAt"].as_u64().unwrap();
    let a0 = m["creatorMemberID"].as_str().unwrap().to_string();
    let bb = g.records["boundRoster"]["bindings"].as_array().unwrap().iter().find(|b| !b["invitation"].is_null()).unwrap().clone();
    let inv = &bb["invitation"];
    let old = bb["acceptance"]["body"].clone();
    let b0 = old["signerMemberID"].as_str().unwrap().to_string();
    let (ka, kb) = (signer("formation-sign", 0), signer("formation-sign", 1));
    let (ska, skb) = (seed("recipient", 0), seed("recipient", 1));
    let (pka, pkb) = (m["initiatorRecipientKey"].as_str().unwrap().to_string(), old["recipientKey"].as_str().unwrap().to_string());

    let q1 = json!({"type": "pair-qr-init", "formationProfile": PROFILE, "formationID": scope.formation_id,
        "sessionID": id("test-pair-session", 0), "slotID": old["slotID"], "intendedManifestCommitment": i_,
        "invitationCommitment": h(commitment::INVITATION, inv), "creatorMemberID": a0,
        "formationSigningKey": m["initiatorFormationSigningKey"], "recipientKey": pka, "expiresAt": hh + 1800});
    let credential = qr::credential_commitment(&b0, &old["authorizationKey"], old["mlsSignatureKey"].as_str().unwrap(),
        old["formationSigningKey"].as_str().unwrap(), old["recipientKey"].as_str().unwrap()).unwrap();
    let q2 = json!({"type": "pair-qr-response", "formationProfile": PROFILE, "formationID": scope.formation_id,
        "sessionID": q1["sessionID"], "slotID": q1["slotID"], "q1Commitment": qr::q1_commitment(&q1).unwrap(),
        "memberID": b0, "formationSigningKey": old["formationSigningKey"], "recipientKey": pkb, "credentialCommitment": credential});
    let q = qr::pair_commitment(&q1, &q2).unwrap();
    let ch_a = encode_b64url(&seed("public-challenge", 0));
    let ch_b = encode_b64url(&seed("public-challenge", 1));
    let expires = q1["expiresAt"].as_u64().unwrap();

    let mut records = vec![];
    let mut envelopes = vec![];
    let mut infos = vec![];
    let mut message = |i: usize, kind: &str, payload: Value, from_a: bool| -> Value {
        let (src, dst, key, pk, sk, spk) =
            if from_a { (&a0, &b0, &ka, &pkb, &skb, ka.public_key()) } else { (&b0, &a0, &kb, &pka, &ska, kb.public_key()) };
        let body = json!({"type": "transfer", "formationProfile": PROFILE, "formationID": scope.formation_id,
            "signerMemberID": src, "recipientMemberID": dst, "recipientKeyDigest": hint(pk), "envelopeID": id("test-envelope", i),
            "intendedManifestCommitment": i_, "issuedAt": hh + i as u64, "expiresAt": expires, "kind": kind, "payload": payload});
        let (env, info) = wrap(&body, key, sk, &scope, &seed("public-hpke-ephemeral", i));
        // Open with the production code path and verify the transfer.
        let rec = envelope::open(&raw(&env), &scope, &Recipient { member_id: dst, private_key: sk }).unwrap();
        envelope::verify_transfer(&rec, src, &spk, &i_, hh + i as u64).unwrap();
        assert_eq!(rec, key.sign_record(body).unwrap());
        records.push(rec.clone());
        envelopes.push(env);
        infos.push(info);
        rec
    };
    let x = message(1, "pair-challenge", json!({"qrCommitment": q, "challenge": ch_a, "manifest": m, "invitation": inv}), true);
    let y = message(2, "pair-response", json!({"qrCommitment": q, "challengeCommitment": h(commitment::TRANSFER, &x),
        "echo": ch_a, "challenge": ch_b}), false);
    let z = message(3, "pair-confirm", json!({"qrCommitment": q, "responseCommitment": h(commitment::TRANSFER, &y), "echo": ch_b}), true);
    let transcript = qr::pairing_transcript_digest(&q, &x, &y, &z).unwrap();
    let accept = kb.sign_record(with(&old, json!({"pairingTranscriptDigest": transcript, "acceptedAt": hh + 4}))).unwrap();
    let attest = ka.sign_record(with(&bb["attestation"]["body"],
        json!({"acceptanceCommitment": h(commitment::ACCEPTANCE, &accept), "boundAt": hh + 5}))).unwrap();
    message(4, "acceptance", accept, false);
    message(5, "attestation", attest, true);

    // Three-member graph: the creator rewraps member 1's unchanged ready for member 2.
    let g3 = graph(3);
    let m3 = &g3.records["manifest"];
    let i3 = g3.records["boundRoster"]["intendedManifestCommitment"].as_str().unwrap();
    let scope3 = Scope { formation_id: m3["formationID"].as_str().unwrap().into() };
    let r1 = g3.records["ready"][1].clone();
    let dst = g3.records["ready"][2]["body"]["signerMemberID"].as_str().unwrap();
    let sk2 = seed("recipient", 2);
    let now = g3.records["start"]["body"]["issuedAt"].as_u64().unwrap() + 120;
    let body3 = json!({"type": "transfer", "formationProfile": PROFILE, "formationID": scope3.formation_id,
        "signerMemberID": m3["creatorMemberID"], "recipientMemberID": dst, "recipientKeyDigest": hint(&recipient_public(2)),
        "envelopeID": id("relay-envelope", 0), "intendedManifestCommitment": i3, "issuedAt": now,
        "expiresAt": g3.records["start"]["body"]["expiresAt"], "kind": "readiness", "payload": r1});
    let (relay_env, _) = wrap(&body3, &ka, &sk2, &scope3, &seed("relay-ephemeral", 0));
    let rr = envelope::open(&raw(&relay_env), &scope3, &Recipient { member_id: dst, private_key: &sk2 }).unwrap();
    envelope::verify_transfer(&rr, m3["creatorMemberID"].as_str().unwrap(), &ka.public_key(), i3, now).unwrap();
    assert_eq!(rr["body"]["payload"], r1);
    verify_record(&rr["body"]["payload"], &kb.public_key()).unwrap();
    let relay = json!({"transfer": rr, "envelope": relay_env, "originalReady": r1});

    Pairing { scope, i_, a0, b0, q1, q2, transcript, records, envelopes, infos, relay, expires }
}

#[test]
fn f02b_pairing_transfers_and_relay_match_frozen_vectors() {
    let v: Value = serde_json::from_str(F02B).unwrap();
    let p = pairing();

    let qr1 = qr::encode(&p.q1).unwrap();
    let qr2 = qr::encode(&p.q2).unwrap();
    assert_eq!(qr1, v["qr1Text"].as_str().unwrap());
    assert_eq!(qr2, v["qr2Text"].as_str().unwrap());
    assert_eq!(qr::decode(&qr1).unwrap(), (qr::QrKind::Init, p.q1.clone()));
    assert_eq!(qr::decode(&qr2).unwrap(), (qr::QrKind::Response, p.q2.clone()));
    assert_eq!(p.transcript, v["transcriptCommitment"].as_str().unwrap());

    let transfer_digests: Vec<String> = p.records.iter().map(|r| digest(&raw(r))).collect();
    let envelope_digests: Vec<String> = p.envelopes.iter().map(|e| digest(&raw(e))).collect();
    assert_eq!(json!(transfer_digests), v["transferDigests"]);
    assert_eq!(json!(envelope_digests), v["envelopeDigests"]);
    assert_eq!(digest(&raw(&p.relay)), v["relayDigest"].as_str().unwrap());

    let ka = &v["knownAnswer"];
    assert_eq!(p.infos[2], ka["infoBase64"].as_str().unwrap());
    assert_eq!(hex(&seed("recipient", 1)), ka["recipientPrivateKeyHex"].as_str().unwrap());
    assert_eq!(hex(&seed("public-hpke-ephemeral", 3)), ka["ephemeralIKMHex"].as_str().unwrap());
    assert_eq!(encode_b64url(&raw(&p.records[2])), ka["signedPlaintextBase64"].as_str().unwrap());
    assert_eq!(p.envelopes[2], ka["envelope"]);

    let fixture = json!({"status": "REVIEW_ONLY_PUBLIC_TEST_KEYS_SYNTHETIC_MLS", "rfc9180": "A.1.1 sequence 0",
        "qr1": p.q1, "qr2": p.q2, "qr1Text": qr1, "qr2Text": qr2, "transcriptCommitment": p.transcript,
        "transfers": p.records, "envelopes": p.envelopes, "infoBase64": p.infos, "relay": p.relay,
        "negativeIDs": v["negativeIDs"]});
    assert_eq!(digest(&raw(&fixture)), v["fullFixtureDigest"].as_str().unwrap());
}

#[test]
fn f02b_known_answer_envelope_opens() {
    let v: Value = serde_json::from_str(F02B).unwrap();
    let ka = &v["knownAnswer"];
    let p = pairing();
    let sk: [u8; 32] = unhex(ka["recipientPrivateKeyHex"].as_str().unwrap()).try_into().unwrap();
    let record = envelope::open(&raw(&ka["envelope"]), &p.scope, &Recipient { member_id: &p.b0, private_key: &sk }).unwrap();
    assert_eq!(encode_b64url(&raw(&record)), ka["signedPlaintextBase64"].as_str().unwrap());
    envelope::verify_transfer(&record, &p.a0, &signer("formation-sign", 0).public_key(), &p.i_, p.q1["expiresAt"].as_u64().unwrap() - 1).unwrap();
}

#[test]
fn f02b_envelope_negatives_are_rejected() {
    let v: Value = serde_json::from_str(F02B).unwrap();
    let p = pairing();
    let e = &p.envelopes[0];
    let b = &p.records[0]["body"];
    let (ska, skb) = (seed("recipient", 0), seed("recipient", 1));
    let pka = signer("formation-sign", 0).public_key();
    let pkb = signer("formation-sign", 1).public_key();
    let hh = p.q1["expiresAt"].as_u64().unwrap() - 1800;

    // good() of CIR-F02B-check.py: open, then verify signer, key, I and time.
    let good = |env: &Value, scope: &Scope, recipient: &str, sk: &[u8; 32], signer_id: &str, pk: &[u8], i_: &str, now: u64| {
        let rec = envelope::open(&raw(env), scope, &Recipient { member_id: recipient, private_key: sk })?;
        envelope::verify_transfer(&rec, signer_id, pk, i_, now)
    };
    assert!(good(e, &p.scope, &p.b0, &skb, &p.a0, &pka, &p.i_, hh + 1).is_ok());

    let flip = |field: &str, f: &dyn Fn(Vec<u8>) -> Vec<u8>| {
        let mut out = e.clone();
        let bytes = circle_mls_decode(out[field].as_str().unwrap());
        out[field] = json!(encode_b64url(&f(bytes)));
        out
    };
    let wrong_formation = Scope { formation_id: id("wrong-formation", 0) };
    let outsider = signer("outsider", 0);
    let (outsider_env, _) = wrap(b, &outsider, &skb, &p.scope, &seed("negative-ephemeral", 0));

    let info0 = circle_mls_decode(&p.infos[0]);
    let direct_wrong_key = hpke().open(&circle_mls_decode(e["enc"].as_str().unwrap()), &HpkePrivateKey::new(ska.to_vec()), &info0, &[],
        &circle_mls_decode(e["ciphertext"].as_str().unwrap()), None, None, None);

    let negatives: Vec<(&str, bool)> = vec![
        ("wrong-hpke-private-key", direct_wrong_key.is_err()),
        ("wrong-recipient-key", good(e, &p.scope, &p.b0, &ska, &p.a0, &pka, &p.i_, hh + 1).is_err()),
        ("wrong-formation-info", good(e, &wrong_formation, &p.b0, &skb, &p.a0, &pka, &p.i_, hh + 1).is_err()),
        ("wrong-recipient-member", good(e, &p.scope, &p.a0, &skb, &p.a0, &pka, &p.i_, hh + 1).is_err()),
        ("wrong-envelope-id", good(&with(e, json!({"envelopeID": id("wrong-envelope", 0)})), &p.scope, &p.b0, &skb, &p.a0, &pka, &p.i_, hh + 1).is_err()),
        ("wrong-recipient-hint", good(&with(e, json!({"recipientKeyDigest": hint(&recipient_public(0))})), &p.scope, &p.b0, &skb, &p.a0, &pka, &p.i_, hh + 1).is_err()),
        ("ciphertext-bitflip", good(&flip("ciphertext", &|mut c| { c[0] ^= 1; c }), &p.scope, &p.b0, &skb, &p.a0, &pka, &p.i_, hh + 1).is_err()),
        ("enc-bitflip", good(&flip("enc", &|mut c| { c[0] ^= 1; c }), &p.scope, &p.b0, &skb, &p.a0, &pka, &p.i_, hh + 1).is_err()),
        ("truncated-ciphertext", good(&flip("ciphertext", &|mut c| { c.pop(); c }), &p.scope, &p.b0, &skb, &p.a0, &pka, &p.i_, hh + 1).is_err()),
        ("wrong-expected-signer", good(e, &p.scope, &p.b0, &skb, &p.b0, &pka, &p.i_, hh + 1).is_err()),
        ("wrong-signature-key", good(e, &p.scope, &p.b0, &skb, &p.a0, &pkb, &p.i_, hh + 1).is_err()),
        ("wrong-I", good(e, &p.scope, &p.b0, &skb, &p.a0, &pka, &digest(b"wrong-I"), hh + 1).is_err()),
        ("expiry-equality", good(e, &p.scope, &p.b0, &skb, &p.a0, &pka, &p.i_, p.expires).is_err()),
        ("outsider-valid-hpke", good(&outsider_env, &p.scope, &p.b0, &skb, &p.a0, &pka, &p.i_, hh + 1).is_err()),
    ];
    // The outsider envelope really opens: only the signer check rejects it.
    assert!(envelope::open(&raw(&outsider_env), &p.scope, &Recipient { member_id: &p.b0, private_key: &skb }).is_ok());

    let ids: Vec<&str> = negatives.iter().map(|(n, _)| *n).collect();
    let frozen: Vec<&str> = v["negativeIDs"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
    assert_eq!(ids, frozen[..14].to_vec(), "envelope negatives follow the frozen order");
    for (name, rejected) in negatives {
        assert!(rejected, "negative accepted: {name}");
    }
}

#[test]
fn envelope_outer_shape_and_bounds() {
    let p = pairing();
    let skb = seed("recipient", 1);
    let open = |env: &Value| envelope::open(&raw(env), &p.scope, &Recipient { member_id: &p.b0, private_key: &skb });
    let e = &p.envelopes[0];
    assert!(open(e).is_ok());
    // Extra field, wrong format, noncanonical bytes, low-order enc.
    assert!(open(&with(e, json!({"nonce": "AA"}))).is_err());
    assert!(open(&with(e, json!({"format": "cir-oob-v2"}))).is_err());
    let mut spaced = raw(e);
    spaced.insert(1, b' ');
    assert!(envelope::open(&spaced, &p.scope, &Recipient { member_id: &p.b0, private_key: &skb }).is_err());
    assert!(open(&with(e, json!({"enc": encode_b64url(&[0u8; 32])}))).is_err());
    assert!(open(&with(e, json!({"ciphertext": encode_b64url(&[0u8; 15])}))).is_err());
}

#[test]
fn production_seal_roundtrips_with_fresh_randomness() {
    let p = pairing();
    let ka = signer("formation-sign", 0);
    let skb = seed("recipient", 1);
    let mut body = p.records[2]["body"].clone();
    body["envelopeID"] = json!(envelope::new_envelope_id(&mut OsRng));
    let record = ka.sign_record(body).unwrap();
    let pkb = x25519_public(&skb);
    let first = envelope::seal(&record, &pkb, &p.scope).unwrap();
    let second = envelope::seal(&record, &pkb, &p.scope).unwrap();
    assert_ne!(first["enc"], second["enc"], "each envelope uses a fresh HPKE context");
    for env in [first, second] {
        let opened = envelope::open(&raw(&env), &p.scope, &Recipient { member_id: &p.b0, private_key: &skb }).unwrap();
        assert_eq!(opened, record);
    }
    // A body addressed to another key is refused before sealing.
    assert!(envelope::seal(&record, &x25519_public(&seed("recipient", 0)), &p.scope).is_err());
    // Unknown kind or extra payload field fails the closed transfer shape.
    let mut bad = record.clone();
    bad["body"]["kind"] = json!("rename");
    assert!(envelope::check_transfer(&bad).is_err());
    let mut extra = record.clone();
    extra["body"]["payload"]["note"] = json!("x");
    assert!(envelope::check_transfer(&extra).is_err());
}

#[test]
fn qr_decode_rejects_noncanonical_and_foreign_texts() {
    let p = pairing();
    let text = qr::encode(&p.q1).unwrap();
    assert!(qr::decode(&text.replacen("CP1:", "cp1:", 1)).is_err());
    assert!(qr::decode(&format!("{text}=")).is_err());
    assert!(qr::decode(&format!("{text} ")).is_err());
    assert!(qr::decode(&format!("CP1:{}", encode_b64url(b"{\"type\":\"pair-qr-init\"}"))).is_err());
    let mut extra = p.q1.clone();
    extra["label"] = json!("Anna");
    assert!(qr::encode(&extra).is_err());
    let mut low_order = p.q1.clone();
    low_order["recipientKey"] = json!(encode_b64url(&[0u8; 32]));
    assert!(qr::encode(&low_order).is_err());
    let spaced = format!("CP1:{}", encode_b64url(&serde_json::to_vec_pretty(&p.q1).unwrap()));
    assert!(qr::decode(&spaced).is_err());
    assert!(qr::decode(&format!("CP1:{}", "A".repeat(2044))).is_err());
}

// ---------------------------------------------------------------- helpers

fn circle_mls_decode(text: &str) -> Vec<u8> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    URL_SAFE_NO_PAD.decode(text).unwrap()
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}
