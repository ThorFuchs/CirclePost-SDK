//! The cir-oob-v1 protected envelope (CDA-FP-001 §5.1): RFC 9180 single-shot
//! Base mode, DHKEM(X25519, HKDF-SHA256) / HKDF-SHA256 / AES-128-GCM, empty
//! AAD, over the exact JCS bytes of a signed transfer record.
//!
//! HPKE Base gives confidentiality to the recipient only. Sender
//! authentication is the transfer signature, which the caller verifies with
//! [`verify_transfer`] against the pinned key of the authorized signer.

use hpke_rs::hpke_types::{AeadAlgorithm, KdfAlgorithm, KemAlgorithm};
use hpke_rs::rustcrypto::HpkeRustCrypto;
use hpke_rs::{Hpke, HpkePrivateKey, HpkePublicKey, Mode};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::commitment::{digest, preimage, HPKE_INFO};
use super::jcs::{canonical, parse_exact};
use super::keys::{admit_x25519_public, random_bytes, verify_record, x25519_public};
use super::{decode_b64url_range, invalid, Closed, PROFILE};
use crate::error::{CircleMlsError, Result};
use crate::profile::{decode_b64url, encode_b64url};

pub const FORMAT: &str = "cir-oob-v1";
/// Signed transfer plaintext ceiling.
pub const MAX_PLAINTEXT_BYTES: usize = 262_144;
/// Decoded ciphertext bounds (plaintext plus the 16-octet tag).
pub const MIN_CIPHERTEXT_BYTES: usize = 16;
pub const MAX_CIPHERTEXT_BYTES: usize = 262_160;
/// Outer canonical JSON ceiling.
pub const MAX_ENVELOPE_BYTES: usize = 360_448;
/// Exact HPKE info ceiling.
pub const MAX_INFO_BYTES: usize = 1024;

const ENVELOPE_FIELDS: [&str; 5] = ["format", "recipientKeyDigest", "envelopeID", "enc", "ciphertext"];

const TRANSFER_FIELDS: [&str; 13] = [
    "type",
    "formationProfile",
    "circleID",
    "formationID",
    "signerMemberID",
    "recipientMemberID",
    "recipientKeyDigest",
    "envelopeID",
    "intendedManifestCommitment",
    "issuedAt",
    "expiresAt",
    "kind",
    "payload",
];

/// The ten transfer kinds and the closed field set of each payload (§5.2).
/// Wrapped F02A records (acceptance, attestation, readiness) are `{body,
/// signature}`; their inner records are verified on their own.
const KINDS: [(&str, &[&str]); 10] = [
    ("pair-challenge", &["qrCommitment", "challenge", "manifest", "invitation"]),
    ("pair-response", &["qrCommitment", "challengeCommitment", "echo", "challenge"]),
    ("pair-confirm", &["qrCommitment", "responseCommitment", "echo"]),
    ("acceptance", &["body", "signature"]),
    ("attestation", &["body", "signature"]),
    ("finalization-start", &["boundRoster", "start"]),
    ("keypackage-offer", &["offer", "keyPackage"]),
    (
        "initial-group",
        &[
            "finalizationCommitment",
            "selectedPackages",
            "welcome",
            "groupContextDigest",
            "formationContextCommitment",
            "rosterCommitment",
        ],
    ),
    ("readiness", &["body", "signature"]),
    ("abort", &["finalizationCommitment", "rosterCommitment"]),
];

fn hpke() -> Hpke<HpkeRustCrypto> {
    Hpke::new(Mode::Base, KemAlgorithm::DhKem25519, KdfAlgorithm::HkdfSha256, AeadAlgorithm::Aes128Gcm)
}

/// recipientKeyDigest = BASE64URL(SHA-256(admitted raw recipient key)).
pub fn recipient_key_digest(recipient_key: &[u8]) -> Result<String> {
    Ok(digest(&admit_x25519_public(recipient_key)?))
}

/// The routing scope a recipient reconstructs from its own pinned state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub circle_id: String,
    pub formation_id: String,
}

/// Exact info bytes:
/// ASCII("CIR/async/1/hpke-info") || NUL || JCS_UTF8(hpkeInfo).
pub fn hpke_info(scope: &Scope, recipient_member_id: &str, recipient_key_digest: &str, envelope_id: &str) -> Result<Vec<u8>> {
    let info = preimage(
        HPKE_INFO,
        &json!({
            "format": FORMAT,
            "formationProfile": PROFILE,
            "circleID": scope.circle_id,
            "formationID": scope.formation_id,
            "recipientMemberID": recipient_member_id,
            "recipientKeyDigest": recipient_key_digest,
            "envelopeID": envelope_id,
        }),
    )?;
    if info.len() > MAX_INFO_BYTES {
        return Err(invalid("HPKE info exceeds 1024 bytes"));
    }
    Ok(info)
}

/// A fresh 16-octet envelope identifier.
pub fn new_envelope_id() -> Result<String> {
    Ok(encode_b64url(&random_bytes::<16>()?))
}

/// Checks the closed transfer record shape: `{body, signature}` with the
/// thirteen-field body, exact encodings, a known kind and its closed payload.
pub fn check_transfer(record: &Value) -> Result<()> {
    let wrapper = Closed::new(record, &["body", "signature"])?;
    wrapper.bytes("signature", 64)?;
    let body = Closed::new(wrapper.get("body"), &TRANSFER_FIELDS)?;
    body.constant("type", "transfer")?;
    body.constant("formationProfile", PROFILE)?;
    for id in ["circleID", "formationID", "signerMemberID", "recipientMemberID", "envelopeID"] {
        body.bytes(id, 16)?;
    }
    body.bytes("recipientKeyDigest", 32)?;
    body.bytes("intendedManifestCommitment", 32)?;
    body.time("issuedAt")?;
    body.time("expiresAt")?;
    let kind = body.str("kind")?;
    let (_, fields) = KINDS.iter().find(|(k, _)| *k == kind).ok_or_else(|| invalid("unknown transfer kind"))?;
    Closed::new(body.get("payload"), fields)?;
    Ok(())
}

/// Seals a signed transfer record to the recipient key its body names, with a
/// fresh HPKE context. Returns the canonical envelope object.
pub fn seal(record: &Value, recipient_key: &[u8], scope: &Scope) -> Result<Value> {
    check_transfer(record)?;
    let body = &record["body"];
    let hint = recipient_key_digest(recipient_key)?;
    let field = |name: &str| body[name].as_str().unwrap_or_default();
    if field("recipientKeyDigest") != hint || field("circleID") != scope.circle_id || field("formationID") != scope.formation_id {
        return Err(invalid("transfer body does not match the recipient scope"));
    }
    let plaintext = canonical(record)?;
    if plaintext.len() > MAX_PLAINTEXT_BYTES {
        return Err(invalid("signed transfer exceeds 262144 bytes"));
    }
    let envelope_id = field("envelopeID");
    let info = hpke_info(scope, field("recipientMemberID"), &hint, envelope_id)?;
    let (enc, ciphertext) = hpke()
        .seal(&HpkePublicKey::new(recipient_key.to_vec()), &info, &[], &plaintext, None, None, None)
        .map_err(|_| CircleMlsError::Engine("HPKE seal failed".into()))?;
    // Our own ephemeral key must pass the same admission the recipient applies.
    admit_x25519_public(&enc)?;
    Ok(json!({
        "format": FORMAT,
        "recipientKeyDigest": hint,
        "envelopeID": envelope_id,
        "enc": encode_b64url(&enc),
        "ciphertext": encode_b64url(&ciphertext),
    }))
}

/// The local recipient: its member ID and raw X25519 private key.
pub struct Recipient<'a> {
    pub member_id: &'a str,
    pub private_key: &'a [u8; 32],
}

/// Opens envelope bytes for one locally known recipient. Enforces the outer
/// ceilings, exact encodings and key admission before decryption, and the
/// exact canonical bytes, closed transfer shape and inner/outer agreement
/// after it. The record's signature is NOT verified here: call
/// [`verify_transfer`] with the pinned key of the authorized signer.
pub fn open(bytes: &[u8], scope: &Scope, recipient: &Recipient) -> Result<Value> {
    let envelope = parse_exact(bytes, MAX_ENVELOPE_BYTES)?;
    let o = Closed::new(&envelope, &ENVELOPE_FIELDS)?;
    o.constant("format", FORMAT)?;
    let hint = o.str("recipientKeyDigest")?;
    o.bytes("recipientKeyDigest", 32)?;
    let envelope_id = o.str("envelopeID")?;
    o.bytes("envelopeID", 16)?;
    let enc = admit_x25519_public(&o.bytes("enc", 32)?)?;
    let ciphertext = decode_b64url_range(o.str("ciphertext")?, MIN_CIPHERTEXT_BYTES, MAX_CIPHERTEXT_BYTES)?;

    let own_key = x25519_public(recipient.private_key);
    if recipient_key_digest(&own_key)? != hint {
        return Err(invalid("envelope is not for this recipient key"));
    }
    let info = hpke_info(scope, recipient.member_id, hint, envelope_id)?;
    let private_key = HpkePrivateKey::new(recipient.private_key.to_vec());
    let plaintext = Zeroizing::new(
        hpke()
            .open(&enc, &private_key, &info, &[], &ciphertext, None, None, None)
            .map_err(|_| invalid("envelope does not open"))?,
    );

    let record = parse_exact(&plaintext, MAX_PLAINTEXT_BYTES)?;
    check_transfer(&record)?;
    let body = &record["body"];
    let agrees = body["circleID"] == scope.circle_id.as_str()
        && body["formationID"] == scope.formation_id.as_str()
        && body["recipientMemberID"] == recipient.member_id
        && body["recipientKeyDigest"] == hint
        && body["envelopeID"] == envelope_id;
    if !agrees {
        return Err(invalid("transfer body does not match its envelope"));
    }
    Ok(record)
}

/// Verifies an opened transfer against the expected authorized signer, its
/// pinned formation key, the intended manifest commitment and the local time
/// (issuedAt <= now < expiresAt). Phase, kind authority and lifecycle remain
/// the state machine's checks.
pub fn verify_transfer(record: &Value, signer_member_id: &str, signer_key: &[u8], intended_manifest_commitment: &str, now: u64) -> Result<()> {
    check_transfer(record)?;
    let body = &record["body"];
    let issued = body["issuedAt"].as_u64().unwrap_or(u64::MAX);
    let expires = body["expiresAt"].as_u64().unwrap_or(0);
    if body["signerMemberID"] != signer_member_id
        || body["intendedManifestCommitment"] != intended_manifest_commitment
        || !(issued <= now && now < expires)
    {
        return Err(invalid("transfer scope, signer or time not admitted"));
    }
    decode_b64url(signer_member_id, 16)?;
    verify_record(record, signer_key)
}
