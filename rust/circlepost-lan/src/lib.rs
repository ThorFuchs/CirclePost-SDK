//! circlepost-lan: carries the envelopes of a formation between devices in
//! the same local network (SDK-D25; CP-FP-001 §5.3: direct, no file service,
//! no CirclePost mailbox). It speaks the format of the Android and iOS apps
//! (`LanCarrier` in Kotlin and Swift).
//!
//! Discovery is DNS-SD: a device announces and looks for `_circle-lan._tcp`
//! only while it has a formation in progress. Its instance name is random and
//! its TXT entry `t` holds the [`rendezvous`] tags of those attempts. Of two
//! devices the one with the smaller name connects over TCP.
//!
//! # What others in the network see
//!
//! The connection is not encrypted. The content of an envelope is, but
//! somebody in the same network can see that two devices take part in one
//! attempt, and the routing members of the envelopes. Anybody can announce a
//! tag they saw and be connected: hand every envelope to the engine, which
//! admits or refuses it. The carrier never reads or changes one.

mod carrier;
mod discovery;
mod frame;
pub mod rendezvous;

pub use carrier::{LanCarrier, LanEvent};
pub use discovery::SERVICE_TYPE;
pub use frame::MAX_ENVELOPE;
