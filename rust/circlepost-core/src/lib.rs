//! circlepost-core: the sans-I/O CirclePost V1 client protocol core
//! (SDK-D16).
//!
//! It holds every protocol rule that does not need the platform: wire
//! types and strict JSON, RFC 8785 canonicalization, RFC 9421 request
//! signing, the response contract and typed calls. It performs no I/O and
//! reads neither the clock nor the OS random source on its own: time comes
//! with every call and randomness through [`rng::Rng`]. A driver sends the
//! requests it prepares (see [`effect`]).
//!
//! Edition: CirclePost `0.1.0-draft.23`, frozen baseline F2 (CP-E02 in force).

pub mod client;
pub mod contract;
pub mod effect;
pub mod encoding;
pub mod engine;
pub mod formation;
pub mod http;
pub mod json;
pub mod model;
pub mod operation;
pub mod response;
pub mod rng;
pub mod session;
pub mod signing;

pub use client::{CirclePostClient, Credential, PreparedCall, Reply};
pub use effect::{Effect, Exchanges, Input, RequestId};
pub use encoding::{CircleId, DeliveryOrigin, FormationId, Id16, KeyId, MemberId, MessageId};
pub use http::{HttpRequest, HttpResponse, TransportFailure};
pub use model::EDITION;
pub use response::CirclePostError;
pub use signing::{AuthorizationSigner, Ed25519AuthorizationKey};
