use std::path::Path;

use circlepost_mls::{CircleMls, CircleMlsError};

use crate::engine::{blocking, CircleEngine};
use crate::error::Error;
use crate::files;

/// Where the engine database lives.
///
/// It holds live MLS secrets, cursors and pending records, unencrypted. It
/// must never come back from a backup or move to another device: a restored
/// MLS state would reuse key material and contradict the log (CP-MLS-001).
/// Keep its directory out of backups.
pub struct CircleStorage;

impl CircleStorage {
    /// File name of the engine database inside its directory, the same in
    /// every CirclePost SDK.
    pub const DATABASE_NAME: &'static str = "circle-mls.sqlite";

    /// Opens (or creates) the engine database in `directory`, which is
    /// created if needed. What this creates, only the user can read.
    ///
    /// Several processes can use one directory: files in `locks` make their
    /// commands on one Circle wait for each other. Within a process open it
    /// once and clone the [`CircleEngine`]. The directory must be on a local
    /// disk.
    pub async fn open_engine(directory: impl AsRef<Path>) -> Result<CircleEngine, Error> {
        let directory = directory.as_ref().to_path_buf();
        blocking(move || {
            let path = directory.join(Self::DATABASE_NAME);
            let storage = |e: std::io::Error| CircleMlsError::Storage(format!("{}: {e}", path.display()));
            files::create_private_dir(&directory).map_err(storage)?;
            files::create_private_file(&path).map_err(storage)?;
            let text = path.to_str().ok_or_else(|| CircleMlsError::InvalidInput("the path is not UTF-8".into()))?;
            let locks = directory.join("locks");
            files::create_private_dir(&locks).map_err(storage)?;
            Ok(CircleEngine::with_locks(CircleMls::open(text)?, locks))
        })
        .await?
    }
}
