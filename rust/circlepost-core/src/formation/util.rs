//! Base64url, identifier and origin helpers of the formation machine
//! (moved from `circlepost-mls::profile`, which keeps its own copies for the
//! MLS facade).

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;

use crate::engine::{EngineError, Result};

/// Decodes a canonical unpadded base64url string of exactly `len` octets.
pub fn decode_b64url(text: &str, len: usize) -> Result<Vec<u8>> {
    let bytes = URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| EngineError::InvalidInput(format!("not base64url: {text}")))?;
    if bytes.len() != len || URL_SAFE_NO_PAD.encode(&bytes) != text {
        return Err(EngineError::InvalidInput(format!("noncanonical {len}-octet value: {text}")));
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

/// Validates a pinned canonical provider origin (`https://host[:port]`).
pub fn check_origin(origin: &str) -> Result<()> {
    let bad = || EngineError::InvalidInput(format!("invalid origin: {origin}"));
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
