//! CP-FP-001 (circlepost-formation-async-v1) formation primitives: restricted JCS,
//! domain-separated commitments, strict key and signature admission, signed
//! records, the two QR roots and the circlepost-oob-v1 HPKE envelope.
//!
//! The primitives are byte-exact building blocks checked against the F02A,
//! F02B and CP-PC-001 design vectors of edition 0.1.0-draft.23 (erratum E04:
//! no circleID in any client-side formation root). They hold no state and
//! decide no admission on their own: authorization, phase, time and
//! lifecycle belong to the state machine in `pairing` (SDK-D02).

pub mod commitment;
pub mod envelope;
pub(crate) mod finalize;
pub mod jcs;
pub mod keys;
pub(crate) mod pairing;
pub(crate) mod provider;
pub(crate) mod stop;
pub mod qr;
pub mod records;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{Map, Value};

use crate::error::{CircleMlsError, Result};
use crate::profile::decode_b64url;

/// The formation profile identifier.
pub const PROFILE: &str = "circlepost-formation-async-v1";
/// Largest admissible timestamp (9999-12-31T23:59:59Z).
pub const MAX_TIME: u64 = 253_402_300_799;

fn invalid(reason: impl Into<String>) -> CircleMlsError {
    CircleMlsError::InvalidInput(reason.into())
}

/// Canonical unpadded base64url of any length within `min..=max` octets.
pub(crate) fn decode_b64url_range(text: &str, min: usize, max: usize) -> Result<Vec<u8>> {
    if text.len() > max.div_ceil(3) * 4 {
        return Err(invalid("base64url value too long"));
    }
    let bytes = URL_SAFE_NO_PAD.decode(text).map_err(|_| invalid("not base64url"))?;
    if bytes.len() < min || bytes.len() > max || URL_SAFE_NO_PAD.encode(&bytes) != text {
        return Err(invalid("noncanonical or out-of-range base64url value"));
    }
    Ok(bytes)
}

/// A closed JSON object: exactly the named fields, nothing else.
pub(crate) struct Closed<'a>(&'a Map<String, Value>);

impl<'a> Closed<'a> {
    pub(crate) fn new(value: &'a Value, fields: &[&str]) -> Result<Self> {
        let map = value.as_object().ok_or_else(|| invalid("expected object"))?;
        if map.len() != fields.len() || !fields.iter().all(|f| map.contains_key(*f)) {
            return Err(invalid("object fields are not the closed set"));
        }
        Ok(Self(map))
    }

    pub(crate) fn get(&self, field: &str) -> &'a Value {
        &self.0[field]
    }

    pub(crate) fn str(&self, field: &str) -> Result<&'a str> {
        self.0[field].as_str().ok_or_else(|| invalid(format!("{field} is not a string")))
    }

    pub(crate) fn constant(&self, field: &str, expected: &str) -> Result<()> {
        if self.str(field)? != expected {
            return Err(invalid(format!("unexpected {field}")));
        }
        Ok(())
    }

    /// A 16-octet identifier, 32-octet digest/key or 64-octet signature.
    pub(crate) fn bytes(&self, field: &str, len: usize) -> Result<Vec<u8>> {
        decode_b64url(self.str(field)?, len)
    }

    pub(crate) fn time(&self, field: &str) -> Result<u64> {
        self.0[field]
            .as_u64()
            .filter(|t| *t <= MAX_TIME)
            .ok_or_else(|| invalid(format!("{field} is not a timestamp")))
    }
}
