use std::sync::Arc;

use crate::client::CirclePostClient;
use crate::engine::{blocking, CircleEngine, Turn};
use crate::error::Error;
use crate::keys::{AuthorizationKey, AuthorizationKeySlot, AuthorizationKeyStore, KeyStoreError, MemberCredential};
use crate::session::CircleSession;
use crate::{CircleId, FormationId, LeaveOutcome, MemberId};

/// One member of one Circle with its keys in an [`AuthorizationKeyStore`].
///
/// - Sessions sign with the stored active key.
/// - A rotation stores the new key as pending before its first request and
///   makes it active only once confirmed (CP-KL-001).
/// - [`CircleMember::recover`] finishes a rotation that was interrupted.
/// - Erasing the Circle deletes its keys.
///
/// The keys are stored under the FormationID, which exists before the
/// Delivery Service assigns a CircleID.
#[derive(Clone)]
pub struct CircleMember {
    engine: CircleEngine,
    client: CirclePostClient,
    member_id: MemberId,
    formation_id: FormationId,
    circle_id: CircleId,
    keys: Arc<dyn AuthorizationKeyStore>,
}

impl CircleMember {
    /// The member that `formation_id` made of this device. Fails with
    /// [`Error::CircleIdNotAssigned`] before the Circle is provisioned.
    pub async fn open(
        engine: CircleEngine,
        client: CirclePostClient,
        formation_id: FormationId,
        keys: Arc<dyn AuthorizationKeyStore>,
    ) -> Result<Self, Error> {
        let status = engine.formation_status(&formation_id.text()).await?;
        let id = |text: &str| CircleId::parse(text).map_err(|e| Error::Internal(e.to_string()));
        let circle_id = status.circle_id.ok_or_else(|| Error::CircleIdNotAssigned { formation_id: formation_id.text() })?;
        Ok(CircleMember { engine, client, member_id: id(&status.member_id)?, formation_id, circle_id: id(&circle_id)?, keys })
    }

    pub fn engine(&self) -> &CircleEngine {
        &self.engine
    }

    pub fn member_id(&self) -> MemberId {
        self.member_id
    }

    pub fn formation_id(&self) -> FormationId {
        self.formation_id
    }

    pub fn circle_id(&self) -> CircleId {
        self.circle_id
    }

    /// Runs `work` with the key store on the blocking pool.
    async fn with_keys<T: Send + 'static>(
        &self,
        turn: &Turn,
        work: impl FnOnce(&dyn AuthorizationKeyStore, FormationId) -> Result<T, KeyStoreError> + Send + 'static,
    ) -> Result<T, Error> {
        let (keys, formation_id, turn) = (self.keys.clone(), self.formation_id, turn.clone());
        let result = blocking(move || {
            let _turn = turn;
            work(keys.as_ref(), formation_id)
        });
        Ok(result.await??)
    }

    /// The turn for this member's key slots.
    async fn key_turn(&self) -> Result<Turn, Error> {
        self.engine.turn(format!("keys/{}", self.formation_id)).await
    }

    /// Stores the key chosen at formation as the active key. An application
    /// normally does this on the key store as soon as the formation starts.
    pub async fn adopt(&self, formation_key: AuthorizationKey) -> Result<(), Error> {
        let turn = self.key_turn().await?;
        self.with_keys(&turn, move |keys, id| keys.save(&formation_key, id, AuthorizationKeySlot::Active)).await
    }

    /// The stored active key with the MemberID.
    pub async fn credential(&self) -> Result<MemberCredential, Error> {
        let (keys, id) = (self.keys.clone(), self.formation_id);
        let key = blocking(move || keys.load(id, AuthorizationKeySlot::Active)).await??;
        let key = key.ok_or_else(|| Error::NoAuthorizationKey { formation_id: self.formation_id.text() })?;
        Ok(MemberCredential::new(self.member_id, key))
    }

    /// A session that signs with the stored active key.
    pub async fn session(&self) -> Result<CircleSession, Error> {
        Ok(CircleSession::new(self.engine.clone(), self.client.clone(), self.credential().await?, self.circle_id))
    }

    /// Finishes an interrupted rotation. Call it once at startup, before
    /// [`CircleMember::session`]. Returns whether there was one.
    pub async fn recover(&self) -> Result<bool, Error> {
        let turn = self.key_turn().await?;
        let pending = self
            .with_keys(&turn, |keys, id| {
                let Some(pending) = keys.load(id, AuthorizationKeySlot::Pending)? else { return Ok(None) };
                let active = keys.load(id, AuthorizationKeySlot::Active)?;
                if active.is_some_and(|active| active.key_id() == pending.key_id()) {
                    // Stopped after the promotion, before the slot was cleared.
                    keys.delete(id, AuthorizationKeySlot::Pending)?;
                    return Ok(Some(None));
                }
                Ok(Some(Some(pending)))
            })
            .await?;
        match pending {
            None => Ok(false),
            Some(None) => Ok(true),
            Some(Some(key)) => self.rotate(&turn, key).await.map(|_| true),
        }
    }

    /// Rotates to a fresh key, or finishes a rotation that is pending.
    /// Returns the session that signs with the new key.
    pub async fn rotate_key(&self) -> Result<CircleSession, Error> {
        let turn = self.key_turn().await?;
        let pending = self.with_keys(&turn, |keys, id| keys.load(id, AuthorizationKeySlot::Pending)).await?;
        self.rotate(&turn, pending.unwrap_or_else(AuthorizationKey::generate)).await
    }

    async fn rotate(&self, turn: &Turn, next: AuthorizationKey) -> Result<CircleSession, Error> {
        let current = self.session().await?;
        let (keys, id, retaining) = (self.keys.clone(), self.formation_id, turn.clone());
        let retain = move |key: &AuthorizationKey| {
            let _turn = retaining;
            keys.save(key, id, AuthorizationKeySlot::Pending)
        };
        match current.rotate_authorization_key(next, retain).await {
            Ok(credential) => {
                // A crash between the two steps leaves the new key in both
                // slots, which recover() settles.
                let key = credential.key.clone();
                self.with_keys(turn, move |keys, id| {
                    keys.save(&key, id, AuthorizationKeySlot::Active)?;
                    keys.delete(id, AuthorizationKeySlot::Pending)
                })
                .await?;
                Ok(current.with_credential(credential))
            }
            Err(e @ Error::RotationExpired { .. }) => {
                // The old key is still active; the expired one is spent.
                self.with_keys(turn, |keys, id| keys.delete(id, AuthorizationKeySlot::Pending)).await?;
                Err(e)
            }
            Err(e) => Err(e),
        }
    }

    /// Leaves the Circle; see [`CircleSession::leave`].
    pub async fn leave(&self) -> Result<LeaveOutcome, Error> {
        self.session().await?.leave().await
    }

    /// Erases the MLS state as [`CircleSession::erase`] does, then deletes
    /// this Circle's keys.
    pub async fn erase(&self, abandon: bool) -> Result<(), Error> {
        let keys_turn = self.key_turn().await?;
        let circle = self.circle_id.text();
        let turn = self.engine.turn(format!("circle/{circle}")).await?;
        self.engine
            .call(move |mls| {
                let _turn = turn;
                mls.erase(&circle, abandon)
            })
            .await?;
        self.with_keys(&keys_turn, |keys, id| AuthorizationKeySlot::ALL.iter().try_for_each(|slot| keys.delete(id, *slot))).await
    }
}
