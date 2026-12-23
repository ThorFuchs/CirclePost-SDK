//! `SystemKeyStore` against the key store of this computer. The tests write
//! to it, under a service name of their own, and ask for no permission; so
//! they run only when called: scripts/system-keys-test.sh.
#![cfg(all(feature = "system-keys", any(target_os = "macos", windows, target_os = "linux")))]

use circlepost::core::rng::OsRng;
use circlepost::{AuthorizationKey, AuthorizationKeySlot, AuthorizationKeyStore, FormationId, KeyStoreError, SystemKeyStore};
use AuthorizationKeySlot::{Active, Pending};

fn service() -> String {
    format!("org.circlepost.test.{}", FormationId::random(&mut OsRng))
}

#[test]
#[ignore = "writes to the system's key store: scripts/system-keys-test.sh"]
fn keys_are_kept_apart_replaced_and_deleted() {
    let service = service();
    let open = || SystemKeyStore::open(&*service).unwrap();
    let id = |f, slot| open().load(f, slot).unwrap().map(|k| (k.key_id(), k.public_key()));
    let of = |k: &AuthorizationKey| Some((k.key_id(), k.public_key()));
    let (f, g) = (FormationId::random(&mut OsRng), FormationId::random(&mut OsRng));
    let (first, second) = (AuthorizationKey::generate(), AuthorizationKey::generate());

    assert_eq!(id(f, Active), None);
    open().save(&first, f, Active).unwrap();
    open().save(&second, f, Active).unwrap();
    open().save(&first, f, Pending).unwrap();
    open().save(&first, g, Active).unwrap();
    assert_eq!((id(f, Active), id(f, Pending), id(g, Active)), (of(&second), of(&first), of(&first)));
    let other = SystemKeyStore::open(format!("{service}.other")).unwrap();
    assert!(other.load(f, Active).unwrap().is_none(), "another application");

    for (f, slot) in [(f, Active), (f, Active), (f, Pending), (g, Active)] {
        open().delete(f, slot).unwrap();
        assert_eq!(id(f, slot), None);
    }
}

/// An application on tokio calls the store on the blocking pool.
#[tokio::test]
#[ignore = "writes to the system's key store: scripts/system-keys-test.sh"]
async fn works_on_the_blocking_pool() {
    let work = || {
        let store = SystemKeyStore::open(service())?;
        let (key, f) = (AuthorizationKey::generate(), FormationId::random(&mut OsRng));
        store.save(&key, f, Active)?;
        let loaded = store.load(f, Active)?.map(|k| k.key_id());
        store.delete(f, Active)?;
        assert_eq!(loaded, Some(key.key_id()));
        Ok::<_, KeyStoreError>(())
    };
    let all = (0..4).map(|_| tokio::task::spawn_blocking(work)).collect::<Vec<_>>();
    for one in all {
        one.await.unwrap().unwrap();
    }
}

/// Run without a Secret Service.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a session without a key store: scripts/system-keys-test.sh"]
fn a_missing_store_is_an_error() {
    assert!(matches!(SystemKeyStore::open(service()), Err(KeyStoreError::Store(_))));
}

/// Run with a locked keyring that nobody can unlock.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a locked keyring: scripts/system-keys-test.sh"]
fn a_locked_store_is_an_error_and_never_a_missing_key() {
    let store = SystemKeyStore::open("org.circlepost.test.locked").unwrap();
    let f = FormationId::parse("AAECAwQFBgcICQoLDA0ODw").unwrap();
    assert!(matches!(store.load(f, Active), Err(KeyStoreError::Store(_))));
}

/// Leaves the key that the test with the locked keyring looks for.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "prepares the test with a locked keyring: scripts/system-keys-test.sh"]
fn leave_a_key_behind() {
    let store = SystemKeyStore::open("org.circlepost.test.locked").unwrap();
    let f = FormationId::parse("AAECAwQFBgcICQoLDA0ODw").unwrap();
    store.save(&AuthorizationKey::generate(), f, Active).unwrap();
}
