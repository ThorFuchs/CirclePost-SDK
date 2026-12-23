//! RFC 9421 HTTP Message Signatures for CirclePost V1 (CP-AP-001 §4–8):
//! Ed25519, no `alg` parameter, fixed component and parameter order,
//! `tag="circlepost-v1"`; RFC 9530 `Content-Digest` with `sha-256`.

use ed25519_dalek::{Signer as _, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::encoding::{base64_std, base64url, CanonicalTarget, DeliveryOrigin, KeyId, MemberId, SignatureNonce};
use crate::http::HttpRequest;
use crate::operation::{Operation, RequestContent};
use crate::rng::Rng;

pub const TAG: &str = "circlepost-v1";
pub const MAX_LIFETIME_SECONDS: u64 = 300;
/// Request directive on every CirclePost request (CP-0001 §8).
pub const REQUEST_CACHE_CONTROL: &str = "no-store, no-cache";

/// `sha-256=:<base64>:` over the exact content octets.
pub fn content_digest(content: &[u8]) -> String {
    format!("sha-256=:{}:", base64_std(&Sha256::digest(content)))
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SigningError {
    #[error("signature lifetime {0} outside 1..=300")]
    InvalidLifetime(i64),
    #[error("invalid CirclePost-Member-ID field value")]
    InvalidMemberId,
    #[error("the key store could not sign: {0}")]
    KeyStore(String),
    #[error("discovery and issuance are not signed")]
    NotProtected,
    #[error("invalid target: {0}")]
    InvalidTarget(String),
}

/// Something that holds a Circle-membership authorization key and signs
/// with it (CP-AP-001 §2–3). The private key may live outside the core, in
/// a platform key store; the core only sees the signature.
pub trait AuthorizationSigner {
    fn key_id(&self) -> KeyId;
    fn sign(&self, message: &[u8]) -> Result<[u8; 64], SigningError>;
}

/// An Ed25519 authorization key held in memory. The secret is zeroized on
/// drop (ed25519-dalek `ZeroizeOnDrop`).
pub struct Ed25519AuthorizationKey {
    key_id: KeyId,
    key: SigningKey,
}

impl Ed25519AuthorizationKey {
    pub fn from_seed(key_id: KeyId, seed: &[u8; 32]) -> Self {
        Ed25519AuthorizationKey { key_id, key: SigningKey::from_bytes(seed) }
    }

    /// A new key pair with a fresh random keyID.
    pub fn generate(rng: &mut dyn Rng) -> Self {
        let mut seed = zeroize::Zeroizing::new([0u8; 32]);
        rng.fill(seed.as_mut());
        Self::from_seed(KeyId::random(rng), &seed)
    }

    /// The raw 32-octet private key, for a key store of the application.
    pub fn seed(&self) -> zeroize::Zeroizing<[u8; 32]> {
        zeroize::Zeroizing::new(self.key.to_bytes())
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.key.verifying_key()
    }

    /// Raw 32-octet public key as canonical unpadded base64url.
    pub fn public_key_base64url(&self) -> String {
        base64url::encode(self.key.verifying_key().as_bytes())
    }
}

impl AuthorizationSigner for Ed25519AuthorizationKey {
    fn key_id(&self) -> KeyId {
        self.key_id
    }

    fn sign(&self, message: &[u8]) -> Result<[u8; 64], SigningError> {
        Ok(self.key.sign(message).to_bytes())
    }
}

/// The signature parameters of one request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignatureParams {
    pub created: u64,
    pub expires: u64,
    pub nonce: SignatureNonce,
}

/// Low-level signing over an explicit target URI and field values.
/// `member_id` is the raw `CirclePost-Member-ID` field value; `label` is the
/// signature dictionary label (not interpreted by verifiers).
#[allow(clippy::too_many_arguments)]
pub fn sign_request(
    method: &str,
    target_uri: &str,
    member_id: &str,
    content: &RequestContent,
    message_id: Option<&str>,
    signer: &dyn AuthorizationSigner,
    params: SignatureParams,
    label: &str,
    response_limit: usize,
) -> Result<HttpRequest, SigningError> {
    let lifetime = params.expires as i64 - params.created as i64;
    if lifetime <= 0 || lifetime > MAX_LIFETIME_SECONDS as i64 {
        return Err(SigningError::InvalidLifetime(lifetime));
    }
    if member_id.is_empty() || member_id.contains(',') || !member_id.bytes().all(|c| c > 0x20 && c < 0x7F) {
        return Err(SigningError::InvalidMemberId);
    }

    let mut components: Vec<(&str, String)> = vec![
        ("\"@method\"", method.to_string()),
        ("\"@target-uri\"", target_uri.to_string()),
        ("\"circlepost-member-id\"", member_id.to_string()),
    ];
    let mut headers: Vec<(String, String)> = vec![("CirclePost-Member-ID".into(), member_id.into())];
    if let (Some(bytes), Some(media)) = (content.bytes(), content.media_type()) {
        let digest = content_digest(bytes);
        components.push(("\"content-digest\";sf", digest.clone()));
        components.push(("\"content-type\"", media.to_string()));
        headers.push(("Content-Type".into(), media.into()));
        headers.push(("Content-Digest".into(), digest));
    }
    if let Some(id) = message_id {
        components.push(("\"circlepost-message-id\"", id.to_string()));
        headers.push(("CirclePost-Message-ID".into(), id.into()));
    }

    let ids: Vec<&str> = components.iter().map(|(id, _)| *id).collect();
    let signature_params = format!(
        "({});created={};expires={};keyid=\"{}\";nonce=\"{}\";tag=\"{}\"",
        ids.join(" "),
        params.created,
        params.expires,
        signer.key_id().text(),
        params.nonce.text(),
        TAG
    );
    let mut base: String = components.iter().map(|(id, v)| format!("{id}: {v}\n")).collect();
    base.push_str("\"@signature-params\": ");
    base.push_str(&signature_params);

    let signature = signer.sign(base.as_bytes())?;
    headers.push(("Signature-Input".into(), format!("{label}={signature_params}")));
    headers.push(("Signature".into(), format!("{label}=:{}:", base64_std(&signature))));
    headers.push(("Cache-Control".into(), REQUEST_CACHE_CONTROL.into()));

    Ok(HttpRequest {
        method: method.to_string(),
        target_uri: target_uri.to_string(),
        headers,
        body: content.bytes().map(<[u8]>::to_vec),
        response_limit,
        signature_base: base,
    })
}

/// Signs one protected operation at the pinned origin.
pub fn sign_operation(
    operation: &Operation,
    origin: &DeliveryOrigin,
    member_id: &MemberId,
    signer: &dyn AuthorizationSigner,
    params: SignatureParams,
) -> Result<HttpRequest, SigningError> {
    if !operation.is_protected() {
        return Err(SigningError::NotProtected);
    }
    let target: CanonicalTarget = operation.target().map_err(|e| SigningError::InvalidTarget(e.to_string()))?;
    sign_request(
        operation.method(),
        &target.uri(origin),
        &member_id.text(),
        &operation.content(),
        operation.message_id().map(|m| m.text()).as_deref(),
        signer,
        params,
        "sig",
        operation.response_limit(),
    )
}
