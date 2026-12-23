//! Authorization keys (CP-AP-001 §2–3) and where they are stored.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use circlepost_core::rng::OsRng;
use circlepost_core::signing::SigningError;
use circlepost_core::{AuthorizationSigner, Credential, Ed25519AuthorizationKey, FormationId, KeyId, MemberId};
use circlepost_mls::AuthorizationPublicKey;
use zeroize::Zeroizing;

use crate::files;

/// A member's Ed25519 key for signing requests to the Delivery Service,
/// separate from the MLS signing key. Clones share one copy in memory, which
/// is zeroized with the last of them.
#[derive(Clone)]
pub struct AuthorizationKey(Arc<Ed25519AuthorizationKey>);

impl AuthorizationKey {
    /// A new key pair with a fresh random keyID.
    pub fn generate() -> Self {
        AuthorizationKey(Arc::new(Ed25519AuthorizationKey::generate(&mut OsRng)))
    }

    /// The key of a raw 32-octet private key (RFC 8032 seed).
    pub fn from_seed(key_id: KeyId, seed: &[u8; 32]) -> Self {
        AuthorizationKey(Arc::new(Ed25519AuthorizationKey::from_seed(key_id, seed)))
    }

    pub fn key_id(&self) -> KeyId {
        self.0.key_id()
    }

    /// Raw 32-octet public key.
    pub fn public_key(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    /// The public part, as the formation API takes it.
    pub fn formation_key(&self) -> AuthorizationPublicKey {
        AuthorizationPublicKey { key_id: self.key_id().text(), public_key: self.public_key().to_vec() }
    }

    /// Secret: the 22-character keyID, then the raw 32-octet private key. For
    /// an application's own [`AuthorizationKeyStore`]; the same form in every
    /// CirclePost SDK.
    pub fn to_storage(&self) -> Zeroizing<Vec<u8>> {
        // The full capacity at once: growing would leave a copy behind.
        let mut out = Zeroizing::new(Vec::with_capacity(54));
        out.extend_from_slice(self.key_id().text().as_bytes());
        out.extend_from_slice(self.0.seed().as_ref());
        out
    }

    /// Reads the form of [`AuthorizationKey::to_storage`].
    pub fn from_storage(data: &[u8]) -> Result<Self, KeyStoreError> {
        let (id, seed) = data.split_at_checked(22).ok_or(KeyStoreError::Corrupt)?;
        let id = std::str::from_utf8(id).ok().and_then(|t| KeyId::parse(t).ok()).ok_or(KeyStoreError::Corrupt)?;
        let seed: &[u8; 32] = seed.try_into().map_err(|_| KeyStoreError::Corrupt)?;
        Ok(Self::from_seed(id, seed))
    }
}

impl AuthorizationSigner for AuthorizationKey {
    fn key_id(&self) -> KeyId {
        self.0.key_id()
    }

    fn sign(&self, message: &[u8]) -> Result<[u8; 64], SigningError> {
        self.0.sign(message)
    }
}

/// Shows the keyID, never the key.
impl fmt::Debug for AuthorizationKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AuthorizationKey({})", self.key_id())
    }
}

/// A member of a Circle with the key that signs for it.
#[derive(Clone, Debug)]
pub struct MemberCredential {
    pub member_id: MemberId,
    pub key: AuthorizationKey,
}

impl MemberCredential {
    pub fn new(member_id: MemberId, key: AuthorizationKey) -> Self {
        MemberCredential { member_id, key }
    }

    pub(crate) fn core(&self) -> Credential<'_> {
        Credential { member_id: self.member_id, signer: &self.key }
    }
}

/// The two places for a member's keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AuthorizationKeySlot {
    /// The key that signs now.
    Active,
    /// The new key of a rotation that is not confirmed yet (CP-KL-001).
    Pending,
}

impl AuthorizationKeySlot {
    pub const ALL: [Self; 2] = [Self::Active, Self::Pending];

    /// `active` or `pending`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Pending => "pending",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyStoreError {
    /// What is stored is not an authorization key.
    #[error("the stored authorization key is corrupt")]
    Corrupt,
    /// The store failed or refused.
    #[error("key store: {0}")]
    Store(String),
}

/// Stores the authorization keys of a profile, by FormationID (known before
/// the Delivery Service assigns a CircleID) and slot.
///
/// The calls may block; this crate makes them on tokio's blocking pool.
/// `save` must be durable when it returns: a rotation sends the new key's
/// registration right after it.
pub trait AuthorizationKeyStore: Send + Sync {
    /// The stored key, or `None` if there is none. A store that cannot be
    /// read is an error, never `None`.
    fn load(&self, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<Option<AuthorizationKey>, KeyStoreError>;
    /// Stores the key and replaces an earlier one in this slot.
    fn save(&self, key: &AuthorizationKey, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<(), KeyStoreError>;
    /// Deletes the key, if there is one.
    fn delete(&self, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<(), KeyStoreError>;
}

/// Keys in memory, gone with the process. For tests.
#[derive(Default)]
pub struct InMemoryKeyStore(Mutex<HashMap<(FormationId, AuthorizationKeySlot), AuthorizationKey>>);

impl InMemoryKeyStore {
    fn keys(&self) -> std::sync::MutexGuard<'_, HashMap<(FormationId, AuthorizationKeySlot), AuthorizationKey>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl AuthorizationKeyStore for InMemoryKeyStore {
    fn load(&self, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<Option<AuthorizationKey>, KeyStoreError> {
        Ok(self.keys().get(&(formation_id, slot)).cloned())
    }

    fn save(&self, key: &AuthorizationKey, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<(), KeyStoreError> {
        self.keys().insert((formation_id, slot), key.clone());
        Ok(())
    }

    fn delete(&self, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<(), KeyStoreError> {
        self.keys().remove(&(formation_id, slot));
        Ok(())
    }
}

/// Keys as **unencrypted** files, for servers and tests.
///
/// Whoever can read the directory has the keys. On Unix the files have mode
/// 0600; on Windows they inherit the access list of the directory. An
/// application on a person's computer should use the key store of the
/// operating system instead. This crate never chooses this store by itself.
///
/// One file per key, `<FormationID>.<slot>.key`, in the form of
/// [`AuthorizationKey::to_storage`].
pub struct PlainFileKeyStore {
    directory: PathBuf,
}

impl PlainFileKeyStore {
    /// Uses `directory` and creates it, for the user only, if it is missing.
    pub fn open(directory: impl AsRef<Path>) -> Result<Self, KeyStoreError> {
        let directory = directory.as_ref().to_path_buf();
        files::create_private_dir(&directory).map_err(store)?;
        Ok(PlainFileKeyStore { directory })
    }

    fn path(&self, formation_id: FormationId, slot: AuthorizationKeySlot) -> PathBuf {
        self.directory.join(format!("{formation_id}.{}.key", slot.as_str()))
    }
}

fn store(e: std::io::Error) -> KeyStoreError {
    KeyStoreError::Store(e.to_string())
}

impl AuthorizationKeyStore for PlainFileKeyStore {
    fn load(&self, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<Option<AuthorizationKey>, KeyStoreError> {
        match std::fs::read(self.path(formation_id, slot)) {
            Ok(data) => AuthorizationKey::from_storage(&Zeroizing::new(data)).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(store(e)),
        }
    }

    fn save(&self, key: &AuthorizationKey, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<(), KeyStoreError> {
        files::replace_private_file(&self.path(formation_id, slot), &key.to_storage()).map_err(store)
    }

    fn delete(&self, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<(), KeyStoreError> {
        files::remove_file(&self.path(formation_id, slot)).map_err(store)
    }
}
