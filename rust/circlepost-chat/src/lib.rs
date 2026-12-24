//! circlepost-chat: the chat of the CirclePost demo apps for computers,
//! without an interface (SDK-D26). The counterpart of `CircleChatKit` in
//! Swift and `kotlin/circlepost-chat`.
//!
//! - [`ChatDevice`] is a whole chat app but its interface: it takes a
//!   [`Command`] and publishes its [`State`], both also as JSON.
//! - [`FormationHub`] forms Circles over a [`Carrier`]: the local network or
//!   a shared directory. It never asks a question itself.
//! - [`payload`] is the format of a message, `circle-chat/1`.

mod api;
mod carrier;
mod chat;
mod device;
mod error;
mod history;
mod hub;
pub mod payload;
mod terminal;

pub use api::{Circle, CodeEntry, Command, Failure, Formation, LocalNetwork, Member, Person, Reply, SlotPairing, Stage, State};
pub use carrier::{Carrier, Way};
pub use device::{ChatDevice, ClientFactory};
pub use error::Error;
pub use history::{Delivery, Message};
pub use hub::{CodeEntryState, CodeOffer, FormationHub, HubEvent};
pub use terminal::visible;
