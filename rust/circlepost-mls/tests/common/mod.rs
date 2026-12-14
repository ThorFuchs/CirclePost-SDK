//! Shared harness for the formation integration tests: real devices with
//! their own databases, pairing of every slot, and envelope routing.
#![allow(dead_code)]

use std::time::{SystemTime, UNIX_EPOCH};

use circlepost_mls::formation::keys::FormationSigner;
use circlepost_mls::profile::encode_b64url;
use circlepost_mls::*;
use sha2::{Digest, Sha256};

pub const ORIGIN: &str = "https://delivery.example";

pub fn real_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

pub fn seed(role: &str, i: usize) -> [u8; 32] {
    Sha256::digest(format!("S03c test seed/{role}/{i}")).into()
}

pub fn auth(i: usize) -> AuthorizationPublicKey {
    AuthorizationPublicKey {
        key_id: encode_b64url(&seed("http-key", i)[..16]),
        public_key: FormationSigner::from_seed(&seed("http", i)).unwrap().public_key().to_vec(),
    }
}

pub fn msg_id(n: u32) -> String {
    let mut r = [0u8; 16];
    r[..4].copy_from_slice(&n.to_be_bytes());
    format!("m1.1796040000.{}", encode_b64url(&r))
}

/// Every device of one attempt: index 0 is the creator.
pub struct Net {
    pub devices: Vec<(CircleMls, String)>,
    pub queue: Vec<Vec<u8>>,
}

impl Net {
    /// Pairs and binds every slot, one person after another, from H = `h`.
    pub fn bound(n: usize, h: u64) -> Net {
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
    pub fn route(&self, envelope: &[u8], now: u64) -> (usize, Result<FormationOutput>) {
        for (i, (db, _)) in self.devices.iter().enumerate() {
            match db.formation_receive(envelope.to_vec(), now) {
                Err(CircleMlsError::InvalidInput(m)) if m.contains("no local formation key") => continue,
                other => return (i, other),
            }
        }
        panic!("envelope for no device")
    }

    pub fn status(&self, i: usize) -> FormationStatus {
        self.devices[i].0.formation_status(self.devices[i].1.clone()).unwrap()
    }

    /// Delivers the queue until it is empty. An envelope goes to the device
    /// that holds its recipient key; a deferred input (readiness before the
    /// group) is offered again in the next round.
    pub fn run(&mut self, now: u64) -> Vec<FormationOutput> {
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
    pub fn finalize(&mut self, f: u64) {
        let out = self.devices[0].0.formation_finalize(self.devices[0].1.clone(), f).unwrap();
        assert_eq!(out.status.stage, FormationStage::Finalizing);
        assert_eq!(out.outbound.len(), self.devices.len() - 1);
        self.queue = out.outbound;
        self.run(f + 60);
    }
}

pub fn formed(n: usize) -> (Net, u64) {
    let h = real_now() - 7200;
    let mut net = Net::bound(n, h);
    net.finalize(h + 600);
    (net, h + 600)
}

pub fn check_complete(net: &Net, f: u64) {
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
        // The group exists (the exporter needs a formed group), but there is
        // no CircleID and therefore no ordinary operation before provisioning.
        assert_eq!(s.circle_id, None);
        assert_eq!(net.devices[i].0.readiness_exporter(&s.formation_id, b"probe".to_vec()).unwrap().len(), 32);
        assert!(matches!(net.devices[i].0.status(&s.formation_id), Err(CircleMlsError::UnknownCircle)));
    }
}
