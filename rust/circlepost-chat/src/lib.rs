//! circlepost-chat: the chat of the CirclePost demo apps for computers,
//! without an interface (SDK-D26). The counterpart of `CircleChatKit` in
//! Swift and `kotlin/circlepost-chat`.
//!
//! - [`FormationHub`] forms Circles over a [`Carrier`]: the local network or
//!   a shared directory. It never asks a question itself.
//! - [`payload`] is the format of a message, `circle-chat/1`.

mod carrier;
mod error;
mod hub;
pub mod payload;

pub use carrier::{Carrier, Way};
pub use error::Error;
pub use hub::{CodeEntryState, CodeOffer, FormationHub, HubEvent};
