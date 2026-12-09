//! CDA-FP-001 pairing and binding state machine (S03b): both roles, the
//! durable SQLite custody of state and replay facts, and the adversarial
//! cases of CIR-F02B (pairing mutations) against the real implementation.
//!
//! Real devices are `CircleMls` databases. Adversarial counterparts are built
//! from the public formation primitives with their own test keys.

use circle_mls::formation::commitment::{commit, digest, ACCEPTANCE, INTENDED_MANIFEST, INVITATION, TRANSFER};
use circle_mls::formation::envelope::{self, Recipient, Scope};
use circle_mls::formation::jcs::canonical;
use circle_mls::formation::keys::{verify_record, x25519_public, FormationSigner};
use circle_mls::formation::records::{check_record, verify_signed};
use circle_mls::formation::{qr, PROFILE};
use circle_mls::profile::{decode_b64url, encode_b64url};
use circle_mls::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const ORIGIN: &str = "https://provider.example";
const T0: u64 = 1_796_040_000;

fn seed(role: &str, i: usize) -> [u8; 32] {
    Sha256::digest(format!("S03b test seed/{role}/{i}")).into()
}
fn id(role: &str, i: usize) -> String {
    encode_b64url(&seed(role, i)[..16])
}
fn auth(i: usize) -> AuthorizationKey {
    AuthorizationKey { key_id: id("http-key", i), public_key: FormationSigner::from_seed(&seed("http", i)).unwrap().public_key().to_vec() }
}

/// A device: its own database.
struct Device {
    db: CircleMls,
}

impl Device {
    fn new() -> Self {
        Device { db: CircleMls::open_in_memory().unwrap() }
    }
}

struct Pair {
    creator: Device,
    formation_id: String,
    invitees: Vec<(Device, String)>,
}

/// Runs the complete direct pairing of every slot, one person after another.
fn form(labels: &[&str], t: u64) -> Pair {
    let creator = Device::new();
    let others: Vec<String> = labels[1..].iter().map(|s| s.to_string()).collect();
    let st = creator.db.formation_create(ORIGIN.into(), labels[0].into(), others, auth(0), t).unwrap();
    assert_eq!(st.stage, FormationStage::Pairing);
    let formation_id = st.formation_id.clone();
    let mut invitees = vec![];
    let slots: Vec<String> = st.slots.iter().filter(|s| !s.own).map(|s| s.slot_id.clone()).collect();
    for (i, slot) in slots.iter().enumerate() {
        let now = t + 10 * (i as u64 + 1);
        let invitee = Device::new();
        let fid = pair_one(&creator, &formation_id, slot, &invitee, i + 1, now);
        invitees.push((invitee, fid));
    }
    Pair { creator, formation_id, invitees }
}

fn pair_one(creator: &Device, formation_id: &str, slot: &str, invitee: &Device, i: usize, now: u64) -> String {
    let q1 = creator.db.formation_pairing_qr(formation_id.into(), slot.into(), now).unwrap();
    let scan = invitee.db.formation_scan_invitation(q1, auth(i), now).unwrap();
    assert_eq!(scan.status.stage, FormationStage::AwaitingChallenge);
    let fid = scan.status.formation_id.clone();
    let challenge = creator.db.formation_scan_response(formation_id.into(), scan.response_qr, now).unwrap();
    let response = invitee.db.formation_receive(challenge.outbound[0].clone(), now + 1).unwrap();
    assert_eq!(response.status.stage, FormationStage::AwaitingConfirm);
    assert_eq!(response.status.provider_origin.as_deref(), Some(ORIGIN));
    let confirm = creator.db.formation_receive(response.outbound[0].clone(), now + 2).unwrap();
    let after = invitee.db.formation_receive(confirm.outbound[0].clone(), now + 3).unwrap();
    assert_eq!(after.status.stage, FormationStage::AwaitingConsent);
    assert!(after.outbound.is_empty());
    let acceptance = invitee.db.formation_consent(fid.clone(), now + 4).unwrap();
    assert_eq!(acceptance.status.stage, FormationStage::AwaitingAttestation);
    let attestation = creator.db.formation_receive(acceptance.outbound[0].clone(), now + 5).unwrap();
    let bound = invitee.db.formation_receive(attestation.outbound[0].clone(), now + 6).unwrap();
    assert_eq!(bound.status.stage, FormationStage::Bound);
    fid
}

#[test]
fn three_person_pairing_binds_every_slot() {
    let p = form(&["Anna", "Pe\u{301}tra", "P\u{e9}tra"], T0);
    let st = p.creator.db.formation_status(p.formation_id.clone()).unwrap();
    assert_eq!(st.stage, FormationStage::AllBound);
    assert!(st.bound_roster_commitment.is_some());
    assert_eq!(st.slots.len(), 3);
    let mut members: Vec<String> = st.slots.iter().map(|s| s.member_id.clone().unwrap()).collect();
    members.sort();
    members.dedup();
    assert_eq!(members.len(), 3);
    for (device, fid) in &p.invitees {
        let s = device.db.formation_status(fid.clone()).unwrap();
        assert_eq!(s.stage, FormationStage::Bound);
        assert_eq!(s.circle_id, st.circle_id);
        assert!(st.slots.iter().any(|x| x.member_id.as_deref() == Some(s.member_id.as_str())));
        // The verified manifest started this device's Circle membership.
        assert_eq!(device.db.status(&s.circle_id).unwrap().phase, Phase::Forming);
        assert!(s.slots.iter().any(|x| x.own && x.state == SlotState::Bound));
    }
    assert_eq!(p.creator.db.status(&st.circle_id).unwrap().phase, Phase::Forming);
}

#[test]
fn duplicates_return_the_exact_cached_response_and_change_nothing() {
    let creator = Device::new();
    let st = creator.db.formation_create(ORIGIN.into(), "Anna".into(), vec!["Eva".into()], auth(0), T0).unwrap();
    let slot = st.slots.iter().find(|s| !s.own).unwrap().slot_id.clone();
    let fid = st.formation_id;
    let invitee = Device::new();
    let q1 = creator.db.formation_pairing_qr(fid.clone(), slot.clone(), T0).unwrap();
    // A live session shows the identical Q1 again.
    assert_eq!(creator.db.formation_pairing_qr(fid.clone(), slot.clone(), T0).unwrap(), q1);
    let scan = invitee.db.formation_scan_invitation(q1, auth(1), T0).unwrap();
    let challenge = creator.db.formation_scan_response(fid.clone(), scan.response_qr.clone(), T0).unwrap();
    let again = creator.db.formation_scan_response(fid.clone(), scan.response_qr, T0 + 1).unwrap();
    assert_eq!(again.disposition, TransferDisposition::Duplicate);
    assert_eq!(again.outbound, challenge.outbound);

    let response = invitee.db.formation_receive(challenge.outbound[0].clone(), T0 + 1).unwrap();
    let replay = invitee.db.formation_receive(challenge.outbound[0].clone(), T0 + 2).unwrap();
    assert_eq!(replay.disposition, TransferDisposition::Duplicate);
    assert_eq!(replay.outbound, response.outbound, "identical cached bytes, not a new HPKE seal");
    assert_eq!(replay.status.stage, FormationStage::AwaitingConfirm);

    let confirm = creator.db.formation_receive(response.outbound[0].clone(), T0 + 3).unwrap();
    invitee.db.formation_receive(confirm.outbound[0].clone(), T0 + 4).unwrap();
    // Phase advanced: the old challenge is still only a duplicate.
    let late = invitee.db.formation_receive(challenge.outbound[0].clone(), T0 + 5).unwrap();
    assert_eq!(late.disposition, TransferDisposition::Duplicate);
    assert_eq!(late.status.stage, FormationStage::AwaitingConsent);

    let acceptance = invitee.db.formation_consent(scan.status.formation_id.clone(), T0 + 6).unwrap();
    assert_eq!(invitee.db.formation_retransmit(scan.status.formation_id.clone(), T0 + 7).unwrap(), acceptance.outbound);
    let attestation = creator.db.formation_receive(acceptance.outbound[0].clone(), T0 + 8).unwrap();
    let dup = creator.db.formation_receive(acceptance.outbound[0].clone(), T0 + 9).unwrap();
    assert_eq!(dup.disposition, TransferDisposition::Duplicate);
    assert_eq!(dup.outbound, attestation.outbound);
    // After the Q1 cutoff a duplicate gets no retransmission.
    let q1_expires = T0 + 1800;
    let expired = creator.db.formation_receive(acceptance.outbound[0].clone(), q1_expires).unwrap();
    assert_eq!(expired.disposition, TransferDisposition::Duplicate);
    assert!(expired.outbound.is_empty());
    assert!(invitee.db.formation_retransmit(scan.status.formation_id, q1_expires).unwrap().is_empty());
}

#[test]
fn state_survives_reopen_mid_pairing() {
    let dir = std::env::temp_dir().join(format!("circle-pairing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("creator.sqlite");
    let _ = std::fs::remove_file(&path);
    let path = path.to_str().unwrap().to_string();
    let invitee = Device::new();
    let (fid, scan, challenge) = {
        let creator = CircleMls::open(&path).unwrap();
        let st = creator.formation_create(ORIGIN.into(), "Anna".into(), vec!["Mia".into()], auth(0), T0).unwrap();
        let slot = st.slots.iter().find(|s| !s.own).unwrap().slot_id.clone();
        let q1 = creator.formation_pairing_qr(st.formation_id.clone(), slot, T0).unwrap();
        let scan = invitee.db.formation_scan_invitation(q1, auth(1), T0).unwrap();
        let challenge = creator.formation_scan_response(st.formation_id.clone(), scan.response_qr.clone(), T0).unwrap();
        (st.formation_id, scan, challenge)
    };
    let creator = CircleMls::open(&path).unwrap();
    let response = invitee.db.formation_receive(challenge.outbound[0].clone(), T0 + 1).unwrap();
    let confirm = creator.formation_receive(response.outbound[0].clone(), T0 + 2).unwrap();
    invitee.db.formation_receive(confirm.outbound[0].clone(), T0 + 3).unwrap();
    let acceptance = invitee.db.formation_consent(scan.status.formation_id.clone(), T0 + 4).unwrap();
    let attestation = creator.formation_receive(acceptance.outbound[0].clone(), T0 + 5).unwrap();
    invitee.db.formation_receive(attestation.outbound[0].clone(), T0 + 6).unwrap();
    assert_eq!(creator.formation_status(fid).unwrap().stage, FormationStage::AllBound);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clock_regression_stop_and_expiry_fail_closed() {
    let creator = Device::new();
    let st = creator.db.formation_create(ORIGIN.into(), "Anna".into(), vec!["Eva".into()], auth(0), T0).unwrap();
    let fid = st.formation_id.clone();
    let slot = st.slots.iter().find(|s| !s.own).unwrap().slot_id.clone();
    let q1 = creator.db.formation_pairing_qr(fid.clone(), slot.clone(), T0 + 100).unwrap();
    assert!(creator.db.formation_pairing_qr(fid.clone(), slot.clone(), T0 + 99).is_err(), "clock regressed");

    // Expired session: a fresh generation and session, and the old Q2 is refused.
    let invitee = Device::new();
    let scan = invitee.db.formation_scan_invitation(q1.clone(), auth(1), T0 + 100).unwrap();
    let q1b = creator.db.formation_pairing_qr(fid.clone(), slot.clone(), T0 + 100 + 1800).unwrap();
    assert_ne!(q1b, q1);
    let (_, v1) = qr::decode(&q1).unwrap();
    let (_, v2) = qr::decode(&q1b).unwrap();
    assert_ne!(v1["invitationCommitment"], v2["invitationCommitment"]);
    assert_ne!(v1["sessionID"], v2["sessionID"]);
    assert!(creator.db.formation_scan_response(fid.clone(), scan.response_qr, T0 + 1901).is_err());
    // The invitee cannot scan an expired Q1.
    assert!(Device::new().db.formation_scan_invitation(q1, auth(2), T0 + 1900).is_err());

    // A device holding an attempt for this Circle does not start a second one.
    assert!(invitee.db.formation_scan_invitation(q1b.clone(), auth(1), T0 + 1901).is_err());

    // Sticky stop.
    let stopped = creator.db.formation_stop(fid.clone(), "cancelled".into()).unwrap();
    assert!(stopped.stopped.is_some());
    assert!(creator.db.formation_pairing_qr(fid.clone(), slot, T0 + 1902).is_err());
    assert!(creator.db.formation_retransmit(fid, T0 + 1902).unwrap().is_empty());
}

#[test]
fn creator_input_validation() {
    let d = Device::new();
    let ok = |labels: Vec<String>| d.db.formation_create(ORIGIN.into(), "Anna".into(), labels, auth(0), T0);
    assert!(ok(vec![]).is_err(), "at least two members");
    assert!(ok((0..8).map(|i| format!("P{i}")).collect()).is_err(), "at most eight members");
    assert!(ok(vec!["".into()]).is_err());
    assert!(ok(vec!["x".repeat(129)]).is_err());
    assert!(ok(vec!["a\u{7}b".into()]).is_err());
    assert!(ok(vec!["a\u{85}b".into()]).is_err());
    assert!(ok(vec!["Anna".into()]).is_ok(), "duplicate labels are legal");
    assert!(d.db.formation_create("http://provider.example".into(), "Anna".into(), vec!["Eva".into()], auth(0), T0).is_err());
    let mut bad = auth(0);
    bad.public_key = vec![0; 32];
    assert!(d.db.formation_create(ORIGIN.into(), "Anna".into(), vec!["Eva".into()], bad, T0).is_err());
    assert!(d.db.formation_create(ORIGIN.into(), "Anna".into(), vec!["Eva".into()], auth(0), 253_402_300_799).is_err());
}

// MARK: Adversarial counterparts from primitives

/// A protocol peer controlled by the test.
struct Peer {
    member_id: String,
    signer: FormationSigner,
    secret: [u8; 32],
    scope: Scope,
    intended: String,
}

impl Peer {
    fn new(i: usize, scope: Scope, intended: String) -> Self {
        Peer {
            member_id: id("peer-member", i),
            signer: FormationSigner::from_seed(&seed("peer-sign", i)).unwrap(),
            secret: seed("peer-recipient", i),
            scope,
            intended,
        }
    }
    fn formation_key(&self) -> String {
        encode_b64url(&self.signer.public_key())
    }
    fn recipient_key(&self) -> String {
        encode_b64url(&x25519_public(&self.secret))
    }
    fn send(&self, kind: &str, payload: Value, to: &str, to_key: &str, issued: u64, expires: u64) -> (Value, Vec<u8>) {
        let key = decode_b64url(to_key, 32).unwrap();
        let body = json!({"type": "transfer", "formationProfile": PROFILE, "circleID": self.scope.circle_id,
            "formationID": self.scope.formation_id, "signerMemberID": self.member_id, "recipientMemberID": to,
            "recipientKeyDigest": envelope::recipient_key_digest(&key).unwrap(), "envelopeID": envelope::new_envelope_id().unwrap(),
            "intendedManifestCommitment": self.intended, "issuedAt": issued, "expiresAt": expires, "kind": kind, "payload": payload});
        let record = self.signer.sign_record(body).unwrap();
        let env = envelope::seal(&record, &key, &self.scope).unwrap();
        (record, canonical(&env).unwrap())
    }
    fn reseal(&self, record: &Value, to_key: &str) -> Vec<u8> {
        let env = envelope::seal(record, &decode_b64url(to_key, 32).unwrap(), &self.scope).unwrap();
        canonical(&env).unwrap()
    }
    fn open(&self, bytes: &[u8]) -> Value {
        envelope::open(bytes, &self.scope, &Recipient { member_id: &self.member_id, private_key: &self.secret }).unwrap()
    }
    fn sign(&self, body: Value) -> Value {
        self.signer.sign_record(body).unwrap()
    }
}

/// A hand-driven invitee against a real creator, up to the point the test
/// wants to deviate.
struct FakeInvitee {
    creator: Device,
    fid: String,
    q1: Value,
    q2: Value,
    peer: Peer,
    auth: Value,
    mls: String,
}

impl FakeInvitee {
    fn start(mutate_q2: impl Fn(&mut Value, &Value)) -> (Self, Result<FormationOutput>) {
        let creator = Device::new();
        let st = creator.db.formation_create(ORIGIN.into(), "Anna".into(), vec!["Eva".into()], auth(0), T0).unwrap();
        let slot = st.slots.iter().find(|s| !s.own).unwrap().slot_id.clone();
        let (_, q1) = qr::decode(&creator.db.formation_pairing_qr(st.formation_id.clone(), slot, T0).unwrap()).unwrap();
        let scope = Scope { circle_id: st.circle_id.clone(), formation_id: st.formation_id.clone() };
        let peer = Peer::new(1, scope, q1["intendedManifestCommitment"].as_str().unwrap().into());
        let auth_v = json!({"keyID": id("peer-http-key", 1), "algorithm": "ed25519",
            "publicKey": encode_b64url(&FormationSigner::from_seed(&seed("peer-http", 1)).unwrap().public_key())});
        let mls = encode_b64url(&FormationSigner::from_seed(&seed("peer-mls", 1)).unwrap().public_key());
        let credential = qr::credential_commitment(&peer.member_id, &auth_v, &mls, &peer.formation_key(), &peer.recipient_key()).unwrap();
        let mut q2 = json!({"type": "pair-qr-response", "formationProfile": PROFILE, "circleID": q1["circleID"],
            "formationID": q1["formationID"], "sessionID": q1["sessionID"], "slotID": q1["slotID"],
            "q1Commitment": qr::q1_commitment(&q1).unwrap(), "memberID": peer.member_id,
            "formationSigningKey": peer.formation_key(), "recipientKey": peer.recipient_key(), "credentialCommitment": credential});
        mutate_q2(&mut q2, &q1);
        let text = qr::encode(&q2);
        let out = text.and_then(|t| creator.db.formation_scan_response(st.formation_id.clone(), t, T0));
        (FakeInvitee { creator, fid: st.formation_id, q1, q2, peer, auth: auth_v, mls }, out)
    }

    fn creator_key(&self) -> &str {
        self.q1["recipientKey"].as_str().unwrap()
    }
    fn creator_id(&self) -> &str {
        self.q1["creatorMemberID"].as_str().unwrap()
    }
    fn q(&self) -> String {
        qr::pair_commitment(&self.q1, &self.q2).unwrap()
    }
    fn expires(&self) -> u64 {
        self.q1["expiresAt"].as_u64().unwrap()
    }

    /// Steps 1..3 done correctly; returns (step1, step2, step3).
    fn through_confirm(&self, challenge: &[u8]) -> (Value, Value, Value) {
        let step1 = self.peer.open(challenge);
        let p = &step1["body"]["payload"];
        let payload = json!({"qrCommitment": self.q(), "challengeCommitment": commit(TRANSFER, &step1).unwrap(),
            "echo": p["challenge"], "challenge": encode_b64url(&seed("peer-challenge", 0))});
        let (step2, bytes) = self.peer.send("pair-response", payload, self.creator_id(), self.creator_key(), T0 + 1, self.expires());
        let out = self.creator.db.formation_receive(bytes, T0 + 1).unwrap();
        let step3 = self.peer.open(&out.outbound[0]);
        (step1, step2, step3)
    }

    fn acceptance(&self, steps: &(Value, Value, Value), transcript: Option<String>, at: u64) -> Value {
        let inv = &steps.0["body"]["payload"]["invitation"];
        let t = transcript.unwrap_or_else(|| qr::pairing_transcript_digest(&self.q(), &steps.0, &steps.1, &steps.2).unwrap());
        self.peer.sign(json!({"type": "accept", "formationProfile": PROFILE, "circleID": self.q1["circleID"],
            "formationID": self.q1["formationID"], "signerMemberID": self.peer.member_id,
            "intendedManifestCommitment": self.peer.intended, "slotID": self.q1["slotID"],
            "invitationCommitment": commit(INVITATION, inv).unwrap(), "pairingTranscriptDigest": t, "acceptedAt": at,
            "authorizationKey": self.auth, "mlsSignatureKey": self.mls, "formationSigningKey": self.peer.formation_key(),
            "recipientKey": self.peer.recipient_key()}))
    }

    fn send_acceptance(&self, accept: Value, at: u64) -> Result<FormationOutput> {
        let (_, bytes) = self.peer.send("acceptance", accept, self.creator_id(), self.creator_key(), at, self.expires());
        self.creator.db.formation_receive(bytes, at)
    }
}

#[test]
fn hand_driven_invitee_binds_and_attestation_verifies() {
    let (f, out) = FakeInvitee::start(|_, _| {});
    let steps = f.through_confirm(&out.unwrap().outbound[0]);
    // The creator's manifest and invitation are exact F02A shapes.
    let m = &steps.0["body"]["payload"]["manifest"];
    assert_eq!(commit(INTENDED_MANIFEST, m).unwrap(), f.peer.intended);
    check_record(&steps.0["body"]["payload"]["invitation"], "invite").unwrap();
    let creator_key = decode_b64url(f.q1["formationSigningKey"].as_str().unwrap(), 32).unwrap();
    verify_record(&steps.2, &creator_key).unwrap();
    let accept = f.acceptance(&steps, None, T0 + 2);
    let out = f.send_acceptance(accept.clone(), T0 + 3).unwrap();
    assert_eq!(out.status.stage, FormationStage::AllBound);
    let att = f.peer.open(&out.outbound[0])["body"]["payload"].clone();
    verify_signed(&att, "attest", &f.peer.scope.circle_id, &f.peer.scope.formation_id, f.creator_id(), &creator_key).unwrap();
    assert_eq!(att["body"]["acceptanceCommitment"], commit(ACCEPTANCE, &accept).unwrap());
    assert_eq!(att["body"]["boundAt"], T0 + 3);
}

// The seven CIR-F02B pairing-graph mutations, applied to the real creator
// (and, for the confirmation echo, the real invitee).

#[test]
fn f02b_mutation_wrong_qr_link() {
    let (_, out) = FakeInvitee::start(|q2, _| q2["q1Commitment"] = json!(digest(b"bad")));
    assert!(out.is_err());
}

#[test]
fn f02b_mutation_qr_key_substitution() {
    let (_, out) = FakeInvitee::start(|q2, q1| q2["formationSigningKey"] = q1["formationSigningKey"].clone());
    assert!(out.is_err());
}

#[test]
fn f02b_mutation_wrong_challenge_echo() {
    let (f, out) = FakeInvitee::start(|_, _| {});
    let step1 = f.peer.open(&out.unwrap().outbound[0]);
    let payload = json!({"qrCommitment": f.q(), "challengeCommitment": commit(TRANSFER, &step1).unwrap(),
        "echo": digest(b"bad"), "challenge": encode_b64url(&seed("peer-challenge", 0))});
    let (_, bytes) = f.peer.send("pair-response", payload, f.creator_id(), f.creator_key(), T0 + 1, f.expires());
    assert!(f.creator.db.formation_receive(bytes, T0 + 1).is_err());
    // Rejected input allocated nothing: the correct response is still admitted.
    let steps = f.through_confirm(&f.peer.reseal(&step1, &f.peer.recipient_key()));
    assert_eq!(steps.2["body"]["kind"], "pair-confirm");
}

#[test]
fn f02b_mutation_wrong_credential_bundle() {
    let (f, out) = FakeInvitee::start(|q2, _| q2["credentialCommitment"] = json!(digest(b"bad")));
    let steps = f.through_confirm(&out.unwrap().outbound[0]);
    let accept = f.acceptance(&steps, None, T0 + 2);
    assert!(f.send_acceptance(accept, T0 + 3).is_err());
}

#[test]
fn f02b_mutation_wrong_transcript_in_acceptance() {
    let (f, out) = FakeInvitee::start(|_, _| {});
    let steps = f.through_confirm(&out.unwrap().outbound[0]);
    let accept = f.acceptance(&steps, Some(digest(b"bad")), T0 + 2);
    assert!(f.send_acceptance(accept, T0 + 3).is_err());
    // The genuine acceptance still binds.
    let good = f.acceptance(&steps, None, T0 + 2);
    assert_eq!(f.send_acceptance(good, T0 + 4).unwrap().status.stage, FormationStage::AllBound);
}

#[test]
fn f02b_mutation_late_binding() {
    let (f, out) = FakeInvitee::start(|_, _| {});
    let steps = f.through_confirm(&out.unwrap().outbound[0]);
    let accept = f.acceptance(&steps, None, T0 + 2);
    let (_, bytes) = f.peer.send("acceptance", accept, f.creator_id(), f.creator_key(), T0 + 2, f.expires());
    // Arrives at the Q1 cutoff: no binding (expiry equality is expired).
    assert!(f.creator.db.formation_receive(bytes.clone(), f.expires()).is_err());
    assert_eq!(f.creator.db.formation_status(f.fid.clone()).unwrap().stage, FormationStage::Pairing);
    // Acceptance dated after its transfer, or before H, is refused as well.
    let (g, out) = FakeInvitee::start(|_, _| {});
    let steps = g.through_confirm(&out.unwrap().outbound[0]);
    assert!(g.send_acceptance(g.acceptance(&steps, None, T0 + 9), T0 + 5).is_err());
}

#[test]
fn authenticated_envelope_id_reuse_halts_the_attempt() {
    let (f, out) = FakeInvitee::start(|_, _| {});
    let step1 = f.peer.open(&out.unwrap().outbound[0]);
    let payload = json!({"qrCommitment": f.q(), "challengeCommitment": commit(TRANSFER, &step1).unwrap(),
        "echo": step1["body"]["payload"]["challenge"], "challenge": encode_b64url(&seed("peer-challenge", 0))});
    let (record, bytes) = f.peer.send("pair-response", payload, f.creator_id(), f.creator_key(), T0 + 1, f.expires());
    f.creator.db.formation_receive(bytes, T0 + 1).unwrap();
    // Same signed record and envelope ID, new HPKE randomness: different bytes.
    let resealed = f.peer.reseal(&record, f.creator_key());
    let out = f.creator.db.formation_receive(resealed, T0 + 2).unwrap();
    assert_eq!(out.disposition, TransferDisposition::Conflict);
    assert!(out.status.stopped.is_some());
    assert!(f.creator.db.formation_pairing_qr(f.fid.clone(), f.q1["slotID"].as_str().unwrap().into(), T0 + 3).is_err());
}

#[test]
fn outsider_and_wrong_kind_are_rejected_without_effect() {
    let (f, out) = FakeInvitee::start(|_, _| {});
    let step1 = f.peer.open(&out.unwrap().outbound[0]);
    // An outsider who learned Q2's recipient key cannot speak for the pinned member.
    let outsider = Peer::new(9, f.peer.scope.clone(), f.peer.intended.clone());
    let mut payload = json!({"qrCommitment": f.q(), "challengeCommitment": commit(TRANSFER, &step1).unwrap(),
        "echo": step1["body"]["payload"]["challenge"], "challenge": encode_b64url(&seed("peer-challenge", 0))});
    let (_, bytes) = outsider.send("pair-response", payload.clone(), f.creator_id(), f.creator_key(), T0 + 1, f.expires());
    assert!(f.creator.db.formation_receive(bytes, T0 + 1).is_err());
    // A correctly signed record of the wrong phase.
    let (_, bytes) = f.peer.send("pair-confirm", json!({"qrCommitment": f.q(), "responseCommitment": digest(b"x"), "echo": digest(b"y")}),
        f.creator_id(), f.creator_key(), T0 + 1, f.expires());
    assert!(f.creator.db.formation_receive(bytes, T0 + 1).is_err());
    // A transfer whose expiresAt is not exactly Q1.expiresAt.
    let (_, bytes) = f.peer.send("pair-response", payload.clone(), f.creator_id(), f.creator_key(), T0 + 1, f.expires() - 1);
    assert!(f.creator.db.formation_receive(bytes, T0 + 1).is_err());
    // Issued in the receiver's future.
    let (_, bytes) = f.peer.send("pair-response", payload.clone(), f.creator_id(), f.creator_key(), T0 + 50, f.expires());
    assert!(f.creator.db.formation_receive(bytes, T0 + 1).is_err());
    // Nothing was admitted: the genuine response still works.
    payload["challenge"] = json!(encode_b64url(&seed("peer-challenge", 1)));
    let (_, bytes) = f.peer.send("pair-response", payload, f.creator_id(), f.creator_key(), T0 + 2, f.expires());
    assert_eq!(f.creator.db.formation_receive(bytes, T0 + 2).unwrap().disposition, TransferDisposition::Accepted);
}

/// A hand-driven creator against a real invitee.
struct FakeCreator {
    peer: Peer,
    manifest: Value,
    invitation: Value,
    q1: Value,
}

impl FakeCreator {
    fn new() -> Self {
        let scope = Scope { circle_id: id("circle", 0), formation_id: id("attempt", 0) };
        let mut peer = Peer::new(0, scope.clone(), String::new());
        let slots = {
            let mut s = vec![json!({"slotID": id("slot", 0), "displayLabel": "Anna"}), json!({"slotID": id("slot", 1), "displayLabel": "Eva"})];
            s.sort_by(|a, b| a["slotID"].as_str().cmp(&b["slotID"].as_str()));
            s
        };
        let manifest = json!({"formationProfile": PROFILE, "circleID": scope.circle_id, "formationID": scope.formation_id,
            "providerOrigin": ORIGIN, "membershipPolicy": "fixed", "creatorMemberID": peer.member_id, "initiatorSlotID": id("slot", 0),
            "initiatorFormationSigningKey": peer.formation_key(), "initiatorRecipientKey": peer.recipient_key(),
            "humanIssuedAt": T0, "humanExpiresAt": T0 + 604_800, "mlsVersion": 1, "cipherSuite": 1, "slots": slots});
        peer.intended = commit(INTENDED_MANIFEST, &manifest).unwrap();
        let invitation = peer.sign(json!({"type": "invite", "formationProfile": PROFILE, "circleID": scope.circle_id,
            "formationID": scope.formation_id, "signerMemberID": peer.member_id, "intendedManifestCommitment": peer.intended,
            "slotID": id("slot", 1), "invitationID": id("invite", 1), "generation": 1, "issuedAt": T0, "expiresAt": T0 + 604_800}));
        let q1 = json!({"type": "pair-qr-init", "formationProfile": PROFILE, "circleID": scope.circle_id, "formationID": scope.formation_id,
            "sessionID": id("session", 0), "slotID": id("slot", 1), "intendedManifestCommitment": peer.intended,
            "invitationCommitment": commit(INVITATION, &invitation).unwrap(), "creatorMemberID": peer.member_id,
            "formationSigningKey": peer.formation_key(), "recipientKey": peer.recipient_key(), "expiresAt": T0 + 1800});
        FakeCreator { peer, manifest, invitation, q1 }
    }

    /// The invitee scans Q1; returns (device, formation id, Q2).
    fn invitee(&self) -> (Device, String, Value) {
        let d = Device::new();
        let scan = d.db.formation_scan_invitation(qr::encode(&self.q1).unwrap(), auth(1), T0).unwrap();
        let (_, q2) = qr::decode(&scan.response_qr).unwrap();
        (d, scan.status.formation_id, q2)
    }

    fn challenge(&self, q2: &Value, manifest: &Value, invitation: &Value) -> Vec<u8> {
        let q = qr::pair_commitment(&self.q1, q2).unwrap();
        let payload = json!({"qrCommitment": q, "challenge": encode_b64url(&seed("creator-challenge", 0)), "manifest": manifest, "invitation": invitation});
        self.peer.send("pair-challenge", payload, q2["memberID"].as_str().unwrap(), q2["recipientKey"].as_str().unwrap(), T0, T0 + 1800).1
    }
}

#[test]
fn f02b_mutation_wrong_confirm_echo_at_the_real_invitee() {
    let c = FakeCreator::new();
    let (d, fid, q2) = c.invitee();
    let out = d.db.formation_receive(c.challenge(&q2, &c.manifest, &c.invitation), T0 + 1).unwrap();
    let step2 = c.peer.open(&out.outbound[0]);
    let q = qr::pair_commitment(&c.q1, &q2).unwrap();
    let to = q2["memberID"].as_str().unwrap();
    let key = q2["recipientKey"].as_str().unwrap();
    let bad = json!({"qrCommitment": q, "responseCommitment": commit(TRANSFER, &step2).unwrap(), "echo": digest(b"bad")});
    assert!(d.db.formation_receive(c.peer.send("pair-confirm", bad, to, key, T0 + 2, T0 + 1800).1, T0 + 2).is_err());
    assert!(d.db.formation_consent(fid.clone(), T0 + 3).is_err(), "no consent before a verified confirmation");
    let good = json!({"qrCommitment": q, "responseCommitment": commit(TRANSFER, &step2).unwrap(), "echo": step2["body"]["payload"]["challenge"]});
    d.db.formation_receive(c.peer.send("pair-confirm", good, to, key, T0 + 3, T0 + 1800).1, T0 + 3).unwrap();
    let acceptance = d.db.formation_consent(fid, T0 + 4).unwrap();
    let accept = c.peer.open(&acceptance.outbound[0])["body"]["payload"].clone();
    check_record(&accept, "accept").unwrap();
    assert_eq!(accept["body"]["invitationCommitment"], commit(INVITATION, &c.invitation).unwrap());
}

#[test]
fn invitee_rejects_manifest_or_invitation_not_pinned_by_q1() {
    let c = FakeCreator::new();
    // Manifest whose commitment is not the one in Q1.
    let mut m = c.manifest.clone();
    m["slots"][0]["displayLabel"] = json!("Mallory");
    let (d, _, q2) = c.invitee();
    assert!(d.db.formation_receive(c.challenge(&q2, &m, &c.invitation), T0 + 1).is_err());
    // Invitation for another slot (re-signed by the genuine creator key).
    let mut body = c.invitation["body"].clone();
    body["slotID"] = json!(id("slot", 0));
    let other = c.peer.sign(body);
    assert!(d.db.formation_receive(c.challenge(&q2, &c.manifest, &other), T0 + 1).is_err());
    // A challenge signed by someone else.
    let outsider = Peer::new(7, c.peer.scope.clone(), c.peer.intended.clone());
    let q = qr::pair_commitment(&c.q1, &q2).unwrap();
    let payload = json!({"qrCommitment": q, "challenge": digest(b"c"), "manifest": c.manifest, "invitation": c.invitation});
    let (_, bytes) = outsider.send("pair-challenge", payload, q2["memberID"].as_str().unwrap(), q2["recipientKey"].as_str().unwrap(), T0, T0 + 1800);
    assert!(d.db.formation_receive(bytes, T0 + 1).is_err());
    // Nothing was admitted: the genuine challenge still works.
    let out = d.db.formation_receive(c.challenge(&q2, &c.manifest, &c.invitation), T0 + 2).unwrap();
    assert_eq!(out.status.stage, FormationStage::AwaitingConfirm);
}

#[test]
fn eight_person_pairing_reaches_all_bound() {
    let labels = ["Anna", "Pe\u{301}tra", "P\u{e9}tra", "\u{10000}", "Claudia", "Mia", "Eva", "Anna"];
    let p = form(&labels, T0);
    let st = p.creator.db.formation_status(p.formation_id).unwrap();
    assert_eq!(st.stage, FormationStage::AllBound);
    assert_eq!(st.slots.len(), 8);
    assert_eq!(p.invitees.len(), 7);
}

#[test]
fn concurrent_sessions_cannot_share_member_or_keys() {
    let creator = Device::new();
    let st = creator.db.formation_create(ORIGIN.into(), "Anna".into(), vec!["Eva".into(), "Mia".into()], auth(0), T0).unwrap();
    let fid = st.formation_id.clone();
    let slots: Vec<String> = st.slots.iter().filter(|s| !s.own).map(|s| s.slot_id.clone()).collect();
    let q1a = creator.db.formation_pairing_qr(fid.clone(), slots[0].clone(), T0).unwrap();
    let q1b = creator.db.formation_pairing_qr(fid.clone(), slots[1].clone(), T0).unwrap();
    let scan = Device::new().db.formation_scan_invitation(q1a, auth(1), T0).unwrap();
    creator.db.formation_scan_response(fid.clone(), scan.response_qr.clone(), T0).unwrap();
    // The same person's Q2 replayed into the other slot's session.
    let (_, q2) = qr::decode(&scan.response_qr).unwrap();
    let (_, b) = qr::decode(&q1b).unwrap();
    let mut forged = q2.clone();
    for f in ["sessionID", "slotID"] {
        forged[f] = b[f].clone();
    }
    forged["q1Commitment"] = json!(qr::q1_commitment(&b).unwrap());
    assert!(creator.db.formation_scan_response(fid, qr::encode(&forged).unwrap(), T0 + 1).is_err());
}
