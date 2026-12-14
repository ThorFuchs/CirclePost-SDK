//! CP-PC-001 direct code pairing (`circlepost-pair-code-v1`): the code, the
//! CPace inputs, the derivations from the CPace ISK, the carrier messages and
//! the code-mode qrCommitment (SDK-D18 §3, CirclePost erratum CP-E03).
//!
//! The PAKE itself (CPace-Ristretto255-SHA512, PC-6) sits behind [`Pake`].
//! No implementation is admitted yet: the library has to pass the draft's
//! ristretto255 test vectors first. Everything defined by CirclePost starts at
//! the ISK and is checked here byte-exact against `CP-PC-001-vectors.json`.

use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use serde_json::{json, Map, Value};
use sha2::Sha256;
use zeroize::{Zeroize, Zeroizing};

use super::commitment::{commit, preimage};
use super::qr::{self, QrKind};
use super::util::{decode_b64url, encode_b64url};
use crate::engine::{EngineError, Result};
use crate::rng::Rng;

/// Client capability and message profile.
pub const PROFILE: &str = "circlepost-pair-code-v1";
/// Crockford base32 (PC-2).
pub const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// ADa / ADb (PC-7).
pub const AD_INITIATOR: &[u8] = b"CirclePost/code/1/initiator";
pub const AD_INVITEE: &[u8] = b"CirclePost/code/1/invitee";
/// Failed runs per slot before the initiator stops offering codes (PC-5).
pub const MAX_FAILED_RUNS: u32 = 3;
/// A CPace share: 32 octets (PC-6, CP-E03).
pub const SHARE_BYTES: usize = 32;

const CHANNEL: &[u8] = b"CirclePost/code/1/channel";
const CONFIRM_INITIATOR: &str = "CirclePost/code/1/confirm-initiator";
const CONFIRM_INVITEE: &str = "CirclePost/code/1/confirm-invitee";
const SAS: &str = "CirclePost/code/1/sas";
const TRANSCRIPT: &str = "CirclePost/code/1/transcript";
const TAG_INITIATOR: &str = "CirclePost/code/1/tag-initiator";
const TAG_INVITEE: &str = "CirclePost/code/1/tag-invitee";
const PAIR_CODE: &str = "CirclePost/code/1/pair-code";

fn invalid(reason: impl Into<String>) -> EngineError {
    EngineError::InvalidInput(reason.into())
}

/// One pairing code `NNN-PPPP-PPPP` (PC-2). The password is erased on drop.
pub struct Code {
    /// 15-bit public nameplate.
    pub nameplate: u16,
    /// 40-bit secret password, as the 5 octets that are the CPace PRS.
    password: Zeroizing<[u8; 5]>,
}

impl Code {
    /// A fresh code from the CSPRNG (PC-1, PC-2).
    pub fn generate(rng: &mut dyn Rng) -> Self {
        let mut n = [0u8; 2];
        rng.fill(&mut n);
        let mut password = Zeroizing::new([0u8; 5]);
        rng.fill(&mut *password);
        Self { nameplate: u16::from_be_bytes(n) & 0x7fff, password }
    }

    /// Parses user input: case-insensitive, `O`→`0`, `I`/`L`→`1`, hyphens and
    /// spaces ignored; exactly 11 symbols.
    pub fn parse(input: &str) -> Result<Self> {
        let mut symbols = Zeroizing::new(Vec::with_capacity(11));
        for c in input.chars() {
            let c = match c.to_ascii_uppercase() {
                '-' | ' ' => continue,
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            };
            let v = ALPHABET.iter().position(|a| char::from(*a) == c).ok_or_else(|| invalid("code syntax"))?;
            symbols.push(v as u64);
        }
        if symbols.len() != 11 {
            return Err(invalid("code syntax"));
        }
        let nameplate = symbols[..3].iter().fold(0u64, |n, v| n * 32 + v) as u16;
        let mut value = Zeroizing::new(symbols[3..].iter().fold(0u64, |n, v| n * 32 + v));
        let mut password = Zeroizing::new([0u8; 5]);
        password.copy_from_slice(&value.to_be_bytes()[3..]);
        value.zeroize();
        Ok(Self { nameplate, password })
    }

    /// The nameplate text `NNN` used in messages.
    pub fn nameplate_text(&self) -> String {
        base32(u64::from(self.nameplate), 3)
    }

    /// The canonical display form `NNN-PPPP-PPPP`.
    pub fn display(&self) -> Zeroizing<String> {
        let mut v = [0u8; 8];
        v[3..].copy_from_slice(&*self.password);
        let password = Zeroizing::new(base32(u64::from_be_bytes(v), 8));
        v.zeroize();
        Zeroizing::new(format!("{}-{}-{}", self.nameplate_text(), &password[..4], &password[4..]))
    }

    /// PRS: the 5 password octets (PC-7).
    pub fn password(&self) -> &[u8; 5] {
        &self.password
    }

    /// CI: `CirclePost/code/1/channel` ‖ nameplate (2 octets, big-endian).
    pub fn channel_identifier(&self) -> Vec<u8> {
        let mut ci = CHANNEL.to_vec();
        ci.extend_from_slice(&self.nameplate.to_be_bytes());
        ci
    }
}

fn base32(mut value: u64, symbols: usize) -> String {
    let mut out = vec![b'0'; symbols];
    for slot in out.iter_mut().rev() {
        *slot = ALPHABET[(value % 32) as usize];
        value /= 32;
    }
    String::from_utf8(out).expect("ASCII")
}

/// The secrets derived from the CPace ISK (PC-8). Erased on drop (PC-9).
pub struct CodeKeys {
    k_i: Zeroizing<[u8; 32]>,
    k_v: Zeroizing<[u8; 32]>,
    /// The 4-digit short authentication string (PC-15).
    pub sas: String,
}

impl CodeKeys {
    pub fn derive(isk: &[u8], code_session_id: &[u8; 16]) -> Self {
        let hk = Hkdf::<Sha256>::new(Some(code_session_id), isk);
        let mut k_i = Zeroizing::new([0u8; 32]);
        let mut k_v = Zeroizing::new([0u8; 32]);
        let mut sas = [0u8; 4];
        hk.expand(CONFIRM_INITIATOR.as_bytes(), &mut *k_i).expect("32 octets");
        hk.expand(CONFIRM_INVITEE.as_bytes(), &mut *k_v).expect("32 octets");
        hk.expand(SAS.as_bytes(), &mut sas).expect("4 octets");
        let sas_text = format!("{:04}", u32::from_be_bytes(sas) % 10_000);
        sas.zeroize();
        Self { k_i, k_v, sas: sas_text }
    }

    /// The raw kI and kV, for vector tests only.
    pub fn confirmation_keys(&self) -> (&[u8; 32], &[u8; 32]) {
        (&self.k_i, &self.k_v)
    }

    /// tagI over {t, q1} (§4).
    pub fn tag_initiator(&self, t: &str, q1: &Value) -> Result<String> {
        mac(&self.k_i, TAG_INITIATOR, &json!({"t": t, "q1": q1}))
    }

    /// tagV over {t, q1, q2} (§4).
    pub fn tag_invitee(&self, t: &str, q1: &Value, q2: &Value) -> Result<String> {
        mac(&self.k_v, TAG_INVITEE, &json!({"t": t, "q1": q1, "q2": q2}))
    }

    /// Constant-time check of tagI (PC-11).
    pub fn verify_initiator(&self, t: &str, q1: &Value, tag: &str) -> Result<bool> {
        verify(&self.k_i, TAG_INITIATOR, &json!({"t": t, "q1": q1}), tag)
    }

    /// Constant-time check of tagV (PC-12).
    pub fn verify_invitee(&self, t: &str, q1: &Value, q2: &Value, tag: &str) -> Result<bool> {
        verify(&self.k_v, TAG_INVITEE, &json!({"t": t, "q1": q1, "q2": q2}), tag)
    }
}

fn mac(key: &[u8; 32], label: &str, value: &Value) -> Result<String> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("any key length");
    m.update(&preimage(label, value)?);
    Ok(encode_b64url(&m.finalize().into_bytes()))
}

fn verify(key: &[u8; 32], label: &str, value: &Value, tag: &str) -> Result<bool> {
    let Ok(tag) = decode_b64url(tag, 32) else { return Ok(false) };
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("any key length");
    m.update(&preimage(label, value)?);
    Ok(m.verify_slice(&tag).is_ok())
}

/// T = H("CirclePost/code/1/transcript", {nameplate, codeSessionID, ya, yb}),
/// all four as they appear in the messages.
pub fn transcript(nameplate: &str, code_session_id: &str, ya: &str, yb: &str) -> Result<String> {
    commit(TRANSCRIPT, &json!({"nameplate": nameplate, "codeSessionID": code_session_id, "ya": ya, "yb": yb}))
}

/// The code-mode qrCommitment Q (PC-14).
pub fn pair_code_commitment(q1: &Value, q2: &Value, t: &str) -> Result<String> {
    commit(PAIR_CODE, &json!({"q1": q1, "q2": q2, "codeTranscript": t}))
}

/// The balanced PAKE of PC-6, one side of one run. An implementation wraps
/// an admitted CPace-Ristretto255-SHA512 library.
pub trait Pake {
    /// Initiator: our share `ya` (sent in C2).
    fn initiator_start(&mut self, password: &[u8], ci: &[u8], sid: &[u8; 16], rng: &mut dyn Rng) -> Result<[u8; SHARE_BYTES]>;
    /// Initiator: the ISK from the invitee's share `yb`. Fails for a share
    /// that is not canonical or is the identity (CP-E03).
    fn initiator_finish(&mut self, yb: &[u8; SHARE_BYTES]) -> Result<Zeroizing<Vec<u8>>>;
    /// Invitee: our share `yb` (sent in C1).
    fn invitee_start(&mut self, password: &[u8], ci: &[u8], sid: &[u8; 16], rng: &mut dyn Rng) -> Result<[u8; SHARE_BYTES]>;
    /// Invitee: the ISK from the initiator's share `ya`.
    fn invitee_finish(&mut self, ya: &[u8; SHARE_BYTES]) -> Result<Zeroizing<Vec<u8>>>;
}

/// The four carrier messages (§4). Unknown or missing fields are rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A: initiator → broadcast.
    Announce { nameplate: String, code_session_id: String },
    /// C1: invitee → initiator.
    One { nameplate: String, code_session_id: String, yb: String },
    /// C2: initiator → invitee.
    Two { code_session_id: String, ya: String, q1: String, tag_i: String },
    /// C3: invitee → initiator.
    Three { code_session_id: String, q2: String, tag_v: String },
}

const MAX_MESSAGE_BYTES: usize = 4096;

impl Message {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let (ty, fields): (&str, Vec<(&str, &str)>) = match self {
            Message::Announce { nameplate, code_session_id } => {
                ("pair-code-announce", vec![("nameplate", nameplate), ("codeSessionID", code_session_id)])
            }
            Message::One { nameplate, code_session_id, yb } => {
                ("pair-code-1", vec![("nameplate", nameplate), ("codeSessionID", code_session_id), ("yb", yb)])
            }
            Message::Two { code_session_id, ya, q1, tag_i } => {
                ("pair-code-2", vec![("codeSessionID", code_session_id), ("ya", ya), ("q1", q1), ("tagI", tag_i)])
            }
            Message::Three { code_session_id, q2, tag_v } => {
                ("pair-code-3", vec![("codeSessionID", code_session_id), ("q2", q2), ("tagV", tag_v)])
            }
        };
        let mut map = Map::new();
        map.insert("type".into(), ty.into());
        map.insert("profile".into(), PROFILE.into());
        for (k, v) in fields {
            map.insert(k.into(), v.into());
        }
        let bytes = super::jcs::canonical(&Value::Object(map))?;
        Self::decode(&bytes)?;
        Ok(bytes)
    }

    /// Parses and checks one message: exact JCS, closed field set, canonical
    /// nameplate text, 16-octet codeSessionID, 32-octet shares and tags,
    /// Q1/Q2 texts of the right kind.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let value = super::jcs::parse_exact(bytes, MAX_MESSAGE_BYTES)?;
        let map = value.as_object().ok_or_else(|| invalid("expected object"))?;
        let ty = map.get("type").and_then(Value::as_str).ok_or_else(|| invalid("type"))?;
        let fields: &[&str] = match ty {
            "pair-code-announce" => &["nameplate", "codeSessionID"],
            "pair-code-1" => &["nameplate", "codeSessionID", "yb"],
            "pair-code-2" => &["codeSessionID", "ya", "q1", "tagI"],
            "pair-code-3" => &["codeSessionID", "q2", "tagV"],
            _ => return Err(invalid("unknown message type")),
        };
        if map.len() != fields.len() + 2 || map.get("profile").and_then(Value::as_str) != Some(PROFILE) {
            return Err(invalid("message fields are not the closed set"));
        }
        let s = |k: &str| -> Result<String> {
            map.get(k).and_then(Value::as_str).map(str::to_string).ok_or_else(|| invalid(format!("{k} missing")))
        };
        let nameplate = |k: &str| -> Result<String> {
            let n = s(k)?;
            if n.len() != 3 || !n.bytes().all(|b| ALPHABET.contains(&b)) {
                return Err(invalid("nameplate"));
            }
            Ok(n)
        };
        let id = |k: &str| -> Result<String> {
            let v = s(k)?;
            decode_b64url(&v, 16)?;
            Ok(v)
        };
        let b32 = |k: &str| -> Result<String> {
            let v = s(k)?;
            decode_b64url(&v, 32)?;
            Ok(v)
        };
        let qr_text = |k: &str, kind: QrKind| -> Result<String> {
            let v = s(k)?;
            if qr::decode(&v)?.0 != kind {
                return Err(invalid(format!("{k} is not the expected QR kind")));
            }
            Ok(v)
        };
        Ok(match ty {
            "pair-code-announce" => Message::Announce { nameplate: nameplate("nameplate")?, code_session_id: id("codeSessionID")? },
            "pair-code-1" => Message::One { nameplate: nameplate("nameplate")?, code_session_id: id("codeSessionID")?, yb: b32("yb")? },
            "pair-code-2" => Message::Two {
                code_session_id: id("codeSessionID")?,
                ya: b32("ya")?,
                q1: qr_text("q1", QrKind::Init)?,
                tag_i: b32("tagI")?,
            },
            _ => Message::Three { code_session_id: id("codeSessionID")?, q2: qr_text("q2", QrKind::Response)?, tag_v: b32("tagV")? },
        })
    }
}
