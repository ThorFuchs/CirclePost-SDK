//! circlepost-mls: the CP-MLS-001 (circlepost-mls-v1) client engine facade over
//! OpenMLS 0.9.2 (SDK-D01). It exposes only the operations of the Circle
//! profile and keeps all engine state, cursor, outbox and app events in one
//! SQLite database, changed by one transaction per operation.

pub mod admission;
mod circle;
mod code_pairing_api;
mod error;
mod formation_api;
/// CP-FP-001 formation, now in `circlepost-core` (SDK-D18).
pub use circlepost_core::formation;
pub mod profile;
mod provider;
pub mod session_engine;
mod store;
mod types;

pub use admission::*;
pub use circle::CircleMls;
pub use code_pairing_api::*;
pub use error::{CircleMlsError, Result};
pub use formation_api::*;
pub use types::*;

uniffi::setup_scaffolding!();
