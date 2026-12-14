//! Canonical key and signature admission (CP-FP-001 §2.3) and the signed
//! record construction of §2.2. These are Circle application-layer checks on
//! top of RFC 8032 / RFC 7748, not changes to them.

use curve25519_dalek::edwards::{CompressedEdwardsY, EdwardsPoint};
use curve25519_dalek::montgomery::MontgomeryPoint;
use curve25519_dalek::scalar::Scalar;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::commitment::signing_input;
use crate::engine::{EngineError, Result};
use crate::rng::Rng;
use super::util::{decode_b64url, encode_b64url};

fn invalid(reason: &str) -> EngineError {
    EngineError::InvalidInput(reason.to_string())
}

/// Decodes a canonical compressed Edwards point and requires it to be a
/// valid, canonically encoded, non-identity point of the prime-order subgroup.
fn admitted_point(bytes: &[u8; 32]) -> Option<EdwardsPoint> {
    let point = CompressedEdwardsY(*bytes).decompress()?;
    if point.compress().as_bytes() != bytes || point.is_small_order() || !point.is_torsion_free() {
        return None;
    }
    Some(point)
}

/// Admits a raw Ed25519 public key (CirclePost, MLS or formation role).
pub fn admit_ed25519_public(bytes: &[u8]) -> Result<VerifyingKey> {
    let raw: [u8; 32] = bytes.try_into().map_err(|_| invalid("Ed25519 key length"))?;
    admitted_point(&raw).ok_or_else(|| invalid("inadmissible Ed25519 public key"))?;
    VerifyingKey::from_bytes(&raw).map_err(|_| invalid("inadmissible Ed25519 public key"))
}

/// Admits a 64-octet PureEd25519 signature: canonical R in the prime-order
/// subgroup and S < L. Nothing is reduced or re-encoded.
pub fn admit_signature(bytes: &[u8]) -> Result<Signature> {
    let raw: [u8; 64] = bytes.try_into().map_err(|_| invalid("signature length"))?;
    let r: [u8; 32] = raw[..32].try_into().expect("32");
    let s: [u8; 32] = raw[32..].try_into().expect("32");
    if admitted_point(&r).is_none() || bool::from(Scalar::from_canonical_bytes(s).is_none()) {
        return Err(invalid("inadmissible Ed25519 signature"));
    }
    Ok(Signature::from_bytes(&raw))
}

/// Low-order X25519 u-coordinates below p (RFC 7748 §6.1 inputs whose
/// shared secret is all-zero or predictable), little-endian.
const LOW_ORDER: [[u8; 32]; 5] = [
    [0; 32],
    {
        let mut one = [0u8; 32];
        one[0] = 1;
        one
    },
    [
        0xe0, 0xeb, 0x7a, 0x7c, 0x3b, 0x41, 0xb8, 0xae, 0x16, 0x56, 0xe3, 0xfa, 0xf1, 0x9f, 0xc4, 0x6a, 0xda, 0x09, 0x8d,
        0xeb, 0x9c, 0x32, 0xb1, 0xfd, 0x86, 0x62, 0x05, 0x16, 0x5f, 0x49, 0xb8, 0x00,
    ],
    [
        0x5f, 0x9c, 0x95, 0xbc, 0xa3, 0x50, 0x8c, 0x24, 0xb1, 0xd0, 0xb1, 0x55, 0x9c, 0x83, 0xef, 0x5b, 0x04, 0x44, 0x5c,
        0xc4, 0x58, 0x1c, 0x8e, 0x86, 0xd8, 0x22, 0x4e, 0xdd, 0xd0, 0x9f, 0x11, 0x57,
    ],
    [
        0xec, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f,
    ],
];

/// Admits a raw X25519 public value (formation recipient key or HPKE enc):
/// 32 octets, high bit clear, u < 2^255−19, not a low-order point.
pub fn admit_x25519_public(bytes: &[u8]) -> Result<[u8; 32]> {
    let raw: [u8; 32] = bytes.try_into().map_err(|_| invalid("X25519 key length"))?;
    let high_bit = raw[31] & 0x80 != 0;
    let at_least_p = raw[31] == 0x7f && raw[1..31].iter().all(|b| *b == 0xff) && raw[0] >= 0xed;
    if high_bit || at_least_p || LOW_ORDER.contains(&raw) {
        return Err(invalid("inadmissible X25519 public key"));
    }
    Ok(raw)
}

/// Raw X25519 public key of a raw private key (RFC 7748 clamping).
pub fn x25519_public(private_key: &[u8; 32]) -> [u8; 32] {
    MontgomeryPoint::mul_base_clamped(*private_key).to_bytes()
}

/// Fresh random bytes from the injected source (SDK-D16 item 3, SDK-D20).
pub fn random_bytes<const N: usize>(rng: &mut dyn Rng) -> [u8; N] {
    let mut out = [0u8; N];
    rng.fill(&mut out);
    out
}

/// A temporary per-attempt formation signing key (§3.3).
pub struct FormationSigner {
    key: SigningKey,
}

impl FormationSigner {
    pub fn generate(rng: &mut dyn Rng) -> Result<Self> {
        let seed = Zeroizing::new(random_bytes::<32>(rng));
        Self::from_seed(&seed)
    }

    /// From an RFC 8032 private seed. The public key must be admissible.
    pub fn from_seed(seed: &[u8; 32]) -> Result<Self> {
        let key = SigningKey::from_bytes(seed);
        admit_ed25519_public(key.verifying_key().as_bytes())?;
        Ok(Self { key })
    }

    pub fn seed(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.key.to_bytes())
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    /// `{body, signature}` with the domain-separated preimage of §2.2.
    pub fn sign_record(&self, body: Value) -> Result<Value> {
        let signature = self.key.sign(&signing_input(&body)?);
        // Fail safely rather than emit a signature a strict verifier rejects.
        admit_signature(&signature.to_bytes())?;
        Ok(json!({ "body": body, "signature": encode_b64url(&signature.to_bytes()) }))
    }
}

/// Verifies a closed `{body, signature}` record against the pinned,
/// authorized formation key. Authorization, scope, phase and time remain the
/// caller's admission checks: a valid signature alone admits nothing.
pub fn verify_record(record: &Value, pinned_key: &[u8]) -> Result<()> {
    let map = record.as_object().filter(|m| m.len() == 2).ok_or_else(|| invalid("signed record shape"))?;
    let body = map.get("body").filter(|b| b.is_object()).ok_or_else(|| invalid("signed record body"))?;
    let signature = map.get("signature").and_then(Value::as_str).ok_or_else(|| invalid("signed record signature"))?;
    let signature = admit_signature(&decode_b64url(signature, 64)?)?;
    let key = admit_ed25519_public(pinned_key)?;
    key.verify_strict(&signing_input(body)?, &signature)
        .map_err(|_| EngineError::InvalidInput("formation signature does not verify".into()))
}
