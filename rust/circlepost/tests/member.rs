//! `CircleMember`: the life of the authorization keys; and the storage.

mod common;

use std::sync::Arc;

use circlepost::{
    AuthorizationKey, AuthorizationKeySlot, AuthorizationKeyStore, CircleMember, CirclePostError, CircleStorage, Error, FormationId,
    InMemoryKeyStore, Phase,
};
use common::*;

struct Fixture {
    pair: ActivatedPair,
    keys: Arc<InMemoryKeyStore>,
    formation: FormationId,
}

impl Fixture {
    async fn new() -> Self {
        let pair = ActivatedPair::new().await;
        let formation = FormationId::parse(&pair.members[0].formation_id).unwrap();
        Fixture { pair, keys: Arc::default(), formation }
    }

    /// The member as an application opens it at startup.
    async fn member(&self) -> CircleMember {
        CircleMember::open(self.pair.members[0].engine.clone(), self.pair.client.clone(), self.formation, self.keys.clone()).await.unwrap()
    }

    async fn adopted(&self) -> CircleMember {
        let member = self.member().await;
        member.adopt(self.pair.members[0].credential.key.clone()).await.unwrap();
        member
    }

    fn save(&self, key: &AuthorizationKey, slot: AuthorizationKeySlot) {
        self.keys.save(key, self.formation, slot).unwrap();
    }

    fn key(&self, slot: AuthorizationKeySlot) -> Option<String> {
        self.keys.load(self.formation, slot).unwrap().map(|k| k.key_id().text())
    }
}

use AuthorizationKeySlot::{Active, Pending};

#[tokio::test]
async fn a_confirmed_key_becomes_active_and_the_old_one_is_retired() {
    let f = Fixture::new().await;
    let a = f.adopted().await;
    let old = &f.pair.sessions[0];
    assert!(!a.recover().await.unwrap(), "nothing pending");
    let rotated = a.rotate_key().await.unwrap();
    let active = f.key(Active).unwrap();
    assert_ne!(active, old.credential().key.key_id().text());
    assert_eq!(active, rotated.credential().key.key_id().text());
    assert_eq!(f.key(Pending), None);
    assert_eq!(f.pair.provider.rotations(a.circle_id()), [(active, true)]);
    accepted_at(1, a.session().await.unwrap().send("neu", None).await.unwrap());
    let Err(Error::CirclePost(CirclePostError::Problem { problem, .. })) = old.pull().await else { panic!() };
    assert_eq!(problem.code, "circlepost.authorization_key_inactive");
}

#[tokio::test]
async fn recover_finishes_a_rotation_interrupted_after_phase_one() {
    let f = Fixture::new().await;
    let a = f.adopted().await;
    let next = AuthorizationKey::generate();
    f.save(&next, Pending);
    f.pair.client.register_key_rotation(a.circle_id(), &next, &f.pair.members[0].credential).await.unwrap();
    let id = next.key_id().text();
    assert_eq!(f.pair.provider.rotations(a.circle_id()), [(id.clone(), false)]);

    let restarted = f.member().await;
    assert!(restarted.recover().await.unwrap());
    assert_eq!((f.key(Active), f.key(Pending)), (Some(id.clone()), None));
    assert_eq!(f.pair.provider.rotations(a.circle_id()), [(id, true)]);
    assert!(!restarted.recover().await.unwrap());
}

#[tokio::test]
async fn recover_settles_a_rotation_confirmed_before_the_promotion() {
    let f = Fixture::new().await;
    let a = f.adopted().await;
    let next = AuthorizationKey::generate();
    let (keys, formation) = (f.keys.clone(), f.formation);
    f.pair.sessions[0].rotate_authorization_key(next.clone(), move |k| keys.save(k, formation, Pending)).await.unwrap();
    assert_ne!(f.key(Active), f.key(Pending));
    // The retired key is refused; the repeated confirmation succeeds.
    assert!(a.recover().await.unwrap());
    assert_eq!((f.key(Active), f.key(Pending)), (Some(next.key_id().text()), None));
    accepted_at(1, a.session().await.unwrap().send("weiter", None).await.unwrap());
    // Stopped between promotion and clearing the pending slot.
    f.save(&next, Pending);
    let before = f.pair.provider.requests();
    assert!(a.recover().await.unwrap());
    assert_eq!((f.key(Pending), f.pair.provider.requests()), (None, before));
}

#[tokio::test]
async fn an_expired_rotation_drops_the_new_key_and_keeps_the_old_one() {
    let f = Fixture::new().await;
    let a = f.adopted().await;
    let active = f.key(Active);
    let spent = AuthorizationKey::generate();
    f.save(&spent, Pending);
    f.pair.provider.state().script.extend([
        problem(409, "circlepost.authorization_key_rotation_conflict"),
        problem(410, "circlepost.authorization_key_rotation_expired"),
    ]);
    assert_eq!(a.recover().await, Err(Error::RotationExpired { new_key_id: spent.key_id() }));
    assert_eq!((f.key(Active), f.key(Pending)), (active, None));
    assert_ne!(a.rotate_key().await.unwrap().credential().key.key_id(), spent.key_id());
}

/// Two rotations at once must not overwrite each other's pending key.
#[tokio::test(flavor = "multi_thread")]
async fn parallel_rotations_run_one_after_another() {
    let f = Fixture::new().await;
    let (a, b) = (f.adopted().await, f.member().await);
    let (x, y) = tokio::join!(tokio::spawn(async move { a.rotate_key().await }), tokio::spawn(async move { b.rotate_key().await }));
    let (x, y) = (x.unwrap().unwrap(), y.unwrap().unwrap());
    let rotations = f.pair.provider.rotations(x.circle_id());
    assert_eq!(rotations.iter().filter(|(_, confirmed)| *confirmed).count(), 2);
    let active = f.key(Active).unwrap();
    assert!([x, y].iter().any(|s| s.credential().key.key_id().text() == active));
    accepted_at(1, f.member().await.session().await.unwrap().send("neu", None).await.unwrap());
}

#[tokio::test]
async fn erase_deletes_the_keys() {
    let f = Fixture::new().await;
    let a = f.adopted().await;
    f.save(&AuthorizationKey::generate(), Pending);
    a.erase(true).await.unwrap();
    assert_eq!((f.key(Active), f.key(Pending)), (None, None));
    assert_eq!(f.pair.sessions[0].status().await.unwrap().phase, Phase::Erased);
    assert!(matches!(a.session().await, Err(Error::NoAuthorizationKey { .. })));
}

#[tokio::test]
async fn the_engine_opens_in_its_own_private_directory() {
    let dir = tempfile::tempdir().unwrap();
    let directory = dir.path().join("a/Circle");
    let engine = CircleStorage::open_engine(&directory).await.unwrap();
    let created = {
        let key = AuthorizationKey::generate().formation_key();
        engine.call(move |mls| mls.formation_create(FAKE_ORIGIN.into(), "Anna".into(), vec!["Eva".into()], key, 1_796_040_000)).await.unwrap()
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&directory), 0o700);
        assert_eq!(mode(&directory.join("locks")), 0o700);
        // The write-ahead log holds the same secrets as the database.
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                continue;
            }
            assert_eq!(mode(&path), 0o600, "{}", path.display());
        }
    }
    drop(engine);
    let again = CircleStorage::open_engine(&directory).await.unwrap();
    assert_eq!(again.formation_status(&created.formation_id).await.unwrap().formation_id, created.formation_id);
}
