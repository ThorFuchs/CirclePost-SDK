//! Client admission (CP-CA-001, proposed): tokens that a Delivery Service may
//! ask for when a Circle is created. [`AdmissionWallet`] gets them from the
//! issuer of the pinned origin, stores them and binds one to each request
//! that needs one. The cryptography is in `circlepost-mls`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use circlepost_core::encoding::base64url;
use circlepost_core::model::{ClientAdmissionCapability, IssuerKey};
use circlepost_core::{CirclePostError, DeliveryOrigin, FormationId, MemberId};
use circlepost_mls::{admission_blind, admission_finalize, admission_issuance_body, admission_request_digest, admission_token_header, CircleMlsError};
use zeroize::Zeroizing;

use crate::client::CirclePostClient;
use crate::engine::{blocking, Turn};
use crate::error::Error;
use crate::files;
use crate::transport::BoxFuture;

/// Wait after a 429 without a usable Retry-After.
const DEFAULT_RETRY_AFTER: u64 = 60;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AdmissionError {
    /// The Delivery Service accepts none of the given attesters.
    #[error("the Delivery Service accepts none of the attesters")]
    Unavailable,
    /// The wallet is empty and may not ask for tokens before `not_before`.
    #[error("no new tokens before {not_before}")]
    RateLimited { not_before: u64 },
    /// No advertised issuer key is valid now.
    #[error("no valid issuer key")]
    NoIssuerKey,
    /// The issuer's answer does not fit the request.
    #[error("invalid issuance: {0}")]
    InvalidIssuance(String),
    #[error("not an enrollment token")]
    InvalidEnrollmentToken,
    /// The attester could not give evidence.
    #[error("attester: {0}")]
    Attester(String),
    /// The wallet file cannot be read or written.
    #[error("admission wallet: {0}")]
    Storage(String),
}

/// Gives the evidence that lets a client have tokens.
pub trait AdmissionAttester: Send + Sync {
    /// The attester's name in the capabilities, such as `enrollment-token`.
    fn name(&self) -> &str;
    /// The `evidence` JSON object for a request with this digest.
    fn evidence<'a>(&'a self, request_digest: &'a [u8], origin: &'a DeliveryOrigin) -> BoxFuture<'a, Result<String, AdmissionError>>;
}

/// An enrollment token that the operator of the Delivery Service gave to the
/// user. Keep it with the profile's secrets.
pub struct EnrollmentTokenAttester(Zeroizing<[u8; 32]>);

impl EnrollmentTokenAttester {
    pub fn new(token: [u8; 32]) -> Self {
        EnrollmentTokenAttester(Zeroizing::new(token))
    }

    /// The form a user pastes: 43 characters of base64url.
    pub fn from_base64url(text: &str) -> Result<Self, AdmissionError> {
        let token = base64url::decode_len(text.trim(), 32).ok_or(AdmissionError::InvalidEnrollmentToken)?;
        Ok(Self::new(Zeroizing::new(token).as_slice().try_into().expect("32 octets")))
    }
}

/// Never shows the token.
impl fmt::Debug for EnrollmentTokenAttester {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EnrollmentTokenAttester(<redacted>)")
    }
}

impl AdmissionAttester for EnrollmentTokenAttester {
    fn name(&self) -> &str {
        "enrollment-token"
    }

    fn evidence<'a>(&'a self, _: &'a [u8], _: &'a DeliveryOrigin) -> BoxFuture<'a, Result<String, AdmissionError>> {
        Box::pin(async { Ok(format!(r#"{{"token":"{}"}}"#, base64url::encode(self.0.as_ref()))) })
    }
}

/// The request a token is bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionBinding {
    Provision { formation_id: FormationId },
    Activation { formation_id: FormationId, member_id: MemberId },
}

impl AdmissionBinding {
    fn key(&self) -> String {
        match self {
            Self::Provision { formation_id } => format!("provision/{formation_id}"),
            Self::Activation { formation_id, member_id } => format!("activation/{formation_id}/{member_id}"),
        }
    }
}

/// The tokens of one local profile for one origin.
///
/// They are in one file in the profile's own directory, for the user only.
/// Profiles never share tokens. The wallet asks for new ones only when a
/// formation needs one. Use one wallet per profile and origin at a time.
pub struct AdmissionWallet {
    client: CirclePostClient,
    capability: ClientAdmissionCapability,
    attester: Box<dyn AdmissionAttester>,
    file: PathBuf,
    turn: Arc<tokio::sync::Mutex<()>>,
}

/// The file has one record per line: `u <tokenKeyID> <token>`,
/// `b <binding> <token>`, `a <binding>`, `n <not before>`, as in Kotlin.
#[derive(Default)]
struct State {
    /// tokenKeyID to tokens, oldest first.
    unspent: BTreeMap<String, Vec<String>>,
    bound: BTreeMap<String, String>,
    /// Bindings whose token the Delivery Service accepted.
    admitted: BTreeSet<String>,
    not_before: u64,
}

impl State {
    fn load(file: &Path) -> Result<Self, AdmissionError> {
        let text = match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(State::default()),
            Err(e) => return Err(AdmissionError::Storage(e.to_string())),
        };
        let mut state = State::default();
        for line in text.lines() {
            match line.split(' ').collect::<Vec<_>>()[..] {
                ["u", key, token] => state.unspent.entry(key.into()).or_default().push(token.into()),
                ["b", binding, token] => drop(state.bound.insert(binding.into(), token.into())),
                ["a", binding] => drop(state.admitted.insert(binding.into())),
                ["n", time] => state.not_before = time.parse().map_err(|_| unreadable())?,
                _ => return Err(unreadable()),
            }
        }
        Ok(state)
    }

    fn save(&self, file: &Path) -> Result<(), AdmissionError> {
        let mut text = String::new();
        for (key, tokens) in &self.unspent {
            for token in tokens {
                let _ = writeln!(text, "u {key} {token}");
            }
        }
        for (binding, token) in &self.bound {
            let _ = writeln!(text, "b {binding} {token}");
        }
        for binding in &self.admitted {
            let _ = writeln!(text, "a {binding}");
        }
        let _ = writeln!(text, "n {}", self.not_before);
        files::replace_private_file(file, text.as_bytes()).map_err(|e| AdmissionError::Storage(e.to_string()))
    }

    fn count(&self, keys: &[String]) -> usize {
        keys.iter().filter_map(|k| self.unspent.get(k)).map(Vec::len).sum()
    }
}

fn unreadable() -> AdmissionError {
    AdmissionError::Storage("unreadable record".into())
}

impl AdmissionWallet {
    /// Fails with [`AdmissionError::Unavailable`] if `capability` names none
    /// of the attesters; otherwise the first one it names is used.
    pub fn new(
        directory: impl AsRef<Path>,
        client: CirclePostClient,
        capability: ClientAdmissionCapability,
        attesters: Vec<Box<dyn AdmissionAttester>>,
    ) -> Result<Self, AdmissionError> {
        let attester = attesters.into_iter().find(|a| capability.attesters.contains(a.name())).ok_or(AdmissionError::Unavailable)?;
        // Hosts have no '_', so different origins get different names.
        let file = directory.as_ref().join(format!("admission-{}.json", client.origin().authority().replace(':', "_")));
        files::create_private_dir(directory.as_ref()).map_err(|e| AdmissionError::Storage(e.to_string()))?;
        Ok(AdmissionWallet { client, capability, attester, file, turn: Arc::default() })
    }

    /// Whether an activation needs a token too.
    pub fn required_for_activation(&self) -> bool {
        self.capability.required_for_activation()
    }

    /// Issuer keys that are valid now, the first to expire first.
    fn issuer_keys(&self) -> Vec<&IssuerKey> {
        let now = self.client.clock.now();
        let mut keys: Vec<_> = self.capability.issuer_keys.iter().filter(|k| k.not_after > now).collect();
        keys.sort_by_key(|k| k.not_after);
        keys
    }

    fn usable(&self) -> Vec<String> {
        self.issuer_keys().iter().map(|k| base64url::encode(&k.token_key_id)).collect()
    }

    async fn take_turn(&self) -> Turn {
        Arc::new((None, self.turn.clone().lock_owned().await))
    }

    /// Reads the file, lets `change` edit the state and writes it back.
    async fn update<T: Send + 'static>(&self, turn: &Turn, change: impl FnOnce(&mut State) -> T + Send + 'static) -> Result<T, Error> {
        let (file, turn) = (self.file.clone(), turn.clone());
        let result = blocking(move || {
            let _turn = turn;
            let mut state = State::load(&file)?;
            let value = change(&mut state);
            state.save(&file)?;
            Ok::<_, AdmissionError>(value)
        });
        Ok(result.await??)
    }

    /// The number of tokens that are usable now and not bound to a request.
    pub async fn available(&self) -> Result<usize, Error> {
        let turn = self.take_turn().await;
        let (file, keys) = (self.file.clone(), self.usable());
        let state = blocking(move || {
            let _turn = turn;
            State::load(&file)
        });
        Ok(state.await??.count(&keys))
    }

    /// Asks for new tokens when fewer than two are left. Useful when a person
    /// is about to form or join a Circle; [`AdmissionWallet::token`] does it
    /// too.
    pub async fn prepare(&self) -> Result<(), Error> {
        let turn = self.take_turn().await;
        self.refill_if_low(&turn).await
    }

    async fn refill_if_low(&self, turn: &Turn) -> Result<(), Error> {
        let keys = self.usable();
        let count = self
            .update(turn, move |state| {
                state.unspent.retain(|key, _| keys.contains(key));
                state.count(&keys)
            })
            .await?;
        if count >= 2 {
            return Ok(());
        }
        match self.refill(turn).await {
            Err(Error::Admission(AdmissionError::RateLimited { .. })) if count > 0 => Ok(()),
            other => other,
        }
    }

    /// The token bound to `binding`; without one, a fresh token is bound now.
    /// Every retry of a request gets the same token. `None` once the Delivery
    /// Service accepted it: later identical requests need no token.
    pub async fn token(&self, binding: &AdmissionBinding) -> Result<Option<String>, Error> {
        let turn = self.take_turn().await;
        let key = binding.key();
        let known = self
            .update(&turn, move |state| match state.bound.get(&key) {
                _ if state.admitted.contains(&key) => Some(None),
                Some(token) => Some(Some(token.clone())),
                None => None,
            })
            .await?;
        if let Some(token) = known {
            return Ok(token);
        }
        self.refill_if_low(&turn).await?;
        let (keys, binding) = (self.usable(), binding.key());
        let fresh = self
            .update(&turn, move |state| {
                for key in &keys {
                    if let Some(tokens) = state.unspent.get_mut(key).filter(|t| !t.is_empty()) {
                        let token = tokens.remove(0);
                        state.bound.insert(binding, token.clone());
                        return Ok(token);
                    }
                }
                Err(state.not_before)
            })
            .await?;
        match fresh {
            Ok(token) => Ok(Some(token)),
            Err(not_before) if not_before > self.client.clock.now() => Err(AdmissionError::RateLimited { not_before }.into()),
            Err(_) => Err(AdmissionError::InvalidIssuance("no usable token".into()).into()),
        }
    }

    /// The Delivery Service accepted the request: the token is spent.
    pub async fn release(&self, binding: &AdmissionBinding) -> Result<(), Error> {
        let (turn, key) = (self.take_turn().await, binding.key());
        self.update(&turn, move |state| {
            if state.bound.remove(&key).is_some() {
                state.admitted.insert(key);
            }
        })
        .await
    }

    /// The Delivery Service refused the token: it is never sent again.
    pub async fn discard(&self, binding: &AdmissionBinding) -> Result<(), Error> {
        let (turn, key) = (self.take_turn().await, binding.key());
        self.update(&turn, move |state| drop(state.bound.remove(&key))).await
    }

    /// Drops what is stored for a formation that has ended. A token still
    /// bound to it is lost, never used for another request.
    pub async fn forget(&self, formation_id: FormationId) -> Result<(), Error> {
        let turn = self.take_turn().await;
        let (provision, activation) = (format!("provision/{formation_id}"), format!("activation/{formation_id}/"));
        self.update(&turn, move |state| {
            let keep = |key: &String| *key != provision && !key.starts_with(&activation);
            state.bound.retain(|key, _| keep(key));
            state.admitted.retain(keep);
        })
        .await
    }

    /// One request for new tokens, with the issuer key that is valid longest.
    async fn refill(&self, turn: &Turn) -> Result<(), Error> {
        let now = self.client.clock.now();
        let not_before = self.update(turn, |state| state.not_before).await?;
        if not_before > now {
            return Err(AdmissionError::RateLimited { not_before }.into());
        }
        let key = self.issuer_keys().last().copied().cloned().ok_or(AdmissionError::NoIssuerKey)?;
        let (origin, name) = (self.client.origin(), self.attester.name().to_string());
        let (spki, authority) = (key.public_key.clone(), origin.authority().to_string());
        let count = self.capability.max_tokens_per_request.min(64) as u32;

        let (pending, digest) = {
            let (spki, authority, name) = (spki.clone(), authority.clone(), name.clone());
            blocking(move || {
                let pending = admission_blind(spki, authority, count)?;
                let blinded = pending.iter().map(|p| p.blinded_message.clone()).collect();
                let digest = admission_request_digest(name, now, key.token_key_id.to_vec(), blinded)?;
                Ok::<_, CircleMlsError>((pending, digest))
            })
            .await??
        };
        let evidence = self.attester.evidence(&digest, origin).await?;
        let blinded = pending.iter().map(|p| p.blinded_message.clone()).collect();
        let body = admission_issuance_body(name, now, key.token_key_id.to_vec(), blinded, evidence)?;

        let response = match self.client.issue_admission_tokens(body).await {
            Err(CirclePostError::Problem { problem, retry_after_seconds }) if problem.status == 429 => {
                let not_before = self.client.clock.now() + retry_after_seconds.unwrap_or(DEFAULT_RETRY_AFTER);
                self.update(turn, move |state| state.not_before = not_before).await?;
                return Err(AdmissionError::RateLimited { not_before }.into());
            }
            other => other?,
        };
        if response.token_key_id != key.token_key_id || response.blind_signatures.len() != pending.len() {
            return Err(AdmissionError::InvalidIssuance("the answer does not fit the request".into()).into());
        }
        let expected = pending.len();
        let tokens: Vec<String> = blocking(move || {
            let pairs = pending.into_iter().zip(response.blind_signatures);
            // A signature that does not verify gives no token.
            pairs
                .filter_map(|(p, signature)| admission_finalize(spki.clone(), authority.clone(), p, signature).ok())
                .filter_map(|token| admission_token_header(token).ok())
                .collect()
        })
        .await?;
        let rejected = expected - tokens.len();
        let key_id = base64url::encode(&key.token_key_id);
        self.update(turn, move |state| state.unspent.entry(key_id).or_default().extend(tokens)).await?;
        match rejected {
            0 => Ok(()),
            n => Err(AdmissionError::InvalidIssuance(format!("{n} tokens did not verify")).into()),
        }
    }
}
