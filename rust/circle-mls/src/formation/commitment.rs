//! Domain-separated commitments (CDA-FP-001 §4.2):
//! H(label, object) = BASE64URL(SHA-256(ASCII(label) || 0x00 || JCS_UTF8(object))).

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::jcs::canonical;
use crate::error::{CircleMlsError, Result};
use crate::profile::encode_b64url;

pub const INTENDED_MANIFEST: &str = "CIR/async/1/intended-manifest";
pub const INVITATION: &str = "CIR/async/1/invitation";
pub const ACCEPTANCE: &str = "CIR/async/1/acceptance";
pub const BOUND_ROSTER: &str = "CIR/async/1/bound-roster";
pub const FINALIZATION_START: &str = "CIR/async/1/finalization-start";
pub const OFFER: &str = "CIR/async/1/offer";
pub const ROUTING_ROSTER: &str = "CDA/1/routing-roster";
pub const FORMATION_CONTEXT: &str = "CIR/async/1/formation-context";
pub const ROSTER_COMMITMENT: &str = "CDA/1/roster-commitment";
pub const QR_INIT: &str = "CIR/async/1/qr-init";
pub const PAIR_CREDENTIALS: &str = "CIR/async/1/pair-credentials";
pub const PAIR_QR: &str = "CIR/async/1/pair-qr";
pub const TRANSFER: &str = "CIR/async/1/transfer";
pub const PAIR_TRANSCRIPT: &str = "CIR/async/1/pair-transcript";
pub const HPKE_INFO: &str = "CIR/async/1/hpke-info";

/// The six signed F02A record types plus the transfer wrapper (§2.2, §5.1).
pub const SIGNED_TYPES: [&str; 7] = ["invite", "accept", "attest", "start", "offer", "ready", "transfer"];

/// BASE64URL(SHA-256(bytes)).
pub fn digest(bytes: &[u8]) -> String {
    encode_b64url(&Sha256::digest(bytes))
}

/// ASCII(label) || 0x00 || JCS_UTF8(value).
pub fn preimage(label: &str, value: &Value) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(label.len() + 64);
    out.extend_from_slice(label.as_bytes());
    out.push(0);
    out.extend_from_slice(&canonical(value)?);
    Ok(out)
}

/// H(label, value).
pub fn commit(label: &str, value: &Value) -> Result<String> {
    Ok(digest(&preimage(label, value)?))
}

/// The Ed25519 signing input of a signed record body:
/// ASCII("CIR/async/1/sign/" + body.type) || 0x00 || JCS_UTF8(body).
pub fn signing_input(body: &Value) -> Result<Vec<u8>> {
    let kind = body
        .get("type")
        .and_then(Value::as_str)
        .filter(|t| SIGNED_TYPES.contains(t))
        .ok_or_else(|| CircleMlsError::InvalidInput("unknown signed record type".into()))?;
    preimage(&format!("CIR/async/1/sign/{kind}"), body)
}
