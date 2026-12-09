//! Closed-shape and field checks of the F02A objects (CDA-FP-001 §2, §3.1):
//! manifest, authorization key and the six signed record bodies. These are
//! shape and encoding checks plus key admission; cross-field, scope, time and
//! phase rules belong to the state machine.

use serde_json::Value;

use super::keys::{admit_ed25519_public, admit_x25519_public, verify_record};
use super::{invalid, Closed, MAX_TIME, PROFILE};
use crate::error::Result;
use crate::profile::{check_origin, decode_b64url};

/// H..HEnd: the client-only human formation window.
pub const HUMAN_WINDOW: u64 = 604_800;
/// F..E: the finalization window.
pub const FINALIZATION_WINDOW: u64 = 86_400;
/// Direct pairing session bound.
pub const PAIR_WINDOW: u64 = 1_800;
/// E+601 must stay representable (§3.2.1).
pub const TERMINAL_HORIZON: u64 = 601;
/// Maximum invitation generation per slot.
pub const MAX_GENERATION: u64 = 32;

#[derive(Clone, Copy)]
enum Field {
    Id,
    Digest,
    NullableDigest,
    Time,
    Revision,
    Ed25519,
    X25519,
    AuthorizationKey,
}

const COMMON: [&str; 5] = ["type", "formationProfile", "circleID", "formationID", "signerMemberID"];

fn schema(kind: &str) -> Option<&'static [(&'static str, Field)]> {
    use Field::*;
    Some(match kind {
        "invite" => &[
            ("intendedManifestCommitment", Digest),
            ("slotID", Id),
            ("invitationID", Id),
            ("generation", Revision),
            ("issuedAt", Time),
            ("expiresAt", Time),
        ],
        "accept" => &[
            ("intendedManifestCommitment", Digest),
            ("slotID", Id),
            ("invitationCommitment", NullableDigest),
            ("pairingTranscriptDigest", NullableDigest),
            ("acceptedAt", Time),
            ("authorizationKey", AuthorizationKey),
            ("mlsSignatureKey", Ed25519),
            ("formationSigningKey", Ed25519),
            ("recipientKey", X25519),
        ],
        "attest" => &[
            ("intendedManifestCommitment", Digest),
            ("slotID", Id),
            ("memberID", Id),
            ("acceptanceCommitment", Digest),
            ("boundAt", Time),
        ],
        "start" => &[
            ("intendedManifestCommitment", Digest),
            ("boundRosterCommitment", Digest),
            ("issuedAt", Time),
            ("expiresAt", Time),
        ],
        "offer" => &[
            ("finalizationCommitment", Digest),
            ("slotID", Id),
            ("revision", Revision),
            ("offeredAt", Time),
            ("keyPackageDigest", Digest),
        ],
        "ready" => &[
            ("intendedManifestCommitment", Digest),
            ("rosterCommitment", Digest),
            ("slotID", Id),
            ("groupContextDigest", Digest),
            ("formationSigningKey", Ed25519),
            ("issuedAt", Time),
            ("exporterWitness", Digest),
        ],
        _ => return None,
    })
}

fn check_field(o: &Closed, name: &str, field: Field) -> Result<()> {
    match field {
        Field::Id => o.bytes(name, 16).map(|_| ()),
        Field::Digest => o.bytes(name, 32).map(|_| ()),
        Field::NullableDigest if o.get(name).is_null() => Ok(()),
        Field::NullableDigest => o.bytes(name, 32).map(|_| ()),
        Field::Time => o.time(name).map(|_| ()),
        Field::Revision => match o.get(name).as_u64() {
            Some(1..=MAX_GENERATION) => Ok(()),
            _ => Err(invalid(format!("{name} outside 1..32"))),
        },
        Field::Ed25519 => admit_ed25519_public(&o.bytes(name, 32)?).map(|_| ()),
        Field::X25519 => admit_x25519_public(&o.bytes(name, 32)?).map(|_| ()),
        Field::AuthorizationKey => check_authorization_key(o.get(name)).map(|_| ()),
    }
}

/// `{keyID, algorithm: "ed25519", publicKey}` with an admitted key.
pub fn check_authorization_key(value: &Value) -> Result<[u8; 32]> {
    let o = Closed::new(value, &["keyID", "algorithm", "publicKey"])?;
    o.bytes("keyID", 16)?;
    o.constant("algorithm", "ed25519")?;
    let key = o.bytes("publicKey", 32)?;
    admit_ed25519_public(&key)?;
    Ok(key.try_into().expect("32"))
}

/// Checks a signed F02A record `{body, signature}` of the given type: closed
/// body, exact encodings and admitted keys. The signature is not verified.
pub fn check_record(record: &Value, kind: &str) -> Result<()> {
    let fields = schema(kind).ok_or_else(|| invalid("unknown record type"))?;
    let wrapper = Closed::new(record, &["body", "signature"])?;
    wrapper.bytes("signature", 64)?;
    let names: Vec<&str> = COMMON.iter().copied().chain(fields.iter().map(|(n, _)| *n)).collect();
    let body = Closed::new(wrapper.get("body"), &names)?;
    body.constant("type", kind)?;
    body.constant("formationProfile", PROFILE)?;
    for id in ["circleID", "formationID", "signerMemberID"] {
        body.bytes(id, 16)?;
    }
    fields.iter().try_for_each(|(name, field)| check_field(&body, name, *field))
}

/// [`check_record`] plus the record's own scope and signer, and the strict
/// signature under the pinned key of that signer.
pub fn verify_signed(record: &Value, kind: &str, circle_id: &str, formation_id: &str, signer_member_id: &str, signer_key: &[u8]) -> Result<()> {
    check_record(record, kind)?;
    let body = &record["body"];
    if body["circleID"] != circle_id || body["formationID"] != formation_id || body["signerMemberID"] != signer_member_id {
        return Err(invalid(format!("{kind} record scope or signer")));
    }
    verify_record(record, signer_key)
}

/// Display label: 1..128 UTF-8 bytes, no C0 or C1 control characters. Not
/// normalized.
pub fn check_label(label: &str) -> Result<()> {
    let controls = label.chars().any(|c| (c as u32) < 0x20 || (0x7f..=0x9f).contains(&(c as u32)));
    if label.is_empty() || label.len() > 128 || controls {
        return Err(invalid("display label must be 1..128 UTF-8 bytes without control characters"));
    }
    Ok(())
}

const MANIFEST_FIELDS: [&str; 14] = [
    "formationProfile",
    "circleID",
    "formationID",
    "providerOrigin",
    "membershipPolicy",
    "creatorMemberID",
    "initiatorSlotID",
    "initiatorFormationSigningKey",
    "initiatorRecipientKey",
    "humanIssuedAt",
    "humanExpiresAt",
    "mlsVersion",
    "cipherSuite",
    "slots",
];

/// The immutable manifest M (§3.1): closed fields, fixed tokens, admitted
/// creator keys, H window, 2..8 strictly ASCII-sorted slots with valid labels
/// and the initiator slot exactly once.
pub fn check_manifest(m: &Value) -> Result<()> {
    let o = Closed::new(m, &MANIFEST_FIELDS)?;
    o.constant("formationProfile", PROFILE)?;
    for id in ["circleID", "formationID", "creatorMemberID", "initiatorSlotID"] {
        o.bytes(id, 16)?;
    }
    let origin = o.str("providerOrigin")?;
    if origin.len() > 512 {
        return Err(invalid("providerOrigin exceeds 512 bytes"));
    }
    check_origin(origin)?;
    o.constant("membershipPolicy", "fixed")?;
    admit_ed25519_public(&o.bytes("initiatorFormationSigningKey", 32)?)?;
    admit_x25519_public(&o.bytes("initiatorRecipientKey", 32)?)?;
    let h = o.time("humanIssuedAt")?;
    let h_end = o.time("humanExpiresAt")?;
    check_human_window(h)?;
    if h_end != h + HUMAN_WINDOW {
        return Err(invalid("humanExpiresAt must be humanIssuedAt + 604800"));
    }
    if o.get("mlsVersion").as_u64() != Some(1) || o.get("cipherSuite").as_u64() != Some(1) {
        return Err(invalid("mlsVersion and cipherSuite must be 1"));
    }
    let slots = o.get("slots").as_array().ok_or_else(|| invalid("slots"))?;
    if !(2..=8).contains(&slots.len()) {
        return Err(invalid("2..8 slots"));
    }
    let mut previous: Option<&str> = None;
    for slot in slots {
        let s = Closed::new(slot, &["slotID", "displayLabel"])?;
        s.bytes("slotID", 16)?;
        check_label(s.str("displayLabel")?)?;
        let id = s.str("slotID")?;
        if previous.is_some_and(|p| p >= id) {
            return Err(invalid("slots not strictly sorted by SlotID"));
        }
        previous = Some(id);
    }
    let initiator = o.str("initiatorSlotID")?;
    if !slots.iter().any(|s| s["slotID"] == initiator) {
        return Err(invalid("initiator slot missing"));
    }
    Ok(())
}

/// H must leave HEnd, the latest E and its terminal horizon representable.
pub fn check_human_window(h: u64) -> Result<()> {
    let latest = h.checked_add(HUMAN_WINDOW + FINALIZATION_WINDOW + TERMINAL_HORIZON);
    if latest.is_none_or(|t| t > MAX_TIME) {
        return Err(invalid("formation deadlines not representable"));
    }
    Ok(())
}

/// Raw bytes of a canonical 32-octet base64url field of `value`.
pub fn key_bytes(value: &Value, field: &str) -> Result<[u8; 32]> {
    let text = value[field].as_str().ok_or_else(|| invalid(format!("{field} missing")))?;
    Ok(decode_b64url(text, 32)?.try_into().expect("32"))
}
