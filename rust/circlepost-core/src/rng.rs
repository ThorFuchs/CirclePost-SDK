//! Injected randomness (SDK-D16 item 3). The core never reads the clock or
//! the OS random source on its own initiative: every nonce, identifier and
//! key comes through an `Rng` the caller passes in, so that tests are
//! deterministic and platforms can supply their own source.

/// A source of cryptographically secure random octets.
pub trait Rng {
    fn fill(&mut self, out: &mut [u8]);
}

/// The operating system CSPRNG (`getrandom`). Panics if the OS source fails,
/// which is not recoverable for a client that must sign fresh nonces.
#[derive(Default, Clone, Copy, Debug)]
pub struct OsRng;

impl Rng for OsRng {
    fn fill(&mut self, out: &mut [u8]) {
        getrandom::getrandom(out).expect("OS random source unavailable");
    }
}

/// Deterministic octets for tests only: a counter, never secret.
#[derive(Clone, Debug, Default)]
pub struct CountingRng {
    next: u8,
}

impl CountingRng {
    pub fn starting_at(next: u8) -> Self {
        CountingRng { next }
    }
}

impl Rng for CountingRng {
    fn fill(&mut self, out: &mut [u8]) {
        for b in out {
            *b = self.next;
            self.next = self.next.wrapping_add(1);
        }
    }
}
