use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use circlepost_mls::{CircleMls, FormationStatus};
use tokio::sync::OwnedMutexGuard;

use crate::error::Error;
use crate::CircleId;

/// Runs `work` on tokio's blocking pool. Once started it runs to its end,
/// also when the returned future is dropped.
pub(crate) async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, Error> {
    match tokio::task::spawn_blocking(work).await {
        Ok(value) => Ok(value),
        Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
        Err(_) => Err(Error::RuntimeStopped),
    }
}

/// Permission to change one Circle, formation or key. Work on the blocking
/// pool holds a clone, so that a command whose future was dropped has really
/// ended before the next one starts.
pub(crate) type Turn = Arc<OwnedMutexGuard<()>>;

/// A shared handle to the engine database. Clones refer to the same engine.
#[derive(Clone)]
pub struct CircleEngine {
    mls: Arc<CircleMls>,
    turns: Arc<Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>>,
}

impl CircleEngine {
    pub fn new(mls: CircleMls) -> Self {
        CircleEngine { mls: Arc::new(mls), turns: Arc::default() }
    }

    /// The engine itself, with the formation API. Its calls block on SQLite
    /// and MLS work; in async code use [`CircleEngine::call`].
    pub fn mls(&self) -> &CircleMls {
        &self.mls
    }

    /// Runs `work` with the engine on tokio's blocking pool.
    pub async fn call<T, E>(&self, work: impl FnOnce(&CircleMls) -> Result<T, E> + Send + 'static) -> Result<T, Error>
    where
        T: Send + 'static,
        E: Into<Error> + Send + 'static,
    {
        let mls = self.mls.clone();
        blocking(move || work(&mls)).await?.map_err(Into::into)
    }

    /// The state of a formation.
    pub async fn formation_status(&self, formation_id: &str) -> Result<FormationStatus, Error> {
        let id = formation_id.to_string();
        self.call(move |mls| mls.formation_status(id)).await
    }

    /// The CircleID that the Delivery Service assigned to this formation, or
    /// `None` before its first validated answer. Ordinary operations address
    /// the Circle by this value, never by the FormationID.
    pub async fn pinned_circle_id(&self, formation_id: &str) -> Result<Option<CircleId>, Error> {
        let status = self.formation_status(formation_id).await?;
        status.circle_id.map(|id| CircleId::parse(&id).map_err(|e| Error::Internal(e.to_string()))).transpose()
    }

    /// Waits until no other command runs for `scope`.
    pub(crate) async fn turn(&self, scope: String) -> Turn {
        let mutex = {
            let mut turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
            turns.retain(|_, m| m.strong_count() > 0);
            match turns.get(&scope).and_then(Weak::upgrade) {
                Some(mutex) => mutex,
                None => {
                    let mutex = Arc::new(tokio::sync::Mutex::new(()));
                    turns.insert(scope, Arc::downgrade(&mutex));
                    mutex
                }
            }
        };
        Arc::new(mutex.lock_owned().await)
    }
}
