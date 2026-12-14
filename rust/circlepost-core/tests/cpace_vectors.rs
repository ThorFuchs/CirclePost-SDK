//! Admission of `pakery-cpace` 0.6.2 for CP-PC-001 PC-6 (SDK-D19): the
//! CPace-Ristretto255-SHA512 test vectors of draft-irtf-cfrg-cpace-21,
//! Appendix B.3, and the CirclePost role mapping of CP-E04 (invitee = CPace
//! party A, initiator-responder transcript).

use circlepost_core::formation::code::{AD_INITIATOR, AD_INVITEE};
use circlepost_core::formation::cpace::{self, Inputs, PartyA, RngAdapter};
use circlepost_core::rng::Rng;
use pakery_core::crypto::{CpaceGroup, Hash};
use pakery_cpace::generator::{calculate_generator, generator_string};
use pakery_cpace::transcript::derive_isk;
use pakery_cpace::{CpaceCiphersuite, CpaceInitiator, CpaceMode, CpaceResponder};
use pakery_crypto::CpaceRistretto255 as S;

type G = <S as CpaceCiphersuite>::Group;
type H = <S as CpaceCiphersuite>::Hash;

fn h(s: &str) -> Vec<u8> {
    let s: String = s.split_whitespace().collect();
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

/// Feeds a little-endian scalar as the 64 wide octets pakery reduces.
struct Scripted(Vec<u8>);
impl Rng for Scripted {
    fn fill(&mut self, out: &mut [u8]) {
        let rest = self.0.split_off(out.len());
        out.copy_from_slice(&self.0);
        self.0 = rest;
    }
}
fn scalar(s: &[u8]) -> Scripted {
    let mut v = s.to_vec();
    v.resize(64, 0);
    Scripted(v)
}

// B.3 inputs and outputs.
const PRS: &[u8] = b"Password";
const CI: &str = "0b415f696e69746961746f720b425f726573706f6e646572";
const SID: &str = "7e4b4791d6a8ef019b936c79fb7f2c57";
const GEN_STRING: &str = "11435061636552697374726574746f3235350850617373776f726464
    00000000000000000000000000000000000000000000000000000000
    00000000000000000000000000000000000000000000000000000000
    00000000000000000000000000000000000000000000000000000000
    00000000000000000000000000000000180b415f696e69746961746f
    720b425f726573706f6e646572107e4b4791d6a8ef019b936c79fb7f
    2c57";
const GEN_HASH: &str = "da6d3ddc8802fca9058755ffd3ebde08a9c2c74945901a258482a288b6663af06bf645c93cd1c51512307199c80e84908916d983b34af77205f90851a657ee27";
const GEN: &str = "222b6b195fe84b1652badb6f6a3ae3d24341e7306967f0b8115b40d5698c7e56";
const YA_SCALAR: &str = "da3d23700a9e5699258aef94dc060dfda5ebb61f02a5ea77fad53f4ff0976d08";
const YA: &str = "d6bac480f2c386c394efc7c47adb9925dcd2630b64f240c50f8d0eec482b9157";
const YB_SCALAR: &str = "d2316b454718c35362d83d69df6320f38578ed5984651435e2949762d900b80d";
const YB: &str = "3ea7e0b19560d7c0b0f5734f63b955286dfa8232b5ebe63324e2d9e7433f7258";
const K: &str = "80b69a8a76457ab6a4d7f887a4bf6b55a2f80ac19c333f917a05fc9887c8b40f";
const ISK_IR: &str = "b69effbf61b51d56401c0f65601abe428de8206feaaf0e32198896dcae7b35cd2b38950a39dfd5d4a79164614c2984f7daa460b588c1e80c3fa2068af7900447";
const ISK_OC: &str = "544199d71f62f8d9a1fee55727e24fe4a45844593c2b6013c4fa3969d0e5debb2244675c0b43397cbb68d342b01fc0f98fc961469a25134de9f0f813c1a57476";
const SID_OUT_IR: &str = "bb1c449b35f0ea79a65c209f329a693d475e0ce2387bed9fe4b78f60b2a27c219813fb2cfe175ef40d2222d9261e66da7d78f7c55a303b1b8611dcdfab880c47";
const SID_OUT_OC: &str = "10d5941d4933497fe31b9188d690b84465e2a2d158332a7267284a071a8d0876fc5c8c329dc735d59a9f8ef6623ee23924704a2f929dd631ca981227ee82fff2";

#[test]
fn b31_generator() {
    let gs = generator_string::<S>(PRS, &h(CI), &h(SID));
    assert_eq!(gs, h(GEN_STRING));
    assert_eq!(H::digest(&gs), h(GEN_HASH));
    assert_eq!(calculate_generator::<S>(PRS, &h(CI), &h(SID)).unwrap().to_bytes(), h(GEN));
}

fn run(mode: CpaceMode, isk: &str, sid_out: &str) {
    let (ya, a) = CpaceInitiator::<S>::start(PRS, &h(CI), &h(SID), b"ADa", &mut RngAdapter(&mut scalar(&h(YA_SCALAR)))).unwrap();
    assert_eq!(ya, h(YA), "B.3.2");
    let (yb, out_b) =
        CpaceResponder::<S>::respond(&ya, PRS, &h(CI), &h(SID), b"ADa", b"ADb", mode, &mut RngAdapter(&mut scalar(&h(YB_SCALAR))))
            .unwrap();
    assert_eq!(yb, h(YB), "B.3.3");
    let out_a = a.finish(&yb, b"ADb", mode).unwrap();
    assert_eq!(out_a.isk.as_bytes(), h(isk).as_slice());
    assert_eq!(out_b.isk.as_bytes(), h(isk).as_slice());
    assert_eq!(out_a.session_id, h(sid_out));
    assert_eq!(out_b.session_id, h(sid_out));
}

#[test]
fn b35_isk_initiator_responder() {
    run(CpaceMode::InitiatorResponder, ISK_IR, SID_OUT_IR);
}

#[test]
fn b36_isk_parallel() {
    run(CpaceMode::Symmetric, ISK_OC, SID_OUT_OC);
}

fn wide_scalar(s: &str) -> <G as CpaceGroup>::Scalar {
    let mut v = h(s);
    v.resize(64, 0);
    G::scalar_from_wide_bytes(&v).unwrap()
}

#[test]
fn b34_k_and_b310_scalar_mult() {
    let k = G::from_bytes(&h(YB)).unwrap().scalar_mul(&wide_scalar(YA_SCALAR));
    assert_eq!(k.to_bytes(), h(K));
    assert_eq!(G::from_bytes(&h(YA)).unwrap().scalar_mul(&wide_scalar(YB_SCALAR)).to_bytes(), h(K));
    let x = G::from_bytes(&h("2c3c6b8c4f3800e7aef6864025b4ed79bd599117e427c41bd47d93d654b4a51c")).unwrap();
    let s = wide_scalar("7cd0e075fa7955ba52c02759a6c90dbbfc10e6d40aea8d283e407d88cf538a05");
    assert_eq!(x.scalar_mul(&s).to_bytes(), h("7c13645fe790a468f62c39beb7388e541d8405d1ade69d1778c5fe3e7f6b600e"));
}

#[test]
fn b311_invalid_shares_abort() {
    let ci = h(CI);
    let sid: [u8; 16] = h(SID).try_into().unwrap();
    let inputs = Inputs { prs: PRS, ci: &ci, sid: &sid };
    for bad in ["2b3c6b8c4f3800e7aef6864025b4ed79bd599117e427c41bd47d93d654b4a51c", "00".repeat(32).as_str()] {
        let bad: [u8; 32] = h(bad).try_into().unwrap();
        assert!(cpace::respond(&inputs, &bad, &mut scalar(&h(YB_SCALAR))).is_err());
        let (a, _) = PartyA::start(&inputs, &mut scalar(&h(YA_SCALAR))).unwrap();
        assert!(a.finish(&bad).is_err());
    }
}

/// CP-E04: the invitee is CPace party A with ADa = ".../invitee"; the
/// initiator is party B with ADb = ".../initiator"; transcript_ir.
#[test]
fn circlepost_role_mapping_is_initiator_responder_with_the_invitee_first() {
    let ci = h(CI);
    let sid: [u8; 16] = h(SID).try_into().unwrap();
    let inputs = Inputs { prs: PRS, ci: &ci, sid: &sid };
    let (invitee, yb) = PartyA::start(&inputs, &mut scalar(&h(YA_SCALAR))).unwrap();
    assert_eq!(yb.to_vec(), h(YA), "party A's share is the B.3 Ya");
    let (ya, isk_initiator) = cpace::respond(&inputs, &yb, &mut scalar(&h(YB_SCALAR))).unwrap();
    assert_eq!(ya.to_vec(), h(YB), "party B's share is the B.3 Yb");
    let isk_invitee = invitee.finish(&ya).unwrap();
    assert_eq!(*isk_invitee, *isk_initiator);
    let expected = derive_isk::<S>(&sid, &h(K), &yb, AD_INVITEE, &ya, AD_INITIATOR, CpaceMode::InitiatorResponder);
    assert_eq!(isk_invitee.as_slice(), expected.as_bytes());
    // The same shares with the B.3 ADs give the B.3 ISK: only the ADs differ.
    let b3 = derive_isk::<S>(&sid, &h(K), &yb, b"ADa", &ya, b"ADb", CpaceMode::InitiatorResponder);
    assert_eq!(b3.as_bytes(), h(ISK_IR).as_slice());

    // A different password gives a different ISK.
    let (invitee, yb) = PartyA::start(&Inputs { prs: b"Passwore", ci: &ci, sid: &sid }, &mut scalar(&h(YA_SCALAR))).unwrap();
    let (ya, isk_initiator) = cpace::respond(&inputs, &yb, &mut scalar(&h(YB_SCALAR))).unwrap();
    assert_ne!(*invitee.finish(&ya).unwrap(), *isk_initiator);
}
