//! CP-FP-001 provider lifecycle, advisory stop and custody (S03d) through
//! the public API: exact provision and activation requests, the decision
//! table for validated answers, bounded scheduling, local activation only on
//! a matching `200 active`, advisory stops between bound members, and erasure
//! of formation keys and unfinished MLS state.
//!
//! `FakeProvider` follows CP-FP-001 §6 (edition 0.1.0-draft.23) closely
//! enough to drive the client: formation routes are keyed by FormationID, the
//! provider generates the CircleID at the first provision and returns it in
//! every CircleStatus, it recomputes R from D and C, counts distinct
//! confirmations and closes a pending Circle on abort. It is a test double,
//! not a conforming provider.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use circlepost_mls::formation::commitment::{commit, ROSTER_COMMITMENT};
use circlepost_mls::formation::jcs::canonical;
use circlepost_mls::profile::encode_b64url;
use circlepost_mls::*;
use common::*;
use serde_json::{json, Value};

struct Circle {
    /// Provider-generated at the first admitted provision.
    circle_id: String,
    body: Vec<u8>,
    descriptor: Value,
    confirmed: BTreeSet<String>,
    state: &'static str,
    outcome: &'static str,
}

#[derive(Default)]
struct FakeProvider {
    /// Keyed by FormationID.
    circles: BTreeMap<String, Circle>,
    /// Source of fresh CircleIDs (a test stand-in for 16 CSPRNG octets).
    issued: u8,
    /// Forced answer for the next request, if any.
    script: Vec<ProviderOutcome>,
    requests: Vec<ProviderRequest>,
}

fn problem(http_status: u16, code: &str) -> ProviderOutcome {
    ProviderOutcome::Problem { http_status, code: code.into(), retry_after: None }
}

impl FakeProvider {
    fn status(c: &Circle) -> ProviderCircleStatus {
        let d = &c.descriptor;
        ProviderCircleStatus {
            circle_id: c.circle_id.clone(),
            formation_id: d["formationID"].as_str().unwrap().into(),
            roster_commitment: d["rosterCommitment"].as_str().unwrap().into(),
            roster_size: d["roster"].as_array().unwrap().len() as u64,
            confirmations_received: c.confirmed.len() as u64,
            expires_at: d["expiresAt"].as_u64().unwrap(),
            state: c.state.into(),
            formation_outcome: c.outcome.into(),
        }
    }

    fn handle(&mut self, r: &ProviderRequest, now: u64) -> ProviderOutcome {
        self.requests.push(r.clone());
        if !self.script.is_empty() {
            return self.script.remove(0);
        }
        let body: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(canonical(&body).unwrap(), r.body, "request bodies are exact JCS");
        match r.operation {
            ProviderOperation::Provision => {
                if let Some(c) = self.circles.get(&r.formation_id) {
                    return if c.body == r.body { ProviderOutcome::Status { http_status: 200, status: Self::status(c) } } else { problem(409, "circlepost.circle_conflict") };
                }
                assert_eq!(body.as_object().unwrap().len(), 9, "seven-field D plus C and R");
                assert!(body.get("circleID").is_none(), "a client never proposes a CircleID");
                assert_eq!(body["creatorMemberID"], r.member_id.as_str(), "only the creator provisions");
                assert_eq!(body["formationID"], r.formation_id.as_str(), "path FormationID equals the body");
                let (f, e) = (body["issuedAt"].as_u64().unwrap(), body["expiresAt"].as_u64().unwrap());
                assert_eq!(e - f, 86_400);
                if now >= e {
                    return problem(410, "circlepost.formation_expired");
                }
                let mut d = body.clone();
                let c_ = d.as_object_mut().unwrap().remove("formationContextCommitment").unwrap();
                d.as_object_mut().unwrap().remove("rosterCommitment");
                let r_ = commit(ROSTER_COMMITMENT, &json!({"descriptor": d, "formationContextCommitment": c_})).unwrap();
                assert_eq!(body["rosterCommitment"], r_.as_str(), "the provider recomputes R from D and C");
                self.issued += 1;
                let circle_id = encode_b64url(&[0xc0 ^ self.issued; 16]);
                let c = Circle { circle_id, body: r.body.clone(), descriptor: body, confirmed: BTreeSet::new(), state: "pending", outcome: "pending" };
                let s = Self::status(&c);
                self.circles.insert(r.formation_id.clone(), c);
                ProviderOutcome::Status { http_status: 201, status: s }
            }
            ProviderOperation::Activate | ProviderOperation::Abort => {
                let Some(c) = self.circles.get_mut(&r.formation_id) else { return problem(401, "circlepost.authentication_failed") };
                assert_eq!(body.as_object().unwrap().len(), 2);
                if body["formationID"] != c.descriptor["formationID"] || body["rosterCommitment"] != c.descriptor["rosterCommitment"] {
                    return problem(409, "circlepost.roster_commitment_conflict");
                }
                let roster: Vec<&str> = c.descriptor["roster"].as_array().unwrap().iter().map(|m| m["memberID"].as_str().unwrap()).collect();
                assert!(roster.contains(&r.member_id.as_str()));
                match (r.operation, c.state, c.outcome) {
                    (_, "closed", "aborted") => problem(410, "circlepost.formation_aborted"),
                    (ProviderOperation::Abort, "active", _) => problem(409, "circlepost.formation_already_active"),
                    (ProviderOperation::Abort, "pending", _) => {
                        c.state = "closed";
                        c.outcome = "aborted";
                        ProviderOutcome::Status { http_status: 200, status: Self::status(c) }
                    }
                    (ProviderOperation::Activate, "active", _) => ProviderOutcome::Status { http_status: 200, status: Self::status(c) },
                    (ProviderOperation::Activate, "pending", _) => {
                        c.confirmed.insert(r.member_id.clone());
                        if c.confirmed.len() == roster.len() {
                            c.state = "active";
                            c.outcome = "activated";
                            ProviderOutcome::Status { http_status: 200, status: Self::status(c) }
                        } else {
                            ProviderOutcome::Status { http_status: 202, status: Self::status(c) }
                        }
                    }
                    other => panic!("unexpected {other:?}"),
                }
            }
        }
    }
}

/// Runs device `i` until it idles or must wait; returns the step it stopped at.
fn drive(net: &Net, i: usize, provider: &mut FakeProvider, now: u64) -> ProviderStep {
    let (db, fid) = &net.devices[i];
    for _ in 0..100 {
        match db.formation_provider_step(fid.clone(), now).unwrap() {
            ProviderStep::Send { request } => {
                let outcome = provider.handle(&request, now);
                db.formation_provider_outcome(fid.clone(), request.dispatch, outcome, now).unwrap();
            }
            other => return other,
        }
    }
    panic!("no progress")
}

/// Every device drives its provider requests, in rounds, until all idle.
fn activate_all(net: &Net, provider: &mut FakeProvider, mut now: u64) -> u64 {
    for _ in 0..40 {
        let mut next = None::<u64>;
        for i in 0..net.devices.len() {
            if let ProviderStep::Wait { not_before } = drive(net, i, provider, now) {
                next = Some(next.map_or(not_before, |n| n.min(not_before)));
            }
        }
        match next {
            Some(t) => now = t,
            None => return now,
        }
    }
    panic!("activation did not settle")
}

fn provider_of(net: &Net, i: usize) -> ProviderProgress {
    net.status(i).provider.unwrap()
}

#[test]
fn three_members_activate_through_the_provider_and_erase_formation_keys() {
    let (net, f) = formed(3);
    let mut provider = FakeProvider::default();
    // Noncreators may confirm before provisioning is observed: generic 401,
    // no pause, bounded retry.
    let early = drive(&net, 1, &mut provider, f + 100);
    assert!(matches!(early, ProviderStep::Wait { .. }), "{early:?}");
    assert_eq!(provider.requests.last().unwrap().operation, ProviderOperation::Activate);
    let p = provider_of(&net, 1);
    assert!(p.confirmation_exposed && p.paused.is_none() && p.observation == ProviderObservation::Unknown);
    assert_eq!(net.status(1).circle_id, None, "a generic 401 carries no CircleID");

    let end = activate_all(&net, &mut provider, f + 101);
    assert_eq!(provider.requests.iter().filter(|r| r.operation == ProviderOperation::Provision).count(), 1);
    assert!(provider.requests.iter().all(|r| r.formation_id == net.status(0).formation_id), "formation routes use the FormationID");
    let circle = provider.circles.values().next().unwrap().circle_id.clone();
    assert_ne!(circle, net.status(0).formation_id);
    for i in 0..3 {
        let s = net.status(i);
        assert_eq!(s.stage, FormationStage::Activated, "device {i}");
        assert_eq!(s.circle_id.as_deref(), Some(circle.as_str()), "every member pinned the provider-assigned CircleID");
        assert_eq!(s.provider.as_ref().unwrap().observation, ProviderObservation::Active);
        assert!(s.keys_erased, "temporary formation keys erased after activation");
        assert!(!s.mls_state_erased);
        assert!(net.devices[i].0.formation_retransmit(net.devices[i].1.clone(), end).unwrap().is_empty());
        assert!(matches!(net.devices[i].0.formation_provider_step(net.devices[i].1.clone(), end).unwrap(), ProviderStep::Idle { .. }));
        assert!(matches!(net.devices[i].0.status(&s.formation_id), Err(CircleMlsError::UnknownCircle)), "addressed by CircleID only");
        net.devices[i].0.prepare_application(&circle, 0, &msg_id(i as u32 + 1), b"hello".to_vec(), None).unwrap();
    }
    // The records bind the pinned CircleID: a member integrates another's.
    let first = net.devices[0].0.pending_record(&circle).unwrap().unwrap();
    let entry = LogEntry { sequence: 1, sender_member_id: net.status(0).member_id, message_id: first.message_id, payload: first.bytes };
    assert!(matches!(net.devices[1].0.receive(&circle, entry).unwrap(), ReceiveOutcome::Application { .. }));
    let creator = provider_of(&net, 0);
    assert!(creator.provision_exposed && creator.confirmation_exposed && creator.readiness_exposed);
    assert!(net.devices[0].0.formation_abort(net.devices[0].1.clone(), "late".into(), false, end).is_err(), "active: use Leave");
    assert!(net.devices[0].0.formation_stop(net.devices[0].1.clone(), "late".into()).is_err());
}

#[test]
fn a_request_is_recorded_before_it_leaves_and_superseded_replies_are_ignored() {
    let (net, f) = formed(2);
    let (db, fid) = &net.devices[0];
    let ProviderStep::Send { request: first } = db.formation_provider_step(fid.clone(), f + 100).unwrap() else { panic!() };
    assert_eq!(first.operation, ProviderOperation::Provision);
    assert_eq!(first.member_id, net.status(0).member_id);
    assert_eq!(first.key_id, auth(0).key_id, "signed with the initial authorization key");
    let p = provider_of(&net, 0);
    assert!(p.provision_exposed, "exposure is durable before the request is returned");
    assert_eq!(p.attempts_used, 1);
    // No answer (crash, lost reply): the next step supersedes the flight
    // with the identical body.
    let ProviderStep::Send { request: second } = db.formation_provider_step(fid.clone(), f + 101).unwrap() else { panic!() };
    assert_eq!(second.body, first.body);
    assert!(second.dispatch > first.dispatch);
    let mut provider = FakeProvider::default();
    let answer = provider.handle(&first, f + 102);
    let st = db.formation_provider_outcome(fid.clone(), first.dispatch, answer.clone(), f + 102).unwrap();
    assert_eq!(st.provider.as_ref().unwrap().observation, ProviderObservation::Unknown, "older reply ignored");
    let st = db.formation_provider_outcome(fid.clone(), second.dispatch, answer, f + 103).unwrap();
    assert_eq!(st.provider.unwrap().observation, ProviderObservation::Pending);
    // Progress to the own confirmation is immediate.
    let ProviderStep::Send { request } = db.formation_provider_step(fid.clone(), f + 103).unwrap() else { panic!() };
    assert_eq!(request.operation, ProviderOperation::Activate);
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(body, json!({"formationID": fid, "rosterCommitment": net.status(0).roster_commitment}));
}

#[test]
fn scheduling_is_bounded_with_backoff_retry_after_and_explicit_resume() {
    let (net, f) = formed(2);
    let (db, fid) = &net.devices[1];
    let mut now = f + 100;
    let mut delays = vec![];
    for k in 1..=12u64 {
        let ProviderStep::Send { request } = db.formation_provider_step(fid.clone(), now).unwrap() else { panic!("attempt {k}") };
        let retry_after = if k == 3 { Some(90) } else { None };
        let st = db
            .formation_provider_outcome(fid.clone(), request.dispatch, ProviderOutcome::Problem { http_status: 503, code: "circlepost.delivery_service_unavailable".into(), retry_after }, now)
            .unwrap();
        let next = st.provider.unwrap().next_attempt_at;
        delays.push(next - now);
        // Restart or re-entry never shortens the delay.
        if k < 12 {
            assert!(matches!(db.formation_provider_step(fid.clone(), now).unwrap(), ProviderStep::Wait { not_before } if not_before == next));
        }
        now = next;
    }
    assert_eq!(delays, vec![1, 2, 90, 8, 16, 32, 60, 60, 60, 60, 60, 60], "min(60, 2^(k-1)), Retry-After wins");
    assert!(matches!(db.formation_provider_step(fid.clone(), now).unwrap(), ProviderStep::Idle { reason } if reason.contains("episode")));
    // Explicit resumes, up to the total of 64.
    for _ in 0..13 {
        db.formation_provider_resume(fid.clone(), now).unwrap();
        while let ProviderStep::Send { request } = db.formation_provider_step(fid.clone(), now).unwrap() {
            let st = db.formation_provider_outcome(fid.clone(), request.dispatch, ProviderOutcome::Unknown { reason: "timeout".into() }, now).unwrap();
            now = st.provider.unwrap().next_attempt_at;
        }
    }
    assert_eq!(provider_of(&net, 1).attempts_used, 64);
    assert!(matches!(db.formation_provider_step(fid.clone(), now).unwrap(), ProviderStep::Idle { reason } if reason.contains("64")));
}

#[test]
fn pauses_and_halts_follow_the_decision_table() {
    // 429 without Retry-After pauses; a resume continues.
    let (net, f) = formed(2);
    let (db, fid) = &net.devices[0];
    let mut provider = FakeProvider { script: vec![ProviderOutcome::Problem { http_status: 429, code: "circlepost.rate_limited".into(), retry_after: None }], ..Default::default() };
    assert!(matches!(drive(&net, 0, &mut provider, f + 100), ProviderStep::Idle { reason } if reason.contains("429")));
    db.formation_provider_resume(fid.clone(), f + 200).unwrap();
    assert!(matches!(drive(&net, 0, &mut provider, f + 200), ProviderStep::Wait { .. }));
    assert_eq!(provider_of(&net, 0).observation, ProviderObservation::Pending);
    // A generic 401 to the creator pauses (no early rendezvous for it).
    provider.script.push(problem(401, "circlepost.authentication_failed"));
    let step = drive(&net, 0, &mut provider, f + 300);
    assert!(matches!(step, ProviderStep::Idle { ref reason } if reason.contains("401")), "{step:?}");
    assert_eq!(provider_of(&net, 0).observation, ProviderObservation::Pending, "a 401 never changes the observation");

    // 409 roster_commitment_conflict: sticky safety halt; keys go, MLS stays.
    let (net, f) = formed(2);
    let mut provider = FakeProvider { script: vec![problem(409, "circlepost.roster_commitment_conflict")], ..Default::default() };
    assert!(matches!(drive(&net, 1, &mut provider, f + 100), ProviderStep::Idle { reason } if reason.contains("stopped")));
    let s = net.status(1);
    assert!(s.stopped.unwrap().contains("conflict"));
    assert!(s.keys_erased && !s.mls_state_erased, "exposed readiness and confirmation: keep reconciliation material");

    // A status for another deadline halts.
    let (net, f) = formed(2);
    let mut provider = FakeProvider::default();
    let (db, fid) = &net.devices[0];
    let ProviderStep::Send { request } = db.formation_provider_step(fid.clone(), f + 100).unwrap() else { panic!() };
    let ProviderOutcome::Status { status, .. } = provider.handle(&request, f + 100) else { panic!() };
    let wrong = ProviderCircleStatus { expires_at: status.expires_at + 1, ..status.clone() };
    let st = db.formation_provider_outcome(fid.clone(), request.dispatch, ProviderOutcome::Status { http_status: 201, status: wrong }, f + 100).unwrap();
    assert!(st.stopped.unwrap().contains("pinned"));

    // Active before the own confirmation escaped: conflict, never activation.
    let (net, f) = formed(2);
    let (db, fid) = &net.devices[0];
    let ProviderStep::Send { request } = db.formation_provider_step(fid.clone(), f + 100).unwrap() else { panic!() };
    let active = ProviderCircleStatus { confirmations_received: 2, state: "active".into(), formation_outcome: "activated".into(), ..status };
    let own = net.status(0);
    assert_eq!(request.formation_id, *fid);
    let active = ProviderCircleStatus {
        formation_id: fid.clone(),
        roster_commitment: own.roster_commitment.unwrap(),
        expires_at: own.finalization_expires_at.unwrap(),
        ..active
    };
    let st = db.formation_provider_outcome(fid.clone(), request.dispatch, ProviderOutcome::Status { http_status: 200, status: active }, f + 100).unwrap();
    assert!(st.stopped.unwrap().contains("before the own confirmation"));
    assert_ne!(st.stage, FormationStage::Activated);
}

#[test]
fn expiry_and_late_reconciliation() {
    // A first provision answered 410 formation_expired: remote history
    // unknown, terminal; the unfinished MLS state is discarded.
    let (net, f) = formed(2);
    let mut provider = FakeProvider { script: vec![problem(410, "circlepost.formation_expired")], ..Default::default() };
    drive(&net, 0, &mut provider, f + 100);
    let s = net.status(0);
    assert_eq!(s.provider.unwrap().observation, ProviderObservation::ExpiredHistoryUnknown);
    assert!(s.keys_erased && s.mls_state_erased);
    assert_eq!(s.circle_id, None, "a Problem carries no CircleID");
    assert!(matches!(net.devices[0].0.readiness_exporter(&s.formation_id, vec![]), Err(CircleMlsError::NotPermitted(m)) if m.contains("erased")));

    // After E: nothing automatic; an explicit episode may only reconcile an
    // already exposed confirmation, at most eight times.
    let (net, f) = formed(2);
    let e = f + 86_400;
    let (db, fid) = &net.devices[1];
    let ProviderStep::Send { request } = db.formation_provider_step(fid.clone(), f + 100).unwrap() else { panic!() };
    db.formation_provider_outcome(fid.clone(), request.dispatch, ProviderOutcome::Unknown { reason: "lost".into() }, f + 100).unwrap();
    assert!(matches!(db.formation_provider_step(fid.clone(), e).unwrap(), ProviderStep::Idle { reason } if reason.contains("deadline")));
    db.formation_provider_resume(fid.clone(), e).unwrap();
    let mut now = e;
    let mut sent = 0;
    loop {
        match db.formation_provider_step(fid.clone(), now).unwrap() {
            ProviderStep::Send { request: r } => {
                assert_eq!(r.body, request.body, "only the exact original request");
                sent += 1;
                db.formation_provider_outcome(fid.clone(), r.dispatch, ProviderOutcome::Unknown { reason: "lost".into() }, now).unwrap();
            }
            ProviderStep::Wait { not_before } => now = not_before,
            ProviderStep::Idle { .. } => break,
        }
    }
    assert_eq!(sent, 8, "{:?}", db.formation_provider_step(fid.clone(), now).unwrap());
    // The creator never provisioned: no new first provision after E.
    net.devices[0].0.formation_provider_resume(net.devices[0].1.clone(), e).unwrap();
    assert!(matches!(net.devices[0].0.formation_provider_step(net.devices[0].1.clone(), e).unwrap(), ProviderStep::Idle { .. }));
}

#[test]
fn abort_before_finalization_stops_bound_members_and_discards_unexposed_state() {
    let h = real_now() - 7200;
    let net = Net::bound(3, h);
    let (creator, fid) = &net.devices[0];
    let out = creator.formation_abort(fid.clone(), "changed my mind".into(), false, h + 500).unwrap();
    assert_eq!(out.outbound.len(), 2, "one advisory per bound member");
    assert!(out.status.stopped.as_ref().unwrap().contains("local abort"));
    assert!(out.status.keys_erased && out.status.mls_state_erased, "nothing exposed: safe discard");
    assert!(matches!(creator.readiness_exporter(&out.status.formation_id, vec![]), Err(CircleMlsError::NotPermitted(m)) if m.contains("erased")));
    assert_eq!(creator.formation_retransmit(fid.clone(), h + 501).unwrap(), out.outbound, "exact advisories stay deliverable");
    assert!(creator.formation_finalize(fid.clone(), h + 600).is_err());
    for e in &out.outbound {
        let (i, r) = net.route(e, h + 510);
        let st = r.unwrap().status;
        assert!(st.stopped.unwrap().starts_with("advisory stop from"), "device {i}");
        assert!(st.mls_state_erased);
        // A second delivery is only a duplicate... of a now erased attempt.
        assert!(net.devices[i].0.formation_receive(e.clone(), h + 511).is_err());
    }
}

#[test]
fn abort_after_the_group_with_provider_abort() {
    let (net, f) = formed(3);
    let mut provider = FakeProvider::default();
    // The creator provisions (pending), then a noncreator cancels.
    drive(&net, 0, &mut provider, f + 100);
    assert_eq!(provider_of(&net, 0).observation, ProviderObservation::Pending);
    let (db, fid) = &net.devices[2];
    let out = db.formation_abort(fid.clone(), "no".into(), true, f + 200).unwrap();
    assert_eq!(out.outbound.len(), 2, "peer-to-peer with the verified B");
    assert!(out.status.provider.as_ref().unwrap().abort_requested);
    assert!(out.status.keys_erased && !out.status.mls_state_erased, "readiness was exposed: keep reconciliation material");
    let ProviderStep::Send { request } = db.formation_provider_step(fid.clone(), f + 201).unwrap() else { panic!() };
    assert_eq!(request.operation, ProviderOperation::Abort);
    let answer = provider.handle(&request, f + 201);
    let st = db.formation_provider_outcome(fid.clone(), request.dispatch, answer, f + 201).unwrap();
    assert_eq!(st.provider.unwrap().observation, ProviderObservation::Aborted);
    assert!(st.mls_state_erased, "terminal outcome: unfinished MLS state retired");
    for e in &out.outbound {
        let (i, r) = net.route(e, f + 210);
        assert!(r.unwrap().status.stopped.unwrap().starts_with("advisory stop"), "device {i}");
        // A stopped member never confirms; its pending provider state is closed.
        assert!(matches!(net.devices[i].0.formation_provider_step(net.devices[i].1.clone(), f + 211).unwrap(), ProviderStep::Idle { .. }));
    }
    // The other members learn the terminal outcome only from the provider.
    assert_eq!(provider.circles.values().next().unwrap().outcome, "aborted");
}

#[test]
fn advisory_with_an_unknown_context_only_halts() {
    let h = real_now() - 7200;
    let net = Net::bound(3, h);
    let f = h + 600;
    let start = net.devices[0].0.formation_finalize(net.devices[0].1.clone(), f).unwrap();
    // One invitee admits FStart; the other never sees it.
    let (i, _) = net.route(&start.outbound[0], f + 10);
    let j = 3 - i;
    let out = net.devices[0].0.formation_abort(net.devices[0].1.clone(), "stop".into(), false, f + 20).unwrap();
    for e in &out.outbound {
        let (k, r) = net.route(e, f + 30);
        let stopped = r.unwrap().status.stopped.unwrap();
        if k == i {
            assert!(stopped.starts_with("advisory stop from"), "known F0: exact advisory");
        } else {
            assert_eq!(k, j);
            assert!(stopped.starts_with("safety halt"), "unknown F0: only a halt, no adoption of F/E");
        }
    }

}

#[test]
fn explicit_discard_after_a_stop_with_exposure() {
    let (net, f) = formed(2);
    let (db, fid) = &net.devices[1];
    assert!(db.formation_discard(fid.clone()).is_err(), "stop first");
    let st = db.formation_abort(fid.clone(), "bye".into(), false, f + 100).unwrap().status;
    assert!(st.keys_erased && !st.mls_state_erased);
    let st = db.formation_discard(fid.clone()).unwrap();
    assert!(st.mls_state_erased);
    assert!(matches!(db.readiness_exporter(&st.formation_id, vec![]), Err(CircleMlsError::NotPermitted(m)) if m.contains("erased")));
    assert!(matches!(db.formation_provider_step(fid.clone(), f + 101).unwrap(), ProviderStep::Idle { .. }));
}

#[test]
fn invitee_stop_before_binding_is_local_only() {
    let h = real_now() - 7200;
    let creator = CircleMls::open_in_memory().unwrap();
    let st = creator.formation_create(ORIGIN.into(), "C".into(), vec!["E".into()], auth(0), h).unwrap();
    let slot = st.slots.iter().find(|s| !s.own).unwrap().slot_id.clone();
    let q1 = creator.formation_pairing_qr(st.formation_id.clone(), slot, h).unwrap();
    let d = CircleMls::open_in_memory().unwrap();
    let scan = d.formation_scan_invitation(q1, auth(1), h).unwrap();
    let out = d.formation_abort(scan.status.formation_id.clone(), "decline".into(), false, h + 1).unwrap();
    assert!(out.outbound.is_empty(), "no unbound key may emit a protocol abort");
    assert!(out.status.keys_erased && out.status.mls_state_erased);
    assert!(d.formation_abort(scan.status.formation_id, "again".into(), false, h + 2).is_err());
}

#[test]
fn the_first_validated_status_pins_the_provider_circle_id() {
    let (net, f) = formed(2);
    let mut provider = FakeProvider::default();
    let (db, fid) = &net.devices[0];
    // Provision `201 pending` pins the CircleID on the creator.
    let ProviderStep::Send { request } = db.formation_provider_step(fid.clone(), f + 100).unwrap() else { panic!() };
    assert_eq!((request.operation, request.formation_id.as_str()), (ProviderOperation::Provision, fid.as_str()));
    let answer = provider.handle(&request, f + 100);
    let ProviderOutcome::Status { status, .. } = answer.clone() else { panic!() };
    let st = db.formation_provider_outcome(fid.clone(), request.dispatch, answer, f + 100).unwrap();
    let circle = status.circle_id.clone();
    assert_eq!(st.circle_id.as_deref(), Some(circle.as_str()));
    // Pinned but pending: addressable, yet no application record before activation.
    assert_eq!(db.status(&circle).unwrap().epoch, 1);
    let blocked = db.prepare_application(&circle, 0, &msg_id(1), b"x".to_vec(), None);
    assert!(matches!(blocked, Err(CircleMlsError::NotPermitted(m)) if m.contains("activat")), "no application records before activation");
    // The own activation answered with another CircleID: sticky conflict.
    let ProviderStep::Send { request } = db.formation_provider_step(fid.clone(), f + 100).unwrap() else { panic!() };
    assert_eq!(request.operation, ProviderOperation::Activate);
    let ProviderOutcome::Status { http_status, status: s } = provider.handle(&request, f + 100) else { panic!() };
    assert_eq!(http_status, 202);
    let other = ProviderCircleStatus { circle_id: encode_b64url(&[0x5a; 16]), ..s };
    let st = db.formation_provider_outcome(fid.clone(), request.dispatch, ProviderOutcome::Status { http_status, status: other }, f + 100).unwrap();
    assert!(st.stopped.unwrap().contains("different CircleID"));
    assert_eq!(st.circle_id.as_deref(), Some(circle.as_str()), "the first pin stays");
    assert_ne!(st.stage, FormationStage::Activated);
    assert!(matches!(db.formation_provider_step(fid.clone(), f + 200).unwrap(), ProviderStep::Idle { .. }));

    // The invitee pins from its own activation answer.
    let mut now = f + 100;
    while let ProviderStep::Wait { not_before } = drive(&net, 1, &mut provider, now) {
        now = not_before;
    }
    let invitee = net.status(1);
    assert_eq!(invitee.circle_id.as_deref(), Some(circle.as_str()));
    assert_eq!(invitee.provider.unwrap().observation, ProviderObservation::Active);
}

#[test]
fn malformed_or_locally_taken_circle_ids_are_never_pinned() {
    let (net, f) = formed(2);
    let (db, fid) = &net.devices[0];
    let ProviderStep::Send { request } = db.formation_provider_step(fid.clone(), f + 100).unwrap() else { panic!() };
    let ProviderOutcome::Status { status, .. } = FakeProvider::default().handle(&request, f + 100) else { panic!() };
    // A noncanonical circleID is an untrusted response: pause, pin nothing.
    let bad = ProviderCircleStatus { circle_id: "AAAA".into(), ..status.clone() };
    let st = db.formation_provider_outcome(fid.clone(), request.dispatch, ProviderOutcome::Status { http_status: 201, status: bad }, f + 100).unwrap();
    assert!(st.provider.unwrap().paused.unwrap().contains("circleID"));
    assert_eq!(st.circle_id, None);

    // A CircleID that another local membership already pinned halts.
    let other = encode_b64url(&[0x42; 16]);
    db.begin_formation(&other, &encode_b64url(&[0x43; 16]), ORIGIN).unwrap();
    db.pin_circle_id(&other, &status.circle_id).unwrap();
    db.formation_provider_resume(fid.clone(), f + 200).unwrap();
    let ProviderStep::Send { request } = db.formation_provider_step(fid.clone(), f + 200).unwrap() else { panic!() };
    let st = db.formation_provider_outcome(fid.clone(), request.dispatch, ProviderOutcome::Status { http_status: 201, status }, f + 200).unwrap();
    assert!(st.stopped.unwrap().contains("another local formation"));
    assert_eq!(st.circle_id, None);
}
