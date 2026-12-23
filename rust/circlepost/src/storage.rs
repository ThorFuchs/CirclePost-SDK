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
    /// Open a database once per process and clone the [`CircleEngine`]: only
    /// clones know of each other's running commands.
    pub async fn open_engine(directory: impl AsRef<Path>) -> Result<CircleEngine, Error> {
        let directory = directory.as_ref().to_path_buf();
        blocking(move || {
            let path = directory.join(Self::DATABASE_NAME);
            let storage = |e: std::io::Error| CircleMlsError::Storage(format!("{}: {e}", path.display()));
            files::create_private_dir(&directory).map_err(storage)?;
            files::create_private_file(&path).map_err(storage)?;
            let text = path.to_str().ok_or_else(|| CircleMlsError::InvalidInput("the path is not UTF-8".into()))?;
            Ok(CircleEngine::new(CircleMls::open(text)?))
        })
        .await?
    }
}
