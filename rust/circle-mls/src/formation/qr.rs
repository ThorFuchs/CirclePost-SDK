//! The two closed QR roots of CDA-FP-001 §3.4. A QR text is ASCII "CIR1:"
//! followed by canonical unpadded base64url of the exact JCS UTF-8 object.
//! QR records are public bootstrap data, never membership credentials.

use serde_json::{json, Value};

use super::commitment::{commit, PAIR_CREDENTIALS, QR_INIT};
use super::jcs::{canonical, parse_exact};
use super::keys::{admit_ed25519_public, admit_x25519_public};
use super::{decode_b64url_range, invalid, Closed, PROFILE};
use crate::error::Result;
use crate::profile::encode_b64url;

pub const PREFIX: &str = "CIR1:";
/// Maximum QR text length in bytes.
pub const MAX_TEXT_BYTES: usize = 2048;

const INIT_FIELDS: [&str; 12] = [
    "type",
    "formationProfile",
    "circleID",
    "formationID",
    "sessionID",
    "slotID",
    "intendedManifestCommitment",
    "invitationCommitment",
    "creatorMemberID",
    "formationSigningKey",
    "recipientKey",
    "expiresAt",
];

const RESPONSE_FIELDS: [&str; 11] = [
    "type",
    "formationProfile",
    "circleID",
    "formationID",
    "sessionID",
    "slotID",
    "q1Commitment",
    "memberID",
    "formationSigningKey",
    "recipientKey",
    "credentialCommitment",
];

/// Q1 (pair-qr-init) or Q2 (pair-qr-response).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrKind {
    Init,
    Response,
}

/// Checks the closed shape, exact encodings and key admission of a QR root.
pub fn check(value: &Value) -> Result<QrKind> {
    let kind = match value.get("type").and_then(Value::as_str) {
        Some("pair-qr-init") => QrKind::Init,
        Some("pair-qr-response") => QrKind::Response,
        _ => return Err(invalid("unknown QR root")),
    };
    let o = Closed::new(value, if kind == QrKind::Init { &INIT_FIELDS } else { &RESPONSE_FIELDS })?;
    o.constant("formationProfile", PROFILE)?;
    for id in ["circleID", "formationID", "sessionID", "slotID"] {
        o.bytes(id, 16)?;
    }
    admit_ed25519_public(&o.bytes("formationSigningKey", 32)?)?;
    admit_x25519_public(&o.bytes("recipientKey", 32)?)?;
    match kind {
        QrKind::Init => {
            o.bytes("intendedManifestCommitment", 32)?;
            o.bytes("invitationCommitment", 32)?;
            o.bytes("creatorMemberID", 16)?;
            o.time("expiresAt")?;
        }
        QrKind::Response => {
            o.bytes("q1Commitment", 32)?;
            o.bytes("memberID", 16)?;
            o.bytes("credentialCommitment", 32)?;
        }
    }
    Ok(kind)
}

/// Encodes a checked QR root as its exact text.
pub fn encode(value: &Value) -> Result<String> {
    check(value)?;
    let text = format!("{PREFIX}{}", encode_b64url(&canonical(value)?));
    if text.len() > MAX_TEXT_BYTES {
        return Err(invalid("QR text exceeds 2048 bytes"));
    }
    Ok(text)
}

/// Decodes and checks a scanned QR text. No normalization: the text must be
/// exactly what [`encode`] produces.
pub fn decode(text: &str) -> Result<(QrKind, Value)> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(invalid("QR text exceeds 2048 bytes"));
    }
    let payload = text.strip_prefix(PREFIX).ok_or_else(|| invalid("not a CIR1 QR text"))?;
    let bytes = decode_b64url_range(payload, 2, MAX_TEXT_BYTES)?;
    let value = parse_exact(&bytes, MAX_TEXT_BYTES)?;
    Ok((check(&value)?, value))
}

/// H("CIR/async/1/qr-init", Q1): the Q2 link to Q1.
pub fn q1_commitment(q1: &Value) -> Result<String> {
    commit(QR_INIT, q1)
}

/// credentialCommitment = H("CIR/async/1/pair-credentials", bundle) over
/// {memberID, authorizationKey, mlsSignatureKey, formationSigningKey, recipientKey}.
pub fn credential_commitment(
    member_id: &str,
    authorization_key: &Value,
    mls_signature_key: &str,
    formation_signing_key: &str,
    recipient_key: &str,
) -> Result<String> {
    commit(
        PAIR_CREDENTIALS,
        &json!({
            "memberID": member_id,
            "authorizationKey": authorization_key,
            "mlsSignatureKey": mls_signature_key,
            "formationSigningKey": formation_signing_key,
            "recipientKey": recipient_key,
        }),
    )
}

/// Q = H("CIR/async/1/pair-qr", {q1, q2}) once both observations are pinned.
pub fn pair_commitment(q1: &Value, q2: &Value) -> Result<String> {
    commit(super::commitment::PAIR_QR, &json!({ "q1": q1, "q2": q2 }))
}

/// pairingTranscriptDigest over Q and the three exact signed pairing
/// transfer wrappers (§3.5).
pub fn pairing_transcript_digest(q: &str, challenge: &Value, response: &Value, confirm: &Value) -> Result<String> {
    use super::commitment::{PAIR_TRANSCRIPT, TRANSFER};
    commit(
        PAIR_TRANSCRIPT,
        &json!({
            "qrCommitment": q,
            "challengeCommitment": commit(TRANSFER, challenge)?,
            "responseCommitment": commit(TRANSFER, response)?,
            "confirmCommitment": commit(TRANSFER, confirm)?,
        }),
    )
}
