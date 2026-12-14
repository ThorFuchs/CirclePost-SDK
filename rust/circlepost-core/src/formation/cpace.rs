//! CPace-Ristretto255-SHA512 for CP-PC-001 (PC-6, errata CP-E03 and CP-E04),
//! over the admitted `pakery-cpace` 0.6.2 (SDK-D19).
//!
//! CPace runs in the initiator-responder setting of draft-irtf-cfrg-cpace-21
//! (`transcript_ir`). CPace party A is the one that speaks first: the
//! **invitee**, whose share travels in C1 (`yb` on the wire) with
//! `ADa = "CirclePost/code/1/invitee"`. Party B is the CirclePost
//! **initiator**, whose share travels in C2 (`ya` on the wire) with
//! `ADb = "CirclePost/code/1/initiator"`. The wire names are CirclePost's and
//! do not follow the CPace letters.
//!
//! Shares are checked by the library: a non-canonical ristretto255 encoding
//! or the identity is rejected, and so is an identity shared point K.

use pakery_cpace::{CpaceInitiator, CpaceMode, CpaceResponder, InitiatorState};
use pakery_crypto::CpaceRistretto255;
use zeroize::Zeroizing;

use super::code::{AD_INITIATOR, AD_INVITEE, SHARE_BYTES};
use crate::engine::{EngineError, Result};
use crate::rng::Rng;

const MODE: CpaceMode = CpaceMode::InitiatorResponder;

/// The CPace inputs fixed by PC-7.
pub struct Inputs<'a> {
    pub prs: &'a [u8],
    pub ci: &'a [u8],
    pub sid: &'a [u8; 16],
}

fn rejected(_: pakery_cpace::CpaceError) -> EngineError {
    EngineError::InvalidInput("CPace share rejected".into())
}

fn share(bytes: Vec<u8>) -> [u8; SHARE_BYTES] {
    bytes.try_into().expect("ristretto255 encodings are 32 octets")
}

/// CPace party A (the invitee) between sending its share and receiving B's.
/// The scalar is erased when this is dropped or finished.
pub struct PartyA {
    state: InitiatorState<CpaceRistretto255>,
}

impl PartyA {
    /// A's share (the invitee's `yb` in C1).
    pub fn start(inputs: &Inputs, rng: &mut dyn Rng) -> Result<(Self, [u8; SHARE_BYTES])> {
        let (ya, state) =
            CpaceInitiator::<CpaceRistretto255>::start(inputs.prs, inputs.ci, inputs.sid, AD_INVITEE, &mut RngAdapter(rng))
                .map_err(rejected)?;
        Ok((Self { state }, share(ya)))
    }

    /// The ISK from B's share (the initiator's `ya` in C2).
    pub fn finish(self, b_share: &[u8; SHARE_BYTES]) -> Result<Zeroizing<Vec<u8>>> {
        let out = self.state.finish(b_share, AD_INITIATOR, MODE).map_err(rejected)?;
        Ok(Zeroizing::new(out.isk.as_bytes().to_vec()))
    }
}

/// CPace party B (the initiator): its share (`ya` in C2) and the ISK, from
/// A's share (`yb` in C1).
pub fn respond(inputs: &Inputs, a_share: &[u8; SHARE_BYTES], rng: &mut dyn Rng) -> Result<([u8; SHARE_BYTES], Zeroizing<Vec<u8>>)> {
    let (yb, out) = CpaceResponder::<CpaceRistretto255>::respond(
        a_share,
        inputs.prs,
        inputs.ci,
        inputs.sid,
        AD_INVITEE,
        AD_INITIATOR,
        MODE,
        &mut RngAdapter(rng),
    )
    .map_err(rejected)?;
    Ok((share(yb), Zeroizing::new(out.isk.as_bytes().to_vec())))
}

/// The injected [`Rng`] as the `rand_core` 0.10 CSPRNG that pakery expects.
/// pakery draws 64 octets per scalar and reduces them modulo the group order.
pub struct RngAdapter<'a>(pub &'a mut dyn Rng);

impl rand_core::TryRng for RngAdapter<'_> {
    type Error = core::convert::Infallible;

    fn try_next_u32(&mut self) -> core::result::Result<u32, Self::Error> {
        let mut b = [0u8; 4];
        self.0.fill(&mut b);
        Ok(u32::from_le_bytes(b))
    }

    fn try_next_u64(&mut self) -> core::result::Result<u64, Self::Error> {
        let mut b = [0u8; 8];
        self.0.fill(&mut b);
        Ok(u64::from_le_bytes(b))
    }

    fn try_fill_bytes(&mut self, out: &mut [u8]) -> core::result::Result<(), Self::Error> {
        self.0.fill(out);
        Ok(())
    }
}

impl rand_core::TryCryptoRng for RngAdapter<'_> {}
