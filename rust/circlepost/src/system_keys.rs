use std::sync::Arc;

use circlepost_core::encoding::base64url;
use keyring_core::api::CredentialStoreApi;
use keyring_core::Entry;
use zeroize::Zeroizing;

use crate::keys::{AuthorizationKey, AuthorizationKeySlot, AuthorizationKeyStore, KeyStoreError};
use crate::FormationId;

/// Keys in the key store of the operating system: the login keychain of
/// macOS, the Windows Credential Manager, or the Secret Service of a Linux or
/// FreeBSD desktop (GNOME Keyring, KDE Wallet, KeePassXC).
///
/// The store may ask the person to unlock it, so a call can block for long.
/// If there is no such store, or access is refused, every call fails; this
/// type never falls back to another store.
///
/// Other programs of the same user can read these keys on Windows and Linux.
/// macOS asks the person when a program with another signature wants one.
///
/// The keys do not leave the device: on Windows they stay out of roaming
/// profiles, since a member exists on one device only.
pub struct SystemKeyStore {
    service: String,
}

impl SystemKeyStore {
    /// `service` names the application in the system's store, for example
    /// `org.example.chat`; two applications must not share it, nor two
    /// profiles of one application. Fails if the
    /// system has no key store.
    pub fn open(service: impl Into<String>) -> Result<Self, KeyStoreError> {
        let service = service.into();
        if service.is_empty() {
            return Err(KeyStoreError::Store("the service name is empty".into()));
        }
        platform_store().map_err(store)?;
        Ok(SystemKeyStore { service })
    }

    /// One entry per key. The connection is made anew each time, so that a
    /// restart of the Secret Service does no harm.
    fn entry(&self, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<Entry, KeyStoreError> {
        let user = format!("{formation_id}.{}", slot.as_str());
        #[cfg(windows)]
        let modifiers = Some(&std::collections::HashMap::from([("persistence", "Local")]));
        #[cfg(not(windows))]
        let modifiers = None;
        platform_store().and_then(|s| s.build(&self.service, &user, modifiers)).map_err(store)
    }
}

type Platform = Arc<dyn CredentialStoreApi + Send + Sync>;

fn platform_store() -> keyring_core::Result<Platform> {
    #[cfg(target_os = "macos")]
    let store = apple_native_keyring_store::keychain::Store::new()?;
    #[cfg(windows)]
    let store = windows_native_keyring_store::Store::new()?;
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    let store = zbus_secret_service_keyring_store::Store::new()?;
    Ok(store)
}

fn store(e: keyring_core::Error) -> KeyStoreError {
    KeyStoreError::Store(e.to_string())
}

/// The keys are stored as base64url text, because KDE Wallet takes no binary
/// data.
impl AuthorizationKeyStore for SystemKeyStore {
    fn load(&self, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<Option<AuthorizationKey>, KeyStoreError> {
        match self.entry(formation_id, slot)?.get_password() {
            Ok(text) => {
                let data = base64url::decode(&Zeroizing::new(text)).ok_or(KeyStoreError::Corrupt)?;
                AuthorizationKey::from_storage(&Zeroizing::new(data)).map(Some)
            }
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(keyring_core::Error::BadEncoding(data)) => {
                drop(Zeroizing::new(data));
                Err(KeyStoreError::Corrupt)
            }
            Err(e) => Err(store(e)),
        }
    }

    fn save(&self, key: &AuthorizationKey, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<(), KeyStoreError> {
        let text = Zeroizing::new(base64url::encode(&key.to_storage()));
        self.entry(formation_id, slot)?.set_password(&text).map_err(store)
    }

    fn delete(&self, formation_id: FormationId, slot: AuthorizationKeySlot) -> Result<(), KeyStoreError> {
        match self.entry(formation_id, slot)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(store(e)),
        }
    }
}
