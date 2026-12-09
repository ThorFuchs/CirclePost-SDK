//! CDA-FP-001 finalization (S03c) through the public API: FStart, one
//! KeyPackage offer per noncreator, the one initial group, C and R from actual
//! engine state, the complete readiness set (G03) on every device, the
//! activation gate for application records, exact retry and reopen.
//!
//! OpenMLS checks KeyPackage lifetimes against the system clock, so these
//! runs use real time: H lies two hours in the past and every logical `now`
//! stays at or before the actual time.

use std::time::{SystemTime, UNIX_EPOCH};

use circle_mls::formation::keys::FormationSigner;
use circle_mls::profile::encode_b64url;
use circle_mls::*;
use sha2::{Digest, Sha256};

const ORIGIN: &str = "https://provider.example";

fn real_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn seed(role: &str, i: usize) -> [u8; 32] {
    Sha256::digest(format!("S03c test seed/{role}/{i}")).into()
}

fn auth(i: usize) -> AuthorizationKey {
    AuthorizationKey {
        key_id: encode_b64url(&seed("http-key", i)[..16]),
        public_key: FormationSigner::from_seed(&seed("http", i)).unwrap().public_key().to_vec(),
    }
}

fn msg_id(n: u32) -> String {
    let mut r = [0u8; 16];
    r[..4].copy_from_slice(&n.to_be_bytes());
    format!("m1.1796040000.{}", encode_b64url(&r))
}

/// Every device of one attempt: index 0 is the creator.
struct Net {
    devices: Vec<(CircleMls, String)>,
    queue: Vec<Vec<u8>>,
}

impl Net {
    /// Pairs and binds every slot, one person after another, from H = `h`.
    fn bound(n: usize, h: u64) -> Net {
        let creator = CircleMls::open_in_memory().unwrap();
        let labels: Vec<String> = (1..n).map(|i| format!("Person {i}")).collect();
        let st = creator.formation_create(ORIGIN.into(), "Creator".into(), labels, auth(0), h).unwrap();
        let fid = st.formation_id.clone();
        let slots: Vec<String> = st.slots.iter().filter(|s| !s.own).map(|s| s.slot_id.clone()).collect();
        let mut devices = vec![(creator, fid.clone())];
        for (i, slot) in slots.iter().enumerate() {
            let now = h + 10 * (i as u64 + 1);
            let d = CircleMls::open_in_memory().unwrap();
            let q1 = devices[0].0.formation_pairing_qr(fid.clone(), slot.clone(), now).unwrap();
            let scan = d.formation_scan_invitation(q1, auth(i + 1), now).unwrap();
            let own = scan.status.formation_id.clone();
            let c = &devices[0].0;
            let challenge = c.formation_scan_response(fid.clone(), scan.response_qr, now).unwrap();
            let response = d.formation_receive(challenge.outbound[0].clone(), now + 1).unwrap();
            let confirm = c.formation_receive(response.outbound[0].clone(), now + 2).unwrap();
            d.formation_receive(confirm.outbound[0].clone(), now + 3).unwrap();
            let acceptance = d.formation_consent(own.clone(), now + 4).unwrap();
            let attestation = c.formation_receive(acceptance.outbound[0].clone(), now + 5).unwrap();
            assert_eq!(d.formation_receive(attestation.outbound[0].clone(), now + 6).unwrap().status.stage, FormationStage::Bound);
            devices.push((d, own));
        }
        assert_eq!(devices[0].0.formation_status(fid).unwrap().stage, FormationStage::AllBound);
        Net { devices, queue: vec![] }
    }

    /// Delivers one envelope to the device that holds its recipient key.
    fn route(&self, envelope: &[u8], now: u64) -> (usize, Result<FormationOutput>) {
        for (i, (db, _)) in self.devices.iter().enumerate() {
            match db.formation_receive(envelope.to_vec(), now) {
                Err(CircleMlsError::InvalidInput(m)) if m.contains("no local formation key") => continue,
                other => return (i, other),
            }
        }
        panic!("envelope for no device")
    }

    fn status(&self, i: usize) -> FormationStatus {
        self.devices[i].0.formation_status(self.devices[i].1.clone()).unwrap()
    }

    /// Delivers the queue until it is empty. An envelope goes to the device
    /// that holds its recipient key; a deferred input (readiness before the
    /// group) is offered again in the next round.
    fn run(&mut self, now: u64) -> Vec<FormationOutput> {
        let mut outputs = vec![];
        let mut rounds = 0;
        while !self.queue.is_empty() {
            rounds += 1;
            assert!(rounds < 50, "no progress");
            let pending = std::mem::take(&mut self.queue);
            for envelope in pending {
                let mut delivered = false;
                for (db, _) in &self.devices {
                    match db.formation_receive(envelope.clone(), now) {
                        Ok(out) => {
                            assert_ne!(out.disposition, TransferDisposition::Conflict, "{:?}", out.status.stopped);
                            self.queue.extend(out.outbound.iter().cloned());
                            outputs.push(out);
                            delivered = true;
                            break;
                        }
                        Err(CircleMlsError::InvalidInput(m)) if m.contains("no local formation key") => continue,
                        Err(CircleMlsError::NotPermitted(m)) if m.contains("deferred") => {
                            self.queue.push(envelope.clone());
                            delivered = true;
                            break;
                        }
                        Err(e) => panic!("delivery failed: {e:?}"),
                    }
                }
                assert!(delivered, "envelope for no device");
            }
        }
        outputs
    }

    /// FStart at `f`, then every transfer until G03.
    fn finalize(&mut self, f: u64) {
        let out = self.devices[0].0.formation_finalize(self.devices[0].1.clone(), f).unwrap();
        assert_eq!(out.status.stage, FormationStage::Finalizing);
        assert_eq!(out.outbound.len(), self.devices.len() - 1);
        self.queue = out.outbound;
        self.run(f + 60);
    }
}

fn formed(n: usize) -> (Net, u64) {
    let h = real_now() - 7200;
    let mut net = Net::bound(n, h);
    net.finalize(h + 600);
    (net, h + 600)
}

fn check_complete(net: &Net, f: u64) {
    let creator = net.status(0);
    let r = creator.roster_commitment.clone().expect("R");
    let c = creator.formation_context_commitment.clone().expect("C");
    for i in 0..net.devices.len() {
        let s = net.status(i);
        assert_eq!(s.stage, FormationStage::ReadinessComplete, "device {i}");
        assert_eq!(s.stopped, None);
        assert_eq!(s.roster_commitment.as_deref(), Some(r.as_str()), "one R everywhere");
        assert_eq!(s.formation_context_commitment.as_deref(), Some(c.as_str()));
        assert_eq!(s.bound_roster_commitment, creator.bound_roster_commitment);
        assert_eq!(s.readiness_count as usize, net.devices.len());
        assert_eq!(s.member_count as usize, net.devices.len());
        assert_eq!(s.finalization_issued_at, Some(f));
        assert_eq!(s.finalization_expires_at, Some(f + 86_400));
        assert!(s.slots.iter().all(|x| x.state == SlotState::Bound && x.member_id.is_some()));
        let circle = net.devices[i].0.status(&s.circle_id).unwrap();
        assert_eq!(circle.phase, Phase::Active);
        assert_eq!(circle.epoch, 1);
    }
}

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
fn application_records_wait_for_cda_activation() {
    let (net, f) = formed(3);
    let (creator, fid) = &net.devices[0];
    let circle = net.status(0).circle_id;
    let blocked = creator.prepare_application(&circle, 0, &msg_id(1), b"hello".to_vec(), None);
    assert!(matches!(blocked, Err(CircleMlsError::NotPermitted(m)) if m.contains("activat")), "no application records before activation");

    let activation = creator.formation_activation(fid.clone()).unwrap();
    assert_eq!(activation.issued_at, f);
    assert_eq!(activation.expires_at, f + 86_400);
    assert_eq!(activation.provider_origin, ORIGIN);
    let body: serde_json::Value = serde_json::from_slice(activation.provision_body.as_ref().unwrap()).unwrap();
    let fields: Vec<&String> = body.as_object().unwrap().keys().collect();
    assert_eq!(fields.len(), 10, "D flattened plus C and R");
    assert_eq!(body["rosterCommitment"], activation.roster_commitment.as_str());
    assert_eq!(body["formationContextCommitment"], activation.formation_context_commitment.as_str());
    assert_eq!(body["issuedAt"], f);
    assert_eq!(body["roster"].as_array().unwrap().len(), 3);
    // The provision body is exact JCS.
    assert_eq!(circle_mls::formation::jcs::canonical(&body).unwrap(), activation.provision_body.clone().unwrap());
    let invitee = net.devices[1].0.formation_activation(net.devices[1].1.clone()).unwrap();
    assert_eq!(invitee.provision_body, None, "only the creator provisions");
    assert_eq!(invitee.roster_commitment, activation.roster_commitment);

    assert!(creator.formation_mark_activated(fid.clone(), invitee.formation_context_commitment.clone()).is_err(), "another value than R");
    let st = creator.formation_mark_activated(fid.clone(), activation.roster_commitment.clone()).unwrap();
    assert_eq!(st.stage, FormationStage::Activated);
    creator.prepare_application(&circle, 0, &msg_id(1), b"hello".to_vec(), None).unwrap();
    // Still blocked on a device that has not recorded activation.
    assert!(net.devices[1].0.prepare_application(&circle, 0, &msg_id(2), b"x".to_vec(), None).is_err());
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
    assert_eq!(creator.status(&st.circle_id).unwrap().epoch, 1);
    let _ = std::fs::remove_dir_all(&dir);
}
