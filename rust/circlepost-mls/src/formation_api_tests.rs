//! Adversarial finalization cases (S03c) against real devices. Inside the
//! crate a test can sign with a real device's own formation key, so every
//! forged transfer below is authentic and only its content deviates: the
//! receiver must reject it without allocation or halt on a contradiction.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::*;
use crate::formation::commitment::digest;
use crate::formation::keys::{x25519_public, FormationSigner};
use crate::formation::PROFILE;
use circlepost_core::rng::OsRng;

const ORIGIN: &str = "https://delivery.example";

fn auth(i: u8) -> AuthorizationPublicKey {
    AuthorizationPublicKey { key_id: encode_b64url(&[i; 16]), public_key: FormationSigner::from_seed(&[i + 100; 32]).unwrap().public_key().to_vec() }
}

type Devices = Vec<(CircleMls, String)>;

/// Every slot bound from H = `h`; index 0 is the creator.
fn bound(n: usize, h: u64) -> Devices {
    let creator = CircleMls::open_in_memory().unwrap();
    let labels: Vec<String> = (1..n).map(|i| format!("P{i}")).collect();
    let st = creator.formation_create(ORIGIN.into(), "C".into(), labels, auth(0), h).unwrap();
    let fid = st.formation_id.clone();
    let mut devices = vec![(creator, fid.clone())];
    for (i, slot) in st.slots.iter().filter(|s| !s.own).enumerate() {
        let now = h + 10 * (i as u64 + 1);
        let d = CircleMls::open_in_memory().unwrap();
        let c = &devices[0].0;
        let q1 = c.formation_pairing_qr(fid.clone(), slot.slot_id.clone(), now).unwrap();
        let scan = d.formation_scan_invitation(q1, auth(i as u8 + 1), now).unwrap();
        let ch = c.formation_scan_response(fid.clone(), scan.response_qr, now).unwrap();
        let r = d.formation_receive(ch.outbound[0].clone(), now + 1).unwrap();
        let cf = c.formation_receive(r.outbound[0].clone(), now + 2).unwrap();
        d.formation_receive(cf.outbound[0].clone(), now + 3).unwrap();
        let a = d.formation_consent(scan.status.formation_id.clone(), now + 4).unwrap();
        let at = c.formation_receive(a.outbound[0].clone(), now + 5).unwrap();
        d.formation_receive(at.outbound[0].clone(), now + 6).unwrap();
        devices.push((d, scan.status.formation_id));
    }
    devices
}

fn h() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() - 7200
}

fn state(d: &(CircleMls, String)) -> FormationState {
    d.0.with_tx(|tx| Ok(load(tx, &d.1)?.0)).unwrap()
}

fn inputs(d: &(CircleMls, String)) -> u64 {
    d.0.with_tx(|tx| store::formation_input_count(tx, &d.1)).unwrap()
}

/// An authentic transfer from `from` to `to` with any payload.
fn forge(from: &FormationState, kind: &str, payload: Value, to: &FormationState, expires: u64, now: u64) -> Vec<u8> {
    let key = encode_b64url(&x25519_public(&to.recipient_secret().unwrap()));
    from.emit(kind, payload, &to.member_id, &key, expires, now, &mut OsRng).unwrap().1
}

/// The device among `devices` that admits `envelope`.
fn route(devices: &Devices, envelope: &[u8], now: u64) -> (usize, Result<FormationOutput>) {
    for (i, (db, _)) in devices.iter().enumerate() {
        match db.formation_receive(envelope.to_vec(), now) {
            Err(CircleMlsError::InvalidInput(m)) if m.contains("no local formation key") => continue,
            other => return (i, other),
        }
    }
    panic!("envelope for no device")
}

/// FStart sent; returns its envelopes (one per noncreator, device order
/// unknown) and F.
fn started(devices: &Devices, h: u64) -> (Vec<Vec<u8>>, u64) {
    let f = h + 600;
    (devices[0].0.formation_finalize(devices[0].1.clone(), f).unwrap().outbound, f)
}

fn signed_offer(inv: &FormationState, f0: &str, key_package: &[u8], revision: u64, at: u64) -> Value {
    let slot = inv.invitee.as_ref().unwrap().q1["slotID"].clone();
    inv.signer()
        .unwrap()
        .sign_record(json!({"type": "offer", "formationProfile": PROFILE, "formationID": inv.formation_id,
            "signerMemberID": inv.member_id, "finalizationCommitment": f0, "slotID": slot, "revision": revision,
            "offeredAt": at, "keyPackageDigest": digest(key_package)}))
        .unwrap()
}

#[test]
fn creator_rejects_offers_that_do_not_answer_this_fstart() {
    let h = h();
    let devices = bound(2, h);
    let (start, f) = started(&devices, h);
    let e = f + 86_400;
    let (i, offer) = route(&devices, &start[0], f + 10);
    offer.unwrap();
    let inv = state(&devices[i]);
    let creator = state(&devices[0]);
    let (genuine, kp) = inv.fin().unwrap().own_offer.clone().unwrap();
    let kp_raw = crate::formation::decode_b64url_range(&kp, 1, 8192).unwrap();
    let f0 = inv.fin().unwrap().f0.clone();
    let before = inputs(&devices[0]);
    let bad: Vec<(&str, Value, u64)> = vec![
        ("wrong F0", json!({"offer": signed_offer(&inv, &digest(b"other"), &kp_raw, 1, f + 10), "keyPackage": kp}), e),
        ("wrong digest", json!({"offer": signed_offer(&inv, &f0, b"other", 1, f + 10), "keyPackage": kp}), e),
        ("revision 2", json!({"offer": signed_offer(&inv, &f0, &kp_raw, 2, f + 10), "keyPackage": kp}), e),
        ("offered before F", json!({"offer": signed_offer(&inv, &f0, &kp_raw, 1, f - 1), "keyPackage": kp}), e),
        ("transfer expiresAt is not E", json!({"offer": genuine, "keyPackage": kp}), e - 1),
        ("package not the offered one", json!({"offer": genuine, "keyPackage": encode_b64url(b"not a key package")}), e),
    ];
    for (case, payload, expires) in bad {
        let env = forge(&inv, "keypackage-offer", payload, &creator, expires, f + 20);
        assert!(devices[0].0.formation_receive(env, f + 20).is_err(), "{case}");
    }
    let st = devices[0].0.formation_status(devices[0].1.clone()).unwrap();
    assert_eq!(st.stage, FormationStage::Finalizing);
    assert_eq!(st.stopped, None);
    assert_eq!(inputs(&devices[0]), before, "rejected input allocates nothing");
    // The genuine offer still completes the selection.
    let env = forge(&inv, "keypackage-offer", json!({"offer": genuine, "keyPackage": kp}), &creator, e, f + 30);
    assert_eq!(devices[0].0.formation_receive(env, f + 30).unwrap().status.stage, FormationStage::GroupEstablished);
}

#[test]
fn a_second_different_offer_halts_the_creator() {
    let h = h();
    let devices = bound(3, h);
    let (start, f) = started(&devices, h);
    let (i, offer) = route(&devices, &start[0], f + 10);
    let offer = offer.unwrap().outbound[0].clone();
    assert_eq!(devices[0].0.formation_receive(offer, f + 11).unwrap().disposition, TransferDisposition::Accepted);
    let inv = state(&devices[i]);
    let (genuine, kp) = inv.fin().unwrap().own_offer.clone().unwrap();
    let creator = state(&devices[0]);
    let e = f + 86_400;
    // The identical offer in a new envelope changes nothing.
    let same = forge(&inv, "keypackage-offer", json!({"offer": genuine, "keyPackage": kp}), &creator, e, f + 12);
    assert_eq!(devices[0].0.formation_receive(same, f + 12).unwrap().disposition, TransferDisposition::Duplicate);
    let kp_raw = crate::formation::decode_b64url_range(&kp, 1, 8192).unwrap();
    let other = signed_offer(&inv, &inv.fin().unwrap().f0, &kp_raw, 1, f + 13);
    let env = forge(&inv, "keypackage-offer", json!({"offer": other, "keyPackage": kp}), &creator, e, f + 13);
    let out = devices[0].0.formation_receive(env, f + 13).unwrap();
    assert_eq!(out.disposition, TransferDisposition::Conflict);
    assert!(out.status.stopped.unwrap().contains("conflict"));
    // Sticky: the other member's genuine offer is no longer admitted.
    let (j, rest) = route(&devices, &start[1], f + 14);
    assert_ne!(i, j);
    assert!(devices[0].0.formation_receive(rest.unwrap().outbound[0].clone(), f + 15).is_err());
}

#[test]
fn key_packages_are_checked_when_offered_not_only_at_group_creation() {
    let h = h();
    let devices = bound(3, h);
    let (start, f) = started(&devices, h);
    let e = f + 86_400;
    let creator = state(&devices[0]);
    let f0 = creator.fin().unwrap().f0.clone();
    // One invitee answers FStart normally (its offer is not delivered).
    let (i, _) = route(&devices, &start[0], f + 10);
    let a = state(&devices[i]);
    let (_, a_kp) = a.fin().unwrap().own_offer.clone().unwrap();
    let a_kp = crate::formation::decode_b64url_range(&a_kp, 1, 8192).unwrap();
    // The other never saw FStart. It first offers A's package as its own,
    let j = 3 - i;
    let b = state(&devices[j]);
    let stolen = json!({"offer": signed_offer(&b, &f0, &a_kp, 1, f + 20), "keyPackage": encode_b64url(&a_kp)});
    let err = devices[0].0.formation_receive(forge(&b, "keypackage-offer", stolen, &creator, e, f + 20), f + 20).unwrap_err();
    assert!(format!("{err:?}").contains("bound identity"), "{err:?}");
    // then its own package that ends after E: both rejected at admission.
    let long = devices[j].0.create_key_package(&b.formation_id, f + 100, e + 50).unwrap();
    let late = json!({"offer": signed_offer(&b, &f0, &long, 1, f + 100), "keyPackage": encode_b64url(&long)});
    let err = devices[0].0.formation_receive(forge(&b, "keypackage-offer", late, &creator, e, f + 100), f + 100).unwrap_err();
    assert!(format!("{err:?}").contains("deadline"), "{err:?}");
    let st = devices[0].0.formation_status(devices[0].1.clone()).unwrap();
    assert_eq!(st.stage, FormationStage::Finalizing);
    assert_eq!(st.stopped, None);
    assert!(state(&devices[0]).fin().unwrap().offers.is_empty(), "nothing stored that could block the group");
    let row = devices[0].0.with_tx(|tx| crate::store::load(tx, &st.formation_id)).unwrap();
    assert_eq!(row.phase, crate::types::Phase::Forming, "no group was created");
}

#[test]
fn invitee_rejects_a_forged_fstart() {
    let h = h();
    let devices = bound(2, h);
    let (start, f) = started(&devices, h);
    let creator = state(&devices[0]);
    let inv = state(&devices[1]);
    let fin = creator.fin().unwrap();
    let e = f + 86_400;
    let sign = |mut body: Value, edit: &dyn Fn(&mut Value)| {
        edit(&mut body);
        creator.signer().unwrap().sign_record(body).unwrap()
    };
    let base = fin.start["body"].clone();
    let mut short_b = fin.bound_roster.clone();
    short_b["bindings"].as_array_mut().unwrap().pop();
    let cases: Vec<(&str, Value)> = vec![
        ("E is not F + 86400", json!({"boundRoster": fin.bound_roster, "start": sign(base.clone(), &|b| b["expiresAt"] = json!(e - 1))})),
        ("B commitment differs", json!({"boundRoster": short_b, "start": fin.start})),
        ("F before H", json!({"boundRoster": fin.bound_roster, "start": sign(base.clone(), &|b| { b["issuedAt"] = json!(h - 1); b["expiresAt"] = json!(h - 1 + 86_400); })})),
    ];
    for (case, payload) in cases {
        let env = forge(&creator, "finalization-start", payload, &inv, e, f + 5);
        assert!(devices[1].0.formation_receive(env, f + 5).is_err(), "{case}");
        assert_eq!(devices[1].0.formation_status(devices[1].1.clone()).unwrap().stage, FormationStage::Bound, "{case}");
    }
    // The genuine FStart is still admitted.
    let out = devices[1].0.formation_receive(start[0].clone(), f + 6).unwrap();
    assert_eq!(out.status.stage, FormationStage::OfferSent);
}

/// Every offer delivered: returns (devices, F, the creator's initial-group
/// and readiness envelopes).
fn grouped(n: usize) -> (Devices, u64, Vec<Vec<u8>>) {
    let h = h();
    let devices = bound(n, h);
    let (start, f) = started(&devices, h);
    let mut group = vec![];
    for env in &start {
        let offer = route(&devices, env, f + 10).1.unwrap().outbound[0].clone();
        group = devices[0].0.formation_receive(offer, f + 20).unwrap().outbound;
    }
    (devices, f, group)
}

#[test]
fn invitee_halts_on_initial_group_claims_that_differ_from_its_own_state() {
    let (devices, f, group) = grouped(2);
    let creator = state(&devices[0]);
    let inv = state(&devices[1]);
    let genuine = &creator.fin().unwrap();
    let e = f + 86_400;
    // Recover the genuine payload by opening the creator's envelope as the invitee.
    let record = crate::formation::envelope::open(
        &group[0],
        &crate::formation::envelope::Scope { formation_id: inv.formation_id.clone() },
        &crate::formation::envelope::Recipient { member_id: &inv.member_id, private_key: &inv.recipient_secret().unwrap() },
    )
    .unwrap();
    let payload = record["body"]["payload"].clone();
    assert_eq!(payload["rosterCommitment"], json!(genuine.r));

    // A damaged Welcome: rejected, no allocation, the genuine one still works.
    let mut welcome = crate::formation::decode_b64url_range(payload["welcome"].as_str().unwrap(), 1, 65_536).unwrap();
    let last = welcome.len() - 1;
    welcome[last] ^= 1;
    let mut broken = payload.clone();
    broken["welcome"] = json!(encode_b64url(&welcome));
    let env = forge(&creator, "initial-group", broken, &inv, e, f + 30);
    assert!(devices[1].0.formation_receive(env, f + 30).is_err());
    assert_eq!(devices[1].0.formation_status(devices[1].1.clone()).unwrap().stage, FormationStage::OfferSent);

    // A wrong R claim next to a correct Welcome: authenticated contradiction.
    let mut lying = payload.clone();
    lying["rosterCommitment"] = json!(digest(b"another roster"));
    let env = forge(&creator, "initial-group", lying, &inv, e, f + 31);
    let out = devices[1].0.formation_receive(env, f + 31).unwrap();
    assert_eq!(out.disposition, TransferDisposition::Conflict);
    assert!(out.status.stopped.is_some());
    assert!(devices[1].0.formation_receive(group[0].clone(), f + 32).is_err(), "halt is sticky");
}

#[test]
fn invitee_rejects_a_selection_without_its_own_exact_offer() {
    let (devices, f, group) = grouped(2);
    let creator = state(&devices[0]);
    let inv = state(&devices[1]);
    let e = f + 86_400;
    let record = crate::formation::envelope::open(
        &group[0],
        &crate::formation::envelope::Scope { formation_id: inv.formation_id.clone() },
        &crate::formation::envelope::Recipient { member_id: &inv.member_id, private_key: &inv.recipient_secret().unwrap() },
    )
    .unwrap();
    let mut payload = record["body"]["payload"].clone();
    payload["selectedPackages"] = json!([]);
    let env = forge(&creator, "initial-group", payload, &inv, e, f + 30);
    assert!(devices[1].0.formation_receive(env, f + 30).is_err());
    let out = devices[1].0.formation_receive(group[0].clone(), f + 31).unwrap();
    assert_eq!(out.status.stage, FormationStage::GroupEstablished);
}

#[test]
fn a_wrong_exporter_witness_halts_and_a_relayed_ready_counts() {
    let (devices, f, group) = grouped(3);
    let e = f + 86_400;
    // Every invitee integrates the group (its readiness output is not
    // delivered: the creator learns readiness only below).
    for env in &group {
        let _ = route(&devices, env, f + 30);
    }
    let creator = state(&devices[0]);
    let (a, b) = (state(&devices[1]), state(&devices[2]));
    let a_ready = a.fin().unwrap().readiness[&a.member_id].clone();
    // B relays A's original ready to the creator: authentic, counted.
    let relay = forge(&b, "readiness", a_ready.clone(), &creator, e, f + 40);
    let out = devices[0].0.formation_receive(relay, f + 40).unwrap();
    assert_eq!(out.disposition, TransferDisposition::Accepted);
    assert_eq!(out.status.readiness_count, 2);
    // The same statement again (direct from A) is a duplicate.
    let direct = forge(&a, "readiness", a_ready.clone(), &creator, e, f + 41);
    assert_eq!(devices[0].0.formation_receive(direct, f + 41).unwrap().disposition, TransferDisposition::Duplicate);
    // B's ready with a wrong exporter witness: contradiction, halt.
    let b_ready = b.fin().unwrap().readiness[&b.member_id].clone();
    let mut body = b_ready["body"].clone();
    body["exporterWitness"] = json!(digest(b"not the exporter"));
    let wrong = b.signer().unwrap().sign_record(body).unwrap();
    let env = forge(&b, "readiness", wrong, &creator, e, f + 42);
    let out = devices[0].0.formation_receive(env, f + 42).unwrap();
    assert_eq!(out.disposition, TransferDisposition::Conflict);
    assert_ne!(out.status.stage, FormationStage::ReadinessComplete);
}

#[test]
fn readiness_from_a_member_for_another_slot_is_rejected() {
    let (devices, f, group) = grouped(3);
    let e = f + 86_400;
    for env in &group {
        let _ = route(&devices, env, f + 30);
    }
    let creator = state(&devices[0]);
    let (a, b) = (state(&devices[1]), state(&devices[2]));
    let mut body = a.fin().unwrap().readiness[&a.member_id]["body"].clone();
    body["slotID"] = b.invitee.as_ref().unwrap().q1["slotID"].clone();
    let forged = a.signer().unwrap().sign_record(body).unwrap();
    let env = forge(&a, "readiness", forged, &creator, e, f + 40);
    assert!(devices[0].0.formation_receive(env, f + 40).is_err());
    assert_eq!(devices[0].0.formation_status(devices[0].1.clone()).unwrap().stopped, None);
}
