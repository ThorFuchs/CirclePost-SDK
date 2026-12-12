//! CP-MLS-001 (circlepost-mls-v1) constants, group configuration, canonical
//! encodings and the exact log authenticated_data.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use openmls::prelude::*;

use crate::error::{CircleMlsError, Result};

/// The exact CirclePost edition this engine implements: formation under
/// `/v1/formations/{formationID}`, provider-assigned CircleIDs, MLS
/// group_id = FormationID (erratum E04). Editions compare by exact equality,
/// with no fallback (CP-0001 §3.3).
pub const CIRCLEPOST_EDITION: &str = "0.1.0-draft.23";

/// [`CIRCLEPOST_EDITION`] for the bindings, so platform code can check that its own
/// discovery constant equals the core's.
#[uniffi::export]
pub fn circlepost_edition() -> String {
    CIRCLEPOST_EDITION.to_string()
}

/// The only admitted suite: MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519.
pub const SUITE: Ciphersuite = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;
/// Readiness exporter label (CP-FP-001 §5.4.1).
pub const READINESS_LABEL: &str = "CirclePost/formation/1/readiness";
/// Complete serialized record bound (CP-RL-001, CP-MLS-001 §3).
pub const MAX_RECORD_BYTES: usize = 65_536;
/// KeyPackage lifetime bound (CP-MLS-001 §2).
pub const MAX_KEY_PACKAGE_LIFETIME: u64 = 86_400;
/// Generated records per sender lane per epoch, abandoned ones included (§6).
pub const MAX_RECORDS_PER_LANE: u64 = 4_096;
/// Forward generation steps from the last verified own echo (§9).
pub const MAX_FORWARD_STEPS: u64 = 1_024;
/// Assignable CirclePost sequences end one below the reserved floor value.
pub const MAX_SEQUENCE: u64 = u64::MAX - 1;

fn ratchet() -> SenderRatchetConfiguration {
    // Zero skipped-key cache (ordered lane), bounded forward distance.
    SenderRatchetConfiguration::new(0, MAX_FORWARD_STEPS as u32)
}

pub(crate) fn create_config() -> MlsGroupCreateConfig {
    MlsGroupCreateConfig::builder()
        .ciphersuite(SUITE)
        .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
        .max_past_epochs(0)
        .sender_ratchet_configuration(ratchet())
        .use_ratchet_tree_extension(true)
        .build()
}

pub(crate) fn join_config() -> MlsGroupJoinConfig {
    MlsGroupJoinConfig::builder()
        .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
        .max_past_epochs(0)
        .sender_ratchet_configuration(ratchet())
        .use_ratchet_tree_extension(true)
        .build()
}

/// Decodes a canonical unpadded base64url string of exactly `len` octets.
pub fn decode_b64url(text: &str, len: usize) -> Result<Vec<u8>> {
    let bytes = URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| CircleMlsError::InvalidInput(format!("not base64url: {text}")))?;
    if bytes.len() != len || URL_SAFE_NO_PAD.encode(&bytes) != text {
        return Err(CircleMlsError::InvalidInput(format!("noncanonical {len}-octet value: {text}")));
    }
    Ok(bytes)
}

pub fn encode_b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// A 16-octet CirclePost identifier (CircleID, FormationID, MemberID) as raw bytes.
pub fn identifier(text: &str) -> Result<[u8; 16]> {
    let v = decode_b64url(text, 16)?;
    Ok(v.try_into().expect("length checked"))
}

/// Validates an `m1.<UTC Unix second>.<22 base64url>` MessageID (CP-RT-001).
pub fn check_message_id(text: &str) -> Result<()> {
    let parts: Vec<&str> = text.split('.').collect();
    let bad = || CircleMlsError::InvalidInput(format!("invalid MessageID: {text}"));
    if parts.len() != 3 || parts[0] != "m1" || parts[1].is_empty() || parts[1].len() > 12 {
        return Err(bad());
    }
    if !parts[1].bytes().all(|b| b.is_ascii_digit()) || (parts[1].len() > 1 && parts[1].starts_with('0')) {
        return Err(bad());
    }
    identifier(parts[2]).map_err(|_| bad())?;
    Ok(())
}

/// Validates a pinned canonical provider origin (`https://host[:port]`).
pub fn check_origin(origin: &str) -> Result<()> {
    let bad = || CircleMlsError::InvalidInput(format!("invalid origin: {origin}"));
    let authority = origin.strip_prefix("https://").ok_or_else(bad)?;
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    let host_ok = !host.is_empty()
        && host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..");
    if !host_ok {
        return Err(bad());
    }
    if let Some(p) = port {
        let n: u16 = p.parse().map_err(|_| bad())?;
        if n == 0 || n == 443 || n.to_string() != p {
            return Err(bad());
        }
    }
    Ok(())
}

/// The exact MLS authenticated_data of a log record (CP-MLS-001 §3):
/// compact JCS array `["CirclePost/1/MLS-log",origin,circleID,memberID,messageID,atHead]`,
/// where circleID is the pinned provider-assigned CircleID (not the group_id).
/// Every component is validated ASCII without characters that JCS escapes,
/// so the canonical form is plain quoting.
pub fn log_aad(origin: &str, circle_id: &str, member_id: &str, message_id: &str, at_head: u64) -> Result<Vec<u8>> {
    check_origin(origin)?;
    identifier(circle_id)?;
    identifier(member_id)?;
    check_message_id(message_id)?;
    if at_head >= MAX_SEQUENCE {
        return Err(CircleMlsError::InvalidInput("atHead leaves no assignable sequence".into()));
    }
    let text = format!(
        "[\"CirclePost/1/MLS-log\",\"{origin}\",\"{circle_id}\",\"{member_id}\",\"{message_id}\",\"{at_head}\"]"
    );
    Ok(text.into_bytes())
}

/// TLS header of an MLSMessage: (version, wire_format).
pub(crate) fn mls_header(bytes: &[u8]) -> Option<(u16, u16)> {
    if bytes.len() < 4 {
        return None;
    }
    Some((u16::from_be_bytes([bytes[0], bytes[1]]), u16::from_be_bytes([bytes[2], bytes[3]])))
}

pub(crate) const WIRE_PRIVATE_MESSAGE: u16 = 2;
pub(crate) const WIRE_WELCOME: u16 = 3;
pub(crate) const WIRE_KEY_PACKAGE: u16 = 5;
pub(crate) const MLS10: u16 = 1;
