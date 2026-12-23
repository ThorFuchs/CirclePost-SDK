//! circlepost: the CirclePost SDK for Rust applications (SDK-D16, SDK-D24).
//!
//! The protocol runs in `circlepost-core` and the MLS state in
//! `circlepost-mls`. This crate adds what an application on tokio needs
//! around them: an HTTPS transport, a store for authorization keys, and the
//! types that tie the two crates together. The names follow the Swift module
//! `CirclePost` and the Kotlin package `org.circlepost`.
//!
//! 1. [`CircleStorage`] opens the engine database.
//! 2. The formation itself (pairing, consent, finalization) runs on
//!    [`CircleEngine::mls`]; the application carries its envelopes.
//! 3. [`FormationDeliveryDriver`] provisions and activates the Circle.
//! 4. [`CircleMember`] keeps the member's keys and opens a [`CircleSession`]
//!    to send, pull and leave.
//! 5. [`CircleWatch`] keeps pulling and hands out what is new.
//!
//! # Features
//!
//! `system-keys`, on by default, adds `SystemKeyStore`: the keys in the key
//! store of the operating system (macOS, Windows, Linux, FreeBSD). A server
//! can turn it off.
//!
//! # Blocking work and cancellation
//!
//! Engine and key store calls run on tokio's blocking pool, so the crate
//! needs a tokio runtime with time and I/O enabled. A Circle runs one command
//! at a time; further ones wait. A dropped future stops at the next request:
//! what the engine has recorded by then stays, exactly as after a crash, and
//! [`CircleSession::resume_pending`], [`CircleSession::leave`] or
//! [`CircleMember::recover`] settles it.

pub mod admission;
mod client;
mod clock;
mod engine;
mod error;
mod files;
mod formation;
mod keys;
mod member;
mod session;
mod storage;
#[cfg(all(feature = "system-keys", any(target_os = "macos", windows, target_os = "linux", target_os = "freebsd")))]
mod system_keys;
mod transport;
mod watch;

pub use admission::{AdmissionAttester, AdmissionBinding, AdmissionError, AdmissionWallet, EnrollmentTokenAttester};
pub use client::CirclePostClient;
pub use clock::{Clock, SystemClock};
pub use engine::CircleEngine;
pub use error::Error;
pub use formation::{FormationDeliveryDriver, FormationDeliveryRun};
pub use keys::{
    AuthorizationKey, AuthorizationKeySlot, AuthorizationKeyStore, InMemoryKeyStore, KeyStoreError, MemberCredential, PlainFileKeyStore,
};
pub use member::CircleMember;
pub use session::CircleSession;
pub use storage::CircleStorage;
#[cfg(all(feature = "system-keys", any(target_os = "macos", windows, target_os = "linux", target_os = "freebsd")))]
pub use system_keys::SystemKeyStore;
pub use transport::{BoxFuture, HttpTransport, HttpTransportBuilder, Transport};
pub use watch::{CircleWatch, WatchUpdate, WatchWaker};

/// The wire types and identifiers of the protocol core.
pub use circlepost_core as core;
/// The MLS engine with its formation API.
pub use circlepost_mls as mls;

pub use circlepost_core::session::{LeaveOutcome, PullResult, SendOutcome};
pub use circlepost_core::{CircleId, CirclePostError, DeliveryOrigin, FormationId, HttpRequest, HttpResponse, KeyId, MemberId, MessageId, TransportFailure};
pub use circlepost_mls::{CircleEvent, EngineStatus, EventKind, IntentState, Phase};
