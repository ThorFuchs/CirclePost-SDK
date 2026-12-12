//! CP-FP-001 finalization (S03c) through the public API: FStart, one
//! KeyPackage offer per noncreator, the one initial group, C and R from actual
//! engine state, the complete readiness set (G03) on every device, the
//! activation gate for application records, exact retry and reopen.
//!
//! OpenMLS checks KeyPackage lifetimes against the system clock, so these
//! runs use real time: H lies two hours in the past and every logical `now`
//! stays at or before the actual time.

mod common;

use circlepost_mls::*;
use common::*;

#[test]
fn two_members_reach_the_complete_readiness_set() {
    let (net, f) = formed(2);
    check_complete(&net, f);
}

#[test]
fn three_members_reach_the_complete_readiness_set() {
    let (net, f) = formed(3);
    check_complete(&net, f);
}

#[test]
fn eight_members_reach_the_complete_readiness_set() {
    let (net, f) = formed(8);
    check_complete(&net, f);
}

#[test]
fn application_records_wait_for_cda_activation_and_the_provision_body_is_exact() {
    let (net, f) = formed(3);
    let (creator, fid) = &net.devices[0];
    // Before the provider assigns the CircleID there is no ordinary Circle:
    // a FormationID never addresses one.
    assert_eq!(net.status(0).circle_id, None);
    let blocked = creator.prepare_application(fid, 0, &msg_id(1), b"hello".to_vec(), None);
    assert!(matches!(blocked, Err(CircleMlsError::UnknownCircle)), "no application records before the CircleID is pinned");

    let activation = creator.formation_activation(fid.clone()).unwrap();
    assert_eq!(activation.issued_at, f);
    assert_eq!(activation.expires_at, f + 86_400);
    assert_eq!(activation.delivery_origin, ORIGIN);
    let body: serde_json::Value = serde_json::from_slice(activation.provision_body.as_ref().unwrap()).unwrap();
    let fields: Vec<&String> = body.as_object().unwrap().keys().collect();
    assert_eq!(fields.len(), 9, "seven-field D flattened plus C and R");
    assert!(body.get("circleID").is_none(), "the client never proposes a CircleID");
    assert_eq!(body["formationID"], fid.as_str());
    assert_eq!(body["rosterCommitment"], activation.roster_commitment.as_str());
    assert_eq!(body["formationContextCommitment"], activation.formation_context_commitment.as_str());
    assert_eq!(body["issuedAt"], f);
    assert_eq!(body["roster"].as_array().unwrap().len(), 3);
    // The provision body is exact JCS.
    assert_eq!(circlepost_mls::formation::jcs::canonical(&body).unwrap(), activation.provision_body.clone().unwrap());
    let invitee = net.devices[1].0.formation_activation(net.devices[1].1.clone()).unwrap();
    assert_eq!(invitee.provision_body, None, "only the creator provisions");
    assert_eq!(invitee.roster_commitment, activation.roster_commitment);

    // Activation comes only from a validated provider answer (tests/provider.rs).
    assert_eq!(net.status(0).stage, FormationStage::ReadinessComplete);
}

#[test]
fn activation_requires_the_complete_readiness_set() {
    let h = real_now() - 7200;
    let mut net = Net::bound(3, h);
    let (creator, fid) = &net.devices[0];
    assert!(creator.formation_activation(fid.clone()).is_err());
    let out = creator.formation_finalize(fid.clone(), h + 600).unwrap();
    assert!(creator.formation_finalize(fid.clone(), h + 601).is_err(), "never a second FStart");
    // Deliver only the FStart to one invitee: no group, no activation.
    let (target, offer) = net.route(&out.outbound[0], h + 610);
    let offer = offer.unwrap();
    assert_eq!(offer.status.stage, FormationStage::OfferSent);
    assert_eq!(offer.outbound.len(), 1);
    let after = net.devices[0].0.formation_receive(offer.outbound[0].clone(), h + 620).unwrap();
    assert_eq!(after.status.stage, FormationStage::Finalizing, "one offer of two: selection open");
    assert!(after.outbound.is_empty());
    assert!(net.devices[target].0.formation_activation(net.devices[target].1.clone()).is_err());
    net.queue = out.outbound[1..].to_vec();
    net.run(h + 700);
    check_complete(&net, h + 600);
}

#[test]
fn duplicates_return_the_cached_response_and_retransmit_is_exact() {
    let h = real_now() - 7200;
    let net = Net::bound(2, h);
    let (creator, fid) = &net.devices[0];
    let start = creator.formation_finalize(fid.clone(), h + 600).unwrap();
    let (invitee, ifid) = &net.devices[1];
    let offer = invitee.formation_receive(start.outbound[0].clone(), h + 610).unwrap();
    let again = invitee.formation_receive(start.outbound[0].clone(), h + 611).unwrap();
    assert_eq!(again.disposition, TransferDisposition::Duplicate);
    assert_eq!(again.outbound, offer.outbound, "identical cached offer envelope");
    assert!(invitee.formation_retransmit(ifid.clone(), h + 612).unwrap().contains(&offer.outbound[0]));

    let group = creator.formation_receive(offer.outbound[0].clone(), h + 620).unwrap();
    assert_eq!(group.status.stage, FormationStage::GroupEstablished);
    assert_eq!(group.outbound.len(), 2, "initial-group and the creator's readiness");
    let dup = creator.formation_receive(offer.outbound[0].clone(), h + 621).unwrap();
    assert_eq!(dup.disposition, TransferDisposition::Duplicate);
    assert_eq!(dup.outbound, group.outbound);
    let retry = creator.formation_retransmit(fid.clone(), h + 622).unwrap();
    for e in start.outbound.iter().chain(&group.outbound) {
        assert!(retry.contains(e));
    }

    let ready = invitee.formation_receive(group.outbound[0].clone(), h + 630).unwrap();
    assert_eq!(ready.status.stage, FormationStage::GroupEstablished);
    let complete = invitee.formation_receive(group.outbound[1].clone(), h + 631).unwrap();
    assert_eq!(complete.status.stage, FormationStage::ReadinessComplete);
    let done = creator.formation_receive(ready.outbound[0].clone(), h + 640).unwrap();
    assert_eq!(done.status.stage, FormationStage::ReadinessComplete);
    assert_eq!(
        invitee.formation_receive(group.outbound[0].clone(), h + 650).unwrap().disposition,
        TransferDisposition::Duplicate,
        "a replayed Welcome is only a duplicate"
    );
    check_complete(&net, h + 600);
}

#[test]
fn readiness_before_the_group_is_rejected_without_allocation() {
    let h = real_now() - 7200;
    let net = Net::bound(3, h);
    let (creator, fid) = &net.devices[0];
    let start = creator.formation_finalize(fid.clone(), h + 600).unwrap();
    let offers: Vec<Vec<u8>> = start.outbound.iter().map(|e| net.route(e, h + 610).1.unwrap().outbound[0].clone()).collect();
    creator.formation_receive(offers[0].clone(), h + 620).unwrap();
    let group = creator.formation_receive(offers[1].clone(), h + 621).unwrap();
    assert_eq!(group.outbound.len(), 4, "initial-group and readiness per invitee");
    // The creator's readiness before the initial group: deferred, nothing kept.
    let (i, early) = net.route(&group.outbound[1], h + 630);
    assert!(matches!(early, Err(CircleMlsError::NotPermitted(m)) if m.contains("deferred")));
    let (d, dfid) = &net.devices[i];
    assert_eq!(d.formation_status(dfid.clone()).unwrap().readiness_count, 0);
    assert_eq!(net.route(&group.outbound[0], h + 631).0, i);
    let st = d.formation_receive(group.outbound[1].clone(), h + 632).unwrap().status;
    assert_eq!(st.readiness_count, 2, "own and the creator's");
}

#[test]
fn finalization_state_survives_reopen() {
    let dir = std::env::temp_dir().join(format!("circle-mls-final-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("creator.sqlite");
    let _ = std::fs::remove_file(&path);
    let h = real_now() - 7200;
    let mut net = Net::bound(2, h);
    // Rebuild the creator on a file database with the same flow.
    let creator = CircleMls::open(path.to_str().unwrap()).unwrap();
    let st = creator.formation_create(ORIGIN.into(), "Creator".into(), vec!["Eva".into()], auth(0), h).unwrap();
    let fid = st.formation_id.clone();
    let slot = st.slots.iter().find(|s| !s.own).unwrap().slot_id.clone();
    let d = CircleMls::open_in_memory().unwrap();
    let q1 = creator.formation_pairing_qr(fid.clone(), slot, h + 10).unwrap();
    let scan = d.formation_scan_invitation(q1, auth(9), h + 10).unwrap();
    let challenge = creator.formation_scan_response(fid.clone(), scan.response_qr, h + 10).unwrap();
    let response = d.formation_receive(challenge.outbound[0].clone(), h + 11).unwrap();
    let confirm = creator.formation_receive(response.outbound[0].clone(), h + 12).unwrap();
    d.formation_receive(confirm.outbound[0].clone(), h + 13).unwrap();
    let acceptance = d.formation_consent(scan.status.formation_id.clone(), h + 14).unwrap();
    let attestation = creator.formation_receive(acceptance.outbound[0].clone(), h + 15).unwrap();
    d.formation_receive(attestation.outbound[0].clone(), h + 16).unwrap();
    let start = creator.formation_finalize(fid.clone(), h + 600).unwrap();
    drop(creator);
    let creator = CircleMls::open(path.to_str().unwrap()).unwrap();
    assert_eq!(creator.formation_status(fid.clone()).unwrap().stage, FormationStage::Finalizing);
    let retry = creator.formation_retransmit(fid.clone(), h + 601).unwrap();
    assert!(start.outbound.iter().all(|e| retry.contains(e)), "exact prepared FStart envelopes after reopen");
    net.devices = vec![(creator, fid), (d, scan.status.formation_id)];
    net.queue = start.outbound;
    net.run(h + 700);
    let (creator, fid) = net.devices.remove(0);
    drop(creator);
    let creator = CircleMls::open(path.to_str().unwrap()).unwrap();
    let st = creator.formation_status(fid).unwrap();
    assert_eq!(st.stage, FormationStage::ReadinessComplete);
    assert_eq!(creator.readiness_exporter(&st.formation_id, b"probe".to_vec()).unwrap().len(), 32, "the group survives reopen");
    let _ = std::fs::remove_dir_all(&dir);
}
