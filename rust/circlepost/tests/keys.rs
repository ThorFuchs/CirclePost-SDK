//! Authorization keys and their file store.

use circlepost::core::rng::OsRng;
use circlepost::core::AuthorizationSigner;
use circlepost::{AuthorizationKey, AuthorizationKeySlot, AuthorizationKeyStore, FormationId, KeyId, KeyStoreError, PlainFileKeyStore};

#[test]
fn the_storage_form_is_that_of_the_other_sdks() {
    let id = KeyId::parse("AAECAwQFBgcICQoLDA0ODw").unwrap();
    let key = AuthorizationKey::from_seed(id, &[7; 32]);
    let stored = key.to_storage();
    assert_eq!(stored.as_slice(), [b"AAECAwQFBgcICQoLDA0ODw".as_slice(), &[7; 32]].concat());
    let read = AuthorizationKey::from_storage(&stored).unwrap();
    assert_eq!((read.key_id(), read.public_key()), (id, key.public_key()));
    assert_eq!(read.sign(b"x").unwrap(), key.sign(b"x").unwrap());
    for bad in [&stored[..53], &[stored.as_slice(), &[0]].concat(), &[b'!'; 54], &[0xFF; 54], b""] {
        assert!(matches!(AuthorizationKey::from_storage(bad), Err(KeyStoreError::Corrupt)));
    }
    assert_eq!(format!("{key:?}"), "AuthorizationKey(AAECAwQFBgcICQoLDA0ODw)");
}

#[test]
fn the_file_store_keeps_slots_and_formations_apart() {
    use AuthorizationKeySlot::{Active, Pending};
    let dir = tempfile::tempdir().unwrap();
    let directory = dir.path().join("keys");
    let store = PlainFileKeyStore::open(&directory).unwrap();
    let (f, g) = (FormationId::random(&mut OsRng), FormationId::random(&mut OsRng));
    let (first, second) = (AuthorizationKey::generate(), AuthorizationKey::generate());
    let id = |store: &PlainFileKeyStore, f, slot| store.load(f, slot).unwrap().map(|k| k.key_id());
    assert_eq!(id(&store, f, Active), None);
    store.save(&first, f, Active).unwrap();
    store.save(&second, f, Active).unwrap();
    store.save(&first, f, Pending).unwrap();
    // A new store on the same directory reads the same keys.
    let store = PlainFileKeyStore::open(&directory).unwrap();
    assert_eq!(id(&store, f, Active), Some(second.key_id()));
    assert_eq!(id(&store, f, Pending), Some(first.key_id()));
    assert_eq!(id(&store, g, Active), None);
    let files: Vec<_> = std::fs::read_dir(&directory).unwrap().map(|e| e.unwrap()).collect();
    assert_eq!(files.len(), 2, "no temporary file stays");
    #[cfg(unix)]
    for file in &files {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }

    store.delete(f, Active).unwrap();
    store.delete(f, Active).unwrap();
    assert_eq!((id(&store, f, Active), id(&store, f, Pending)), (None, Some(first.key_id())));

    // Neither a damaged nor an unreadable key looks like a missing one.
    std::fs::write(directory.join(format!("{f}.pending.key")), b"damaged").unwrap();
    assert!(matches!(store.load(f, Pending), Err(KeyStoreError::Corrupt)));
    std::fs::create_dir(directory.join(format!("{g}.active.key"))).unwrap();
    assert!(matches!(store.load(g, Active), Err(KeyStoreError::Store(_))));
}
