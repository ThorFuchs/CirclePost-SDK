//! CirclePost wire domains: canonical base64url, 16-octet identifiers,
//! canonical decimals, MessageIDs, the delivery origin, canonical request
//! targets and UTC timestamps (CP-0001 Appendix G, CP-AP-001 §13, CP-RT-001).

use std::fmt;

use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::Engine;

use crate::rng::Rng;

/// Errors raised when a value violates a CirclePost wire domain.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EncodingError {
    #[error("invalid identifier: {0}")]
    InvalidIdentifier(String),
    #[error("invalid canonical decimal: {0}")]
    InvalidDecimal(String),
    #[error("invalid MessageID: {0}")]
    InvalidMessageId(String),
    #[error("invalid request target: {0}")]
    InvalidTarget(String),
    #[error("invalid delivery origin: {0}")]
    InvalidOrigin(String),
    #[error("invalid JSON: {0}")]
    InvalidJson(String),
}

/// Canonical unpadded base64url (RFC 4648 §5): no padding, URL-safe
/// alphabet only, unused trailing bits zero.
pub mod base64url {
    use super::*;

    const ENGINE: GeneralPurpose = GeneralPurpose::new(
        &alphabet::URL_SAFE,
        GeneralPurposeConfig::new()
            .with_encode_padding(false)
            .with_decode_padding_mode(DecodePaddingMode::RequireNone)
            .with_decode_allow_trailing_bits(false),
    );

    pub fn encode(bytes: &[u8]) -> String {
        ENGINE.encode(bytes)
    }

    /// Decodes only the canonical encoding (decode then re-encode reproduces
    /// the input exactly).
    pub fn decode(text: &str) -> Option<Vec<u8>> {
        let bytes = ENGINE.decode(text).ok()?;
        (encode(&bytes) == text).then_some(bytes)
    }

    /// Decodes a canonical value of an exact octet length.
    pub fn decode_len(text: &str, len: usize) -> Option<Vec<u8>> {
        decode(text).filter(|b| b.len() == len)
    }
}

/// Standard base64 with padding, as used inside RFC 9421 and RFC 9530
/// byte-sequence fields.
pub(crate) fn base64_std(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A 16-octet random identifier carried as exactly 22 characters of
/// canonical unpadded base64url (CircleID, FormationID, MemberID, keyID,
/// nonce, push subscription ID).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id16([u8; 16]);

impl Id16 {
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Id16(bytes)
    }

    pub fn from_slice(bytes: &[u8]) -> Result<Self, EncodingError> {
        let array: [u8; 16] = bytes
            .try_into()
            .map_err(|_| EncodingError::InvalidIdentifier(format!("{} octets", bytes.len())))?;
        Ok(Id16(array))
    }

    pub fn parse(text: &str) -> Result<Self, EncodingError> {
        if text.len() != 22 {
            return Err(EncodingError::InvalidIdentifier(text.to_string()));
        }
        let bytes = base64url::decode_len(text, 16).ok_or_else(|| EncodingError::InvalidIdentifier(text.to_string()))?;
        Id16::from_slice(&bytes)
    }

    /// 128 bits from the injected randomness source.
    pub fn random(rng: &mut dyn Rng) -> Self {
        let mut bytes = [0u8; 16];
        rng.fill(&mut bytes);
        Id16(bytes)
    }

    pub fn bytes(&self) -> &[u8; 16] {
        &self.0
    }

    pub fn text(&self) -> String {
        base64url::encode(&self.0)
    }
}

impl fmt::Display for Id16 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

impl fmt::Debug for Id16 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Id16({})", self.text())
    }
}

/// Provider-assigned at the first admitted provision (CP-FP-001 §6.1).
pub type CircleId = Id16;
/// Client-chosen scope of one formation attempt; addresses the formation
/// routes and is the MLS group_id (CP-FP-001 §1, CP-MLS-001 §2).
pub type FormationId = Id16;
pub type MemberId = Id16;
pub type KeyId = Id16;
pub type SignatureNonce = Id16;

/// Canonical unsigned decimal for sequences and cursors at the JSON
/// boundary: exact u64, no leading zeros, sign or whitespace.
pub mod decimal {
    use super::EncodingError;

    /// The last sequence a log can assign, and so the largest head. The one
    /// value above it is only ever the floor of an empty log (CP-0001 G.1).
    pub const MAX_SEQUENCE: u64 = u64::MAX - 1;

    pub fn parse(text: &str) -> Result<u64, EncodingError> {
        let b = text.as_bytes();
        let ok = !b.is_empty() && b.len() <= 20 && b.iter().all(u8::is_ascii_digit) && (b.len() == 1 || b[0] != b'0');
        if !ok {
            return Err(EncodingError::InvalidDecimal(text.to_string()));
        }
        text.parse::<u64>().map_err(|_| EncodingError::InvalidDecimal(text.to_string()))
    }

    pub fn format(value: u64) -> String {
        value.to_string()
    }
}

/// Sender-scoped, timestamp-bound identifier
/// `m1.<UTC Unix second>.<base64url of 16 random octets>` (CP-RT-001).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct MessageId {
    pub issued_at: u64,
    pub random: Id16,
}

impl MessageId {
    pub const MAX_ISSUED_AT: u64 = MAX_UNIX_SECOND;

    pub fn new(issued_at: u64, random: Id16) -> Result<Self, EncodingError> {
        if issued_at > Self::MAX_ISSUED_AT {
            return Err(EncodingError::InvalidMessageId(format!("issuedAt {issued_at}")));
        }
        Ok(MessageId { issued_at, random })
    }

    pub fn parse(text: &str) -> Result<Self, EncodingError> {
        let bad = || EncodingError::InvalidMessageId(text.to_string());
        let parts: Vec<&str> = text.split('.').collect();
        if parts.len() != 3 || parts[0] != "m1" || parts[1].len() > 12 {
            return Err(bad());
        }
        let seconds = decimal::parse(parts[1]).map_err(|_| bad())?;
        let random = Id16::parse(parts[2]).map_err(|_| bad())?;
        MessageId::new(seconds, random).map_err(|_| bad())
    }

    pub fn text(&self) -> String {
        format!("m1.{}.{}", self.issued_at, self.random.text())
    }
}

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

/// The pinned canonical HTTPS delivery origin (CP-FP-001 `deliveryOrigin`),
/// e.g. `https://delivery.example` or `https://delivery.example:8443`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct DeliveryOrigin(String);

impl DeliveryOrigin {
    pub fn parse(text: &str) -> Result<Self, EncodingError> {
        let bad = || EncodingError::InvalidOrigin(text.to_string());
        let authority = text.strip_prefix("https://").ok_or_else(bad)?;
        let parts: Vec<&str> = authority.split(':').collect();
        if !(1..=2).contains(&parts.len()) {
            return Err(bad());
        }
        let host = parts[0];
        let host_ok = !host.is_empty()
            && host.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'.')
            && !host.starts_with('.')
            && !host.ends_with('.')
            && !host.contains("..");
        if !host_ok {
            return Err(bad());
        }
        if parts.len() == 2 {
            let port: u16 = parts[1].parse().map_err(|_| bad())?;
            if port == 0 || port == 443 || port.to_string() != parts[1] {
                return Err(bad());
            }
        }
        Ok(DeliveryOrigin(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `host[:port]`: the Privacy Pass issuer and origin name of CP-CA-001 §3.
    pub fn authority(&self) -> &str {
        &self.0["https://".len()..]
    }
}

impl fmt::Display for DeliveryOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An origin-form request target in the canonical CirclePost grammar
/// (CP-AP-001 §13): path of ASCII letters, digits, `-`, `_` and `/` with no
/// empty segment and no trailing slash; optional nonempty query of letters,
/// digits, `-`, `_`, `=` and `&`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct CanonicalTarget {
    path: String,
    query: Option<String>,
}

impl CanonicalTarget {
    pub fn new(path: &str, query: Option<&str>) -> Result<Self, EncodingError> {
        fn unreserved(c: u8) -> bool {
            c.is_ascii_alphanumeric() || c == b'-' || c == b'_'
        }
        let p = path.as_bytes();
        let path_ok = p.first() == Some(&b'/')
            && p.len() > 1
            && p.last() != Some(&b'/')
            && p.iter().all(|&c| unreserved(c) || c == b'/')
            && !path.contains("//");
        if !path_ok {
            return Err(EncodingError::InvalidTarget(path.to_string()));
        }
        if let Some(q) = query {
            if q.is_empty() || !q.bytes().all(|c| unreserved(c) || c == b'=' || c == b'&') {
                return Err(EncodingError::InvalidTarget(format!("{path}?{q}")));
            }
        }
        Ok(CanonicalTarget { path: path.to_string(), query: query.map(str::to_string) })
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn query(&self) -> Option<&str> {
        self.query.as_deref()
    }

    pub fn origin_form(&self) -> String {
        match &self.query {
            Some(q) => format!("{}?{}", self.path, q),
            None => self.path.clone(),
        }
    }

    pub fn uri(&self, origin: &DeliveryOrigin) -> String {
        format!("{}{}", origin.as_str(), self.origin_form())
    }
}

/// Maximum exact UTC Unix second representable in CirclePost (Appendix G).
pub const MAX_UNIX_SECOND: u64 = 253_402_300_799;

/// RFC 3339 UTC timestamps in the exact 20-character CirclePost form
/// `YYYY-MM-DDTHH:MM:SSZ` (CP-0001 G.1): proleptic Gregorian calendar, no
/// leap second, offset, fraction or lowercase designator, not before 1970.
pub fn utc_timestamp_seconds(text: &str) -> Option<u64> {
    let b = text.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || b[19] != b'Z' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let s = &b[r];
        s.iter().all(u8::is_ascii_digit).then(|| s.iter().fold(0i64, |a, &c| a * 10 + i64::from(c - b'0')))
    };
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if y < 1970 || !(1..=12).contains(&mo) || h >= 24 || mi >= 60 || s >= 60 {
        return None;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let month_days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if d < 1 || d > month_days[(mo - 1) as usize] {
        return None;
    }
    // Days from civil (Howard Hinnant), exact for the proleptic Gregorian calendar.
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = yy / 400;
    let yoe = yy - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some((days * 86_400 + h * 3_600 + mi * 60 + s) as u64)
}
