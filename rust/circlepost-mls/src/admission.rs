//! CP-CA-001 client admission: the client side of the RFC 9578 §6
//! Privacy Pass issuance protocol for token type 0x0002 (Blind RSA,
//! RSABSSA-SHA384-PSS-Deterministic of RFC 9474, 2048-bit keys), and the
//! CP-CA-001 §4.1 request digest (CSDK-CA-001 CA-4).
//!
//! Only public-key operations and the unblinding run here. The issuer's
//! private-key operation belongs to the Delivery Service, which uses its own
//! constant-time RSA implementation (SDK-D15).
//!
//! Every function is stateless. The platform layer keeps the wallet; the
//! values it must keep between `admission_blind` and `admission_finalize`
//! are the fields of [`AdmissionPending`], one of which is secret.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use blind_rsa_signatures::{
    BlindRsaSha384PSSDeterministic, BlindSignature, BlindingResult, DefaultRng, PublicKey, Secret,
    Signature,
};
use sha2::{Digest, Sha256};

use crate::error::{CircleMlsError, Result};
use crate::formation::jcs;
use circlepost_core::rng::OsRng;

type Brsa = BlindRsaSha384PSSDeterministic;
type IssuerKey = PublicKey<
    blind_rsa_signatures::Sha384,
    blind_rsa_signatures::PSS,
    blind_rsa_signatures::Deterministic,
>;

/// RFC 9578 token type 0x0002 (Blind RSA, 2048-bit).
pub const TOKEN_TYPE: u16 = 0x0002;
/// `Nk` for token type 2: the RSA modulus length in octets.
pub const NK: usize = 256;
/// The `Token` length: type, nonce, challenge digest, key ID, authenticator.
pub const TOKEN_LEN: usize = 2 + 32 + 32 + 32 + NK;
/// The covered prefix of the `Token` (RFC 9578 §6.3 `token_input`).
pub const TOKEN_INPUT_LEN: usize = TOKEN_LEN - NK;
/// The CP-CA-001 §4.1 label of the issuance request digest.
pub const ISSUANCE_LABEL: &str = "CirclePost/admission/1/issuance";
/// Upper bound on blinded messages in one call; the advertised
/// `maxTokensPerRequest` is checked by the platform layer.
pub const MAX_BLIND_COUNT: u32 = 64;

/// The state of one token between issuance request and finalization.
/// `blind_inverse` is secret: it unblinds the issuer's signature and links
/// the issuance to the token. Erase it once the token is finalized.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AdmissionPending {
    /// SHA-256 of the issuer key's DER SubjectPublicKeyInfo.
    pub token_key_id: Vec<u8>,
    /// The client's 32-byte token nonce.
    pub nonce: Vec<u8>,
    /// The RFC 9578 §6.1 `blinded_msg` (256 octets) sent to the issuer.
    pub blinded_message: Vec<u8>,
    /// The RFC 9474 unblinding factor (inverse of the blind), 256 octets.
    pub blind_inverse: Vec<u8>,
}

fn invalid(reason: &str) -> CircleMlsError {
    CircleMlsError::InvalidInput(format!("admission: {reason}"))
}

/// Accepts a host, an IPv4 literal or a bracketed IPv6 literal, with an
/// optional port, in lowercase: the authority of a pinned origin.
fn check_authority(authority: &str) -> Result<()> {
    let ok = !authority.is_empty()
        && authority.len() <= 255
        && authority
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-:[]".contains(&b));
    if ok {
        Ok(())
    } else {
        Err(invalid("origin authority is not a lowercase host[:port]"))
    }
}

/// The RFC 9577 §2.1 TokenChallenge of CP-CA-001 §3: type 2, issuer name and
/// origin info both the authority of the pinned origin, empty redemption
/// context.
#[uniffi::export]
pub fn admission_token_challenge(origin_authority: String) -> Result<Vec<u8>> {
    check_authority(&origin_authority)?;
    let name = origin_authority.as_bytes();
    let mut out = Vec::with_capacity(2 + 2 + name.len() + 1 + 2 + name.len());
    out.extend_from_slice(&TOKEN_TYPE.to_be_bytes());
    out.extend_from_slice(&(name.len() as u16).to_be_bytes());
    out.extend_from_slice(name);
    out.push(0); // redemption_context<0..32>: empty
    out.extend_from_slice(&(name.len() as u16).to_be_bytes());
    out.extend_from_slice(name);
    Ok(out)
}

/// Parses an advertised issuer key. The DER SubjectPublicKeyInfo must carry
/// the RSASSA-PSS OID with SHA-384, MGF1-SHA-384 and salt length 48 (RFC 9578
/// §6.5), a 2048-bit modulus, and be exactly its canonical encoding.
fn issuer_key(spki: &[u8]) -> Result<IssuerKey> {
    let key = IssuerKey::from_spki(spki)
        .map_err(|_| invalid("issuer key is not an RSASSA-PSS SubjectPublicKeyInfo"))?;
    if key.components().n().len() != NK {
        return Err(invalid("issuer key is not 2048-bit"));
    }
    let canonical = key
        .to_spki()
        .map_err(|_| invalid("issuer key cannot be encoded"))?;
    if canonical != spki {
        return Err(invalid(
            "issuer key parameters are not SHA-384/MGF1-SHA-384/salt 48",
        ));
    }
    Ok(key)
}

/// `tokenKeyID` = SHA-256 of the DER SubjectPublicKeyInfo (RFC 9578 §6.5).
/// Validates the key as [`issuer_key`] does.
#[uniffi::export]
pub fn admission_token_key_id(public_key_spki: Vec<u8>) -> Result<Vec<u8>> {
    issuer_key(&public_key_spki)?;
    Ok(Sha256::digest(&public_key_spki).to_vec())
}

fn token_input(nonce: &[u8], challenge_digest: &[u8], token_key_id: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(TOKEN_INPUT_LEN);
    out.extend_from_slice(&TOKEN_TYPE.to_be_bytes());
    out.extend_from_slice(nonce);
    out.extend_from_slice(challenge_digest);
    out.extend_from_slice(token_key_id);
    out
}

fn challenge_digest(origin_authority: &str) -> Result<Vec<u8>> {
    Ok(Sha256::digest(admission_token_challenge(origin_authority.to_owned())?).to_vec())
}

/// Prepares `count` tokens for one issuance request (RFC 9578 §6.1): a fresh
/// nonce per token, the `token_input`, and its RFC 9474 `Blind`.
#[uniffi::export]
pub fn admission_blind(
    public_key_spki: Vec<u8>,
    origin_authority: String,
    count: u32,
) -> Result<Vec<AdmissionPending>> {
    if count == 0 || count > MAX_BLIND_COUNT {
        return Err(invalid("token count outside 1..=64"));
    }
    let key = issuer_key(&public_key_spki)?;
    let key_id = Sha256::digest(&public_key_spki).to_vec();
    let digest = challenge_digest(&origin_authority)?;
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let nonce = crate::formation::keys::random_bytes::<32>(&mut OsRng);
        let input = token_input(&nonce, &digest, &key_id);
        let blinding = key
            .blind(&mut DefaultRng, &input)
            .map_err(|e| CircleMlsError::Engine(format!("blind: {e}")))?;
        out.push(AdmissionPending {
            token_key_id: key_id.clone(),
            nonce: nonce.to_vec(),
            blinded_message: blinding.blind_message.0,
            blind_inverse: blinding.secret.0,
        });
    }
    Ok(out)
}

/// RFC 9474 `Finalize` of one blind signature, verified against the issuer
/// key (CP-CA-001 §4.2), and the RFC 9577 §2.2 `Token` (354 octets).
#[uniffi::export]
pub fn admission_finalize(
    public_key_spki: Vec<u8>,
    origin_authority: String,
    pending: AdmissionPending,
    blind_signature: Vec<u8>,
) -> Result<Vec<u8>> {
    let key = issuer_key(&public_key_spki)?;
    let key_id = Sha256::digest(&public_key_spki).to_vec();
    if pending.token_key_id != key_id {
        return Err(invalid("pending token belongs to another issuer key"));
    }
    if pending.nonce.len() != 32
        || pending.blinded_message.len() != NK
        || pending.blind_inverse.len() != NK
    {
        return Err(invalid("malformed pending token"));
    }
    if blind_signature.len() != NK {
        return Err(invalid("blind signature is not 256 octets"));
    }
    let input = token_input(
        &pending.nonce,
        &challenge_digest(&origin_authority)?,
        &key_id,
    );
    let blinding = BlindingResult {
        blind_message: blind_rsa_signatures::BlindMessage(pending.blinded_message),
        secret: Secret(pending.blind_inverse),
        msg_randomizer: None,
    };
    let sig = key
        .finalize(&BlindSignature(blind_signature), &blinding, &input)
        .map_err(|_| invalid("blind signature does not verify"))?;
    let mut token = input;
    token.extend_from_slice(&sig.0);
    debug_assert_eq!(token.len(), TOKEN_LEN);
    Ok(token)
}

/// Verifies a `Token` against an issuer key and the pinned origin's
/// challenge: the publicly verifiable part of CP-CA-001 §5 redemption.
/// Spent-set and window checks are the Delivery Service's.
#[uniffi::export]
pub fn admission_verify_token(
    public_key_spki: Vec<u8>,
    origin_authority: String,
    token: Vec<u8>,
) -> Result<()> {
    if token.len() != TOKEN_LEN || token[..2] != TOKEN_TYPE.to_be_bytes() {
        return Err(invalid("not a type 2 token"));
    }
    let key = issuer_key(&public_key_spki)?;
    let key_id = Sha256::digest(&public_key_spki);
    if token[66..98] != key_id[..] {
        return Err(invalid("token names another issuer key"));
    }
    if token[34..66] != challenge_digest(&origin_authority)?[..] {
        return Err(invalid("token is for another challenge"));
    }
    key.verify(
        &Signature(token[TOKEN_INPUT_LEN..].to_vec()),
        None,
        &token[..TOKEN_INPUT_LEN],
    )
    .map_err(|_| invalid("token authenticator does not verify"))
}

/// The `CirclePost-Admission-Token` field value: unpadded base64url, 472
/// characters for a type 2 token.
#[uniffi::export]
pub fn admission_token_header(token: Vec<u8>) -> Result<String> {
    if token.len() != TOKEN_LEN || token[..2] != TOKEN_TYPE.to_be_bytes() {
        return Err(invalid("not a type 2 token"));
    }
    Ok(URL_SAFE_NO_PAD.encode(token))
}

fn issuance_core(
    attester: &str,
    issued_at: u64,
    token_key_id: &[u8],
    blinded_messages: &[Vec<u8>],
) -> Result<serde_json::Map<String, serde_json::Value>> {
    if !matches!(
        attester,
        "apple-app-attest" | "android-key-attestation" | "enrollment-token"
    ) {
        return Err(invalid("unknown attester"));
    }
    if token_key_id.len() != 32 {
        return Err(invalid("tokenKeyID is not 32 octets"));
    }
    if blinded_messages.is_empty()
        || blinded_messages.len() > MAX_BLIND_COUNT as usize
        || blinded_messages.iter().any(|m| m.len() != NK)
    {
        return Err(invalid(
            "blindedMessages must hold 1..=64 entries of 256 octets",
        ));
    }
    if issued_at > jcs::MAX_SAFE_INTEGER {
        return Err(invalid("issuedAt outside the integer profile"));
    }
    let mut map = serde_json::Map::new();
    map.insert("attester".into(), attester.into());
    map.insert("issuedAt".into(), issued_at.into());
    map.insert(
        "tokenKeyID".into(),
        URL_SAFE_NO_PAD.encode(token_key_id).into(),
    );
    map.insert(
        "blindedMessages".into(),
        blinded_messages
            .iter()
            .map(|m| serde_json::Value::from(URL_SAFE_NO_PAD.encode(m)))
            .collect::<Vec<_>>()
            .into(),
    );
    Ok(map)
}

/// CP-CA-001 §4.1 `requestDigest` = SHA-256(label ‖ 0x00 ‖ JCS({attester,
/// issuedAt, tokenKeyID, blindedMessages})), the value attester evidence
/// binds to.
#[uniffi::export]
pub fn admission_request_digest(
    attester: String,
    issued_at: u64,
    token_key_id: Vec<u8>,
    blinded_messages: Vec<Vec<u8>>,
) -> Result<Vec<u8>> {
    let core = issuance_core(&attester, issued_at, &token_key_id, &blinded_messages)?;
    let mut hasher = Sha256::new();
    hasher.update(ISSUANCE_LABEL.as_bytes());
    hasher.update([0u8]);
    hasher.update(jcs::canonical(&serde_json::Value::Object(core))?);
    Ok(hasher.finalize().to_vec())
}

/// The canonical JCS body of `POST /v1/admission/tokens`. `evidence_json` is
/// the attester's evidence object as JSON text.
#[uniffi::export]
pub fn admission_issuance_body(
    attester: String,
    issued_at: u64,
    token_key_id: Vec<u8>,
    blinded_messages: Vec<Vec<u8>>,
    evidence_json: String,
) -> Result<Vec<u8>> {
    let mut core = issuance_core(&attester, issued_at, &token_key_id, &blinded_messages)?;
    let evidence: serde_json::Value =
        serde_json::from_str(&evidence_json).map_err(|_| invalid("evidence is not JSON"))?;
    if !evidence.is_object() {
        return Err(invalid("evidence is not a JSON object"));
    }
    core.insert("evidence".into(), evidence);
    Ok(jcs::canonical(&serde_json::Value::Object(core))?)
}

/// Decodes the `blindSignatures` of a CP-CA-001 §4.2 response and checks it
/// against the request: same `tokenKeyID`, one signature per blinded message.
#[uniffi::export]
pub fn admission_parse_issuance_response(
    response_json: String,
    token_key_id: Vec<u8>,
    expected_count: u32,
) -> Result<Vec<Vec<u8>>> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Response {
        #[serde(rename = "tokenKeyID")]
        token_key_id: String,
        blind_signatures: Vec<String>,
    }
    let r: Response =
        serde_json::from_str(&response_json).map_err(|_| invalid("malformed issuance response"))?;
    let decode = |s: &str| {
        URL_SAFE_NO_PAD
            .decode(s)
            .map_err(|_| invalid("issuance response is not base64url"))
    };
    if decode(&r.token_key_id)? != token_key_id {
        return Err(invalid("issuance response names another tokenKeyID"));
    }
    if r.blind_signatures.len() != expected_count as usize {
        return Err(invalid(
            "issuance response has the wrong number of signatures",
        ));
    }
    r.blind_signatures
        .iter()
        .map(|s| {
            let b = decode(s)?;
            if b.len() != NK || URL_SAFE_NO_PAD.encode(&b) != *s {
                return Err(invalid("blind signature is not canonical 256 octets"));
            }
            Ok(b)
        })
        .collect()
}

// RFC 9578 §6.5 / RFC 9474 RSABSSA-SHA384-PSS-Deterministic: salt length 48,
// no message randomizer.
const _: () = assert!(Brsa::salt_len() == 48 && !Brsa::is_randomized());
