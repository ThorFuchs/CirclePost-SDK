//! The effect loop that drives the core (SDK-D16 item 3).
//!
//! The core never performs I/O. A driver (the tokio SDK, the Swift or Kotlin
//! SDK over FFI, a CLI or a test) repeats one step:
//!
//! 1. it passes an [`Input`]: the result of an earlier request or a clock
//!    tick with the current time;
//! 2. the core updates its state and returns [`Effect`]s: requests to send
//!    and the next time it wants to be woken;
//! 3. the driver performs the effects and feeds their results back.
//!
//! S15a provides the request bookkeeping ([`Exchanges`]). The session and
//! formation state machines (S15b) add carrier messages and application
//! events to the same two enums.

use std::collections::BTreeMap;

use crate::client::{PreparedCall, Reply};
use crate::http::{HttpRequest, HttpResponse, TransportFailure};
use crate::response::CirclePostError;

/// Identifies one request between [`Effect::Send`] and [`Input::Response`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestId(pub u64);

/// Something the driver must do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Send this request exactly once and report the result as
    /// [`Input::Response`] with the same id. Never retry silently.
    Send { id: RequestId, request: HttpRequest },
    /// Pass [`Input::Tick`] at or after this UTC Unix second.
    WakeAt(u64),
}

/// Something that happened outside the core.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Response { id: RequestId, result: Result<HttpResponse, TransportFailure> },
    Tick { now: u64 },
}

/// Requests in flight and the calls they belong to.
#[derive(Debug, Default)]
pub struct Exchanges {
    next: u64,
    pending: BTreeMap<RequestId, PreparedCall>,
}

impl Exchanges {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a prepared call and returns the effect that sends it.
    pub fn start(&mut self, call: PreparedCall) -> Effect {
        self.next += 1;
        let id = RequestId(self.next);
        let request = call.request.clone();
        self.pending.insert(id, call);
        Effect::Send { id, request }
    }

    /// Completes a request. `None` for an id that is not in flight (a
    /// duplicate or stale answer), which the caller ignores.
    pub fn complete(
        &mut self,
        id: RequestId,
        result: Result<HttpResponse, TransportFailure>,
    ) -> Option<(PreparedCall, Result<Reply, CirclePostError>)> {
        let call = self.pending.remove(&id)?;
        let reply = call.complete(result);
        Some((call, reply))
    }

    pub fn in_flight(&self) -> usize {
        self.pending.len()
    }
}
