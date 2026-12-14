//! CP-PC-001 direct code pairing through the UniFFI facade (SDK-D20, S16a):
//! the creator offers a code, the invitee types it, the four carrier
//! messages run over an in-memory carrier, both sides show the same sas, and
//! the code-bound slot finalizes like a QR-bound one.

mod common;

use circlepost_mls::*;
use common::*;

/// One complete code run for `slot`. Returns the invitee device and its
/// FormationID.
fn pair_by_code(creator: &CircleMls, fid: &str, slot: &str, invitee: usize, now: u64) -> (CircleMls, String) {
    let offer = creator.formation_offer_code(fid.into(), slot.into(), now).unwrap();
    let code = offer.code().unwrap();
    let announce = offer.announce().unwrap();

    // The carrier routes by the message facts, not by parsing JSON.
    let info = code_message_info(announce.clone()).unwrap();
    assert_eq!(info.kind, CodeMessageKind::Announce);
    assert_eq!(info.nameplate.as_deref(), Some(code_nameplate(code.to_lowercase()).unwrap().as_str()));

    let device = CircleMls::open_in_memory().unwrap();
    let entry = FormationCodeEntry::new(code.clone(), announce).unwrap();
    let c1 = entry.c1().unwrap();
    assert_eq!(code_message_info(c1.clone()).unwrap().kind, CodeMessageKind::One);
    let c2 = offer.on_c1(c1, now + 1).unwrap().expect("first C1 gets C2");
    let CodeJoin::Joined { c3, sas: invitee_sas, status } = device.formation_code_join(entry, c2, auth(invitee), now + 2).unwrap() else {
        panic!("right code must verify")
    };
    assert_eq!(status.stage, FormationStage::AwaitingChallenge);
    let CodeCheck::Verified { sas } = creator.formation_code_check(offer.clone(), c3, now + 3).unwrap() else {
        panic!("tagV must verify")
    };
    assert_eq!(sas, invitee_sas);

    // Same sas on both screens: the creator confirms, then the CP-FP-001
    // exchange runs as after a scanned Q2.
    let challenge = creator.formation_confirm_code(offer, now + 4).unwrap();
    let own = status.formation_id;
    let response = device.formation_receive(challenge.outbound[0].clone(), now + 5).unwrap();
    let confirm = creator.formation_receive(response.outbound[0].clone(), now + 6).unwrap();
    device.formation_receive(confirm.outbound[0].clone(), now + 7).unwrap();
    let acceptance = device.formation_consent(own.clone(), now + 8).unwrap();
    let attestation = creator.formation_receive(acceptance.outbound[0].clone(), now + 9).unwrap();
    assert_eq!(device.formation_receive(attestation.outbound[0].clone(), now + 10).unwrap().status.stage, FormationStage::Bound);
    (device, own)
}

#[test]
fn a_code_bound_formation_reaches_the_complete_readiness_set() {
    let h = real_now() - 7200;
    let creator = CircleMls::open_in_memory().unwrap();
    let st = creator.formation_create(ORIGIN.into(), "Creator".into(), vec!["Petra".into(), "Paul".into()], auth(0), h).unwrap();
    let fid = st.formation_id.clone();
    let slots: Vec<String> = st.slots.iter().filter(|s| !s.own).map(|s| s.slot_id.clone()).collect();

    // One person by code, one by QR: both modes in one formation.
    let (by_code, by_code_id) = pair_by_code(&creator, &fid, &slots[0], 1, h + 10);
    let q1 = creator.formation_pairing_qr(fid.clone(), slots[1].clone(), h + 30).unwrap();
    let by_qr = CircleMls::open_in_memory().unwrap();
    let scan = by_qr.formation_scan_invitation(q1, auth(2), h + 30).unwrap();
    let challenge = creator.formation_scan_response(fid.clone(), scan.response_qr, h + 30).unwrap();
    let response = by_qr.formation_receive(challenge.outbound[0].clone(), h + 31).unwrap();
    let confirm = creator.formation_receive(response.outbound[0].clone(), h + 32).unwrap();
    by_qr.formation_receive(confirm.outbound[0].clone(), h + 33).unwrap();
    let acceptance = by_qr.formation_consent(scan.status.formation_id.clone(), h + 34).unwrap();
    let attestation = creator.formation_receive(acceptance.outbound[0].clone(), h + 35).unwrap();
    by_qr.formation_receive(attestation.outbound[0].clone(), h + 36).unwrap();
    assert_eq!(creator.formation_status(fid.clone()).unwrap().stage, FormationStage::AllBound);

    let mut net = Net { devices: vec![(creator, fid), (by_code, by_code_id), (by_qr, scan.status.formation_id)], queue: vec![] };
    net.finalize(h + 600);
    check_complete(&net, h + 600);
}

#[test]
fn a_wrong_code_is_detected_and_three_failures_stop_the_slot() {
    let h = real_now() - 7200;
    let creator = CircleMls::open_in_memory().unwrap();
    let st = creator.formation_create(ORIGIN.into(), "Creator".into(), vec!["Petra".into()], auth(0), h).unwrap();
    let fid = st.formation_id.clone();
    let slot = st.slots.iter().find(|s| !s.own).unwrap().slot_id.clone();
    let device = CircleMls::open_in_memory().unwrap();

    for run in 1..=3u32 {
        let now = h + u64::from(run) * 10;
        let offer = creator.formation_offer_code(fid.clone(), slot.clone(), now).unwrap();
        let right = offer.code().unwrap();
        let last = if right.ends_with('0') { '1' } else { '0' };
        let wrong = format!("{}{last}", &right[..right.len() - 1]);
        let entry = FormationCodeEntry::new(wrong, offer.announce().unwrap()).unwrap();
        let c2 = offer.on_c1(entry.c1().unwrap(), now).unwrap().unwrap();
        // PC-11: the invitee sees the wrong code, sends no C3, stores nothing.
        assert_eq!(device.formation_code_join(entry.clone(), c2.clone(), auth(1), now).unwrap(), CodeJoin::WrongCode);
        assert!(device.formation_code_join(entry, c2, auth(1), now).is_err(), "the run is over");
        // The creator never gets a C3; a forged one fails and counts.
        let forged = forged_c3(&offer.announce().unwrap());
        assert_eq!(creator.formation_code_check(offer.clone(), forged, now).unwrap(), CodeCheck::WrongCode { failures: run });
        assert!(creator.formation_confirm_code(offer, now).is_err(), "nothing to confirm");
    }
    assert!(creator.formation_offer_code(fid.clone(), slot.clone(), h + 50).is_err(), "PC-5 stop");
    creator.formation_continue_code_pairing(fid.clone(), slot.clone()).unwrap();
    assert!(creator.formation_offer_code(fid, slot, h + 60).is_ok());
}

#[test]
fn a_rejected_sas_retires_the_session() {
    let h = real_now() - 7200;
    let creator = CircleMls::open_in_memory().unwrap();
    let st = creator.formation_create(ORIGIN.into(), "Creator".into(), vec!["Petra".into()], auth(0), h).unwrap();
    let fid = st.formation_id.clone();
    let slot = st.slots.iter().find(|s| !s.own).unwrap().slot_id.clone();
    let offer = creator.formation_offer_code(fid.clone(), slot, h).unwrap();
    let entry = FormationCodeEntry::new(offer.code().unwrap(), offer.announce().unwrap()).unwrap();
    let c2 = offer.on_c1(entry.c1().unwrap(), h + 1).unwrap().unwrap();
    let device = CircleMls::open_in_memory().unwrap();
    let CodeJoin::Joined { c3, .. } = device.formation_code_join(entry, c2, auth(1), h + 2).unwrap() else { panic!() };
    assert!(matches!(creator.formation_code_check(offer.clone(), c3, h + 3).unwrap(), CodeCheck::Verified { .. }));
    assert_eq!(creator.formation_reject_code(offer.clone()).unwrap(), 1);
    assert!(creator.formation_confirm_code(offer, h + 4).is_err());
    let st = creator.formation_status(fid).unwrap();
    assert!(st.slots.iter().all(|s| s.own || s.state != SlotState::Bound));
}

#[test]
fn envelopes_and_garbage_are_not_code_messages() {
    assert!(code_message_info(b"{}".to_vec()).is_err());
    assert!(code_message_info(b"not json".to_vec()).is_err());
    assert!(code_nameplate("not a code".into()).is_err());
}

/// A well-formed C3 for the announced session with a wrong tag.
fn forged_c3(announce: &[u8]) -> Vec<u8> {
    use circlepost_mls::formation::code::Message;
    let info = code_message_info(announce.to_vec()).unwrap();
    let q2 = serde_json::from_str::<serde_json::Value>(include_str!("../../circlepost-core/tests/fixtures/formation/CP-PC-001-vectors.json"))
        .ok()
        .and_then(|v| v["inputs"]["qr2Text"].as_str().map(str::to_string))
        .expect("vector Q2");
    Message::Three { code_session_id: info.code_session_id, q2, tag_v: profile::encode_b64url(&[7u8; 32]) }.encode().unwrap()
}
