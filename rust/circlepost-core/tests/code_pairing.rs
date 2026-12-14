//! CP-PC-001 code pairing: code syntax, channel identifier, the derivations
//! from the ISK, transcript, tags and the code-mode Q, byte-exact against
//! `CP-PC-001-vectors.json` (design vectors with synthetic CPace inputs: no
//! CPace evidence), and the carrier message shapes.

use circlepost_core::formation::code::{pair_code_commitment, transcript, Code, CodeKeys, Message};
use circlepost_core::formation::qr;
use circlepost_core::formation::util::{decode_b64url, encode_b64url};
use circlepost_core::rng::CountingRng;
use serde_json::Value;

const PC001: &str = include_str!("fixtures/formation/CP-PC-001-vectors.json");

fn vectors() -> Value {
    serde_json::from_str(PC001).unwrap()
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn code_syntax_matches_the_vectors() {
    let v = vectors();
    for case in v["codeSyntax"]["valid"].as_array().unwrap() {
        let code = Code::parse(case["input"].as_str().unwrap()).unwrap();
        assert_eq!(code.display().as_str(), case["normalized"].as_str().unwrap());
        assert_eq!(u64::from(code.nameplate), case["nameplate"].as_u64().unwrap());
        assert_eq!(code.nameplate_text(), case["nameplateText"].as_str().unwrap());
        assert_eq!(encode_b64url(code.password()), case["passwordOctets"].as_str().unwrap());
    }
    for bad in v["codeSyntax"]["invalid"].as_array().unwrap() {
        assert!(Code::parse(bad.as_str().unwrap()).is_err(), "{bad}");
    }
    let code = Code::parse(v["inputs"]["code"].as_str().unwrap()).unwrap();
    assert_eq!(code.channel_identifier(), hex(v["channelIdentifierHex"].as_str().unwrap()));
}

#[test]
fn generated_codes_round_trip_with_a_15_bit_nameplate() {
    let mut rng = CountingRng::starting_at(0xf0);
    for _ in 0..64 {
        let code = Code::generate(&mut rng);
        assert!(code.nameplate < 0x8000);
        let again = Code::parse(&code.display()).unwrap();
        assert_eq!((again.nameplate, again.password()), (code.nameplate, code.password()));
    }
}

#[test]
fn derivations_match_the_vectors() {
    let v = vectors();
    let i = &v["inputs"];
    let e = &v["expected"];
    let code = Code::parse(i["code"].as_str().unwrap()).unwrap();
    let sid: [u8; 16] = decode_b64url(i["codeSessionID"].as_str().unwrap(), 16).unwrap().try_into().unwrap();
    let isk = decode_b64url(i["isk"].as_str().unwrap(), 64).unwrap();
    let keys = CodeKeys::derive(&isk, &sid);
    let (k_i, k_v) = keys.confirmation_keys();
    assert_eq!(encode_b64url(k_i), e["kI"].as_str().unwrap());
    assert_eq!(encode_b64url(k_v), e["kV"].as_str().unwrap());
    assert_eq!(keys.sas, e["sas"].as_str().unwrap());

    let t = transcript(&code.nameplate_text(), i["codeSessionID"].as_str().unwrap(), i["ya"].as_str().unwrap(), i["yb"].as_str().unwrap()).unwrap();
    assert_eq!(t, e["t"].as_str().unwrap());
    let (_, q1) = qr::decode(i["qr1Text"].as_str().unwrap()).unwrap();
    let (_, q2) = qr::decode(i["qr2Text"].as_str().unwrap()).unwrap();
    assert_eq!(keys.tag_initiator(&t, &q1).unwrap(), e["tagI"].as_str().unwrap());
    assert_eq!(keys.tag_invitee(&t, &q1, &q2).unwrap(), e["tagV"].as_str().unwrap());
    assert_eq!(pair_code_commitment(&q1, &q2, &t).unwrap(), e["q"].as_str().unwrap());
    assert_eq!(qr::pair_commitment(&q1, &q2).unwrap(), v["qrModeQ"].as_str().unwrap());
    assert_ne!(e["q"], v["qrModeQ"]);

    assert!(keys.verify_initiator(&t, &q1, e["tagI"].as_str().unwrap()).unwrap());
    assert!(keys.verify_invitee(&t, &q1, &q2, e["tagV"].as_str().unwrap()).unwrap());
    // A different ISK (wrong password) fails both tags; T does not depend on it.
    let mut wrong = isk.clone();
    wrong[0] ^= 1;
    let other = CodeKeys::derive(&wrong, &sid);
    assert!(!other.verify_initiator(&t, &q1, e["tagI"].as_str().unwrap()).unwrap());
    assert!(!other.verify_invitee(&t, &q1, &q2, e["tagV"].as_str().unwrap()).unwrap());
    assert!(!keys.verify_initiator(&t, &q1, "not-a-tag").unwrap());
    assert!(!keys.verify_initiator(&t, &q2, e["tagI"].as_str().unwrap()).unwrap());
}

#[test]
fn carrier_messages_are_closed_and_checked() {
    let v = vectors();
    let i = &v["inputs"];
    let e = &v["expected"];
    let sid = i["codeSessionID"].as_str().unwrap().to_string();
    let messages = [
        Message::Announce { nameplate: "K7M".into(), code_session_id: sid.clone() },
        Message::One { nameplate: "K7M".into(), code_session_id: sid.clone(), yb: i["yb"].as_str().unwrap().into() },
        Message::Two {
            code_session_id: sid.clone(),
            ya: i["ya"].as_str().unwrap().into(),
            q1: i["qr1Text"].as_str().unwrap().into(),
            tag_i: e["tagI"].as_str().unwrap().into(),
        },
        Message::Three { code_session_id: sid.clone(), q2: i["qr2Text"].as_str().unwrap().into(), tag_v: e["tagV"].as_str().unwrap().into() },
    ];
    for m in &messages {
        let bytes = m.encode().unwrap();
        assert_eq!(&Message::decode(&bytes).unwrap(), m);
    }
    assert_eq!(
        String::from_utf8(messages[0].encode().unwrap()).unwrap(),
        format!(r#"{{"codeSessionID":"{sid}","nameplate":"K7M","profile":"circlepost-pair-code-v1","type":"pair-code-announce"}}"#)
    );

    let bad = [
        // unknown field
        format!(r#"{{"codeSessionID":"{sid}","extra":"x","nameplate":"K7M","profile":"circlepost-pair-code-v1","type":"pair-code-announce"}}"#),
        // wrong profile
        format!(r#"{{"codeSessionID":"{sid}","nameplate":"K7M","profile":"circlepost-pair-code-v2","type":"pair-code-announce"}}"#),
        // nameplate not canonical (lowercase, excluded letter, length)
        format!(r#"{{"codeSessionID":"{sid}","nameplate":"k7m","profile":"circlepost-pair-code-v1","type":"pair-code-announce"}}"#),
        format!(r#"{{"codeSessionID":"{sid}","nameplate":"K7U","profile":"circlepost-pair-code-v1","type":"pair-code-announce"}}"#),
        format!(r#"{{"codeSessionID":"{sid}","nameplate":"K7MM","profile":"circlepost-pair-code-v1","type":"pair-code-announce"}}"#),
        // short share
        format!(r#"{{"codeSessionID":"{sid}","nameplate":"K7M","profile":"circlepost-pair-code-v1","type":"pair-code-1","yb":"AAAA"}}"#),
        // missing field
        format!(r#"{{"codeSessionID":"{sid}","profile":"circlepost-pair-code-v1","type":"pair-code-1","yb":"{}"}}"#, i["yb"].as_str().unwrap()),
        // not JCS (member order)
        format!(r#"{{"nameplate":"K7M","codeSessionID":"{sid}","profile":"circlepost-pair-code-v1","type":"pair-code-announce"}}"#),
        // Q2 where Q1 belongs
        format!(
            r#"{{"codeSessionID":"{sid}","profile":"circlepost-pair-code-v1","q1":"{}","tagI":"{}","type":"pair-code-2","ya":"{}"}}"#,
            i["qr2Text"].as_str().unwrap(),
            e["tagI"].as_str().unwrap(),
            i["ya"].as_str().unwrap()
        ),
    ];
    for b in bad {
        assert!(Message::decode(b.as_bytes()).is_err(), "{b}");
    }
}

// ------------------------------------------------- end to end (SDK-D19)

mod e2e {
    use circlepost_core::engine::{FormationResult, MlsEngine, Result, RosterEntry};
    use circlepost_core::formation::code::MAX_FAILED_RUNS;
    use circlepost_core::formation::code_session::{CodeEntry, InitiatorOutcome, InviteeOutcome, NewCodeInvitee};
    use circlepost_core::formation::keys::FormationSigner;
    use circlepost_core::formation::pairing::{create, receive, FormationState, NewCreator, Output};
    use circlepost_core::formation::util::encode_b64url;
    use circlepost_core::formation::code::Message;
    use circlepost_core::rng::{CountingRng, OsRng, Rng};
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};

    const NOW: u64 = 1_796_040_000;

    struct NoMls;
    impl MlsEngine for NoMls {
        fn key_package(&mut self, _: u64, _: u64) -> Result<Vec<u8>> {
            unreachable!()
        }
        fn check_key_package(&mut self, _: &[u8], _: &str, _: &[u8], _: u64) -> Result<()> {
            unreachable!()
        }
        fn create_group(&mut self, _: Vec<RosterEntry>, _: Vec<Vec<u8>>, _: u64) -> Result<FormationResult> {
            unreachable!()
        }
        fn join_group(&mut self, _: Vec<RosterEntry>, _: Vec<u8>) -> Result<FormationResult> {
            unreachable!()
        }
        fn exporter(&mut self, _: &[u8]) -> Result<Vec<u8>> {
            unreachable!()
        }
    }

    fn key(label: &str) -> [u8; 32] {
        let seed: [u8; 32] = Sha256::digest(format!("code pairing test/{label}")).into();
        FormationSigner::from_seed(&seed).unwrap().public_key()
    }
    fn id(label: &str) -> String {
        encode_b64url(&Sha256::digest(format!("code pairing id/{label}"))[..16])
    }
    fn authorization(label: &str) -> Value {
        json!({"keyID": id(&format!("{label}/key")), "algorithm": "ed25519", "publicKey": encode_b64url(&key(&format!("{label}/http")))})
    }

    fn creator() -> (FormationState, String) {
        creator_with(&mut OsRng)
    }

    fn creator_with(rng: &mut dyn Rng) -> (FormationState, String) {
        let mls = key("creator/mls");
        let state = create(NewCreator {
            origin: "https://delivery.example",
            own_label: "Anna",
            other_labels: &["Petra".to_string()],
            authorization_key: authorization("creator"),
            mls_signature_key: &mls,
            formation_id: id("formation"),
            member_id: id("creator"),
            now: NOW,
        }, rng)
        .unwrap();
        let slot = state.slots.iter().find(|s| !s.own).unwrap().slot_id.clone();
        (state, slot)
    }

    fn invitee_keys(mls: &[u8; 32]) -> NewCodeInvitee<'_> {
        NewCodeInvitee { authorization_key: authorization("invitee"), mls_signature_key: mls, member_id: id("invitee"), now: NOW + 10 }
    }

    /// One admitted envelope, with in-memory replay custody.
    fn deliver(state: &mut FormationState, bytes: &[u8], now: u64) -> Output {
        let (out, _) = receive(state, bytes, now, &|_| Ok(None), &|_| Ok(false), 0, &mut NoMls, &mut OsRng).unwrap();
        out
    }

    /// SDK-D20 §1: every formation key, identifier, challenge, code and
    /// CPace scalar comes from the injected `Rng`, so the same source gives
    /// the same formation, code and sas (the HPKE ephemeral key of an
    /// envelope stays inside hpke-rs and is not compared).
    #[test]
    fn formation_randomness_comes_from_the_injected_rng() {
        fn run(seed: u8) -> (String, String, Vec<u8>, String) {
            let rng = &mut CountingRng::starting_at(seed);
            let (mut creator, slot) = creator_with(rng);
            let state = serde_json::to_string(&creator).unwrap();
            let mut offer = creator.offer_code(&slot, NOW, rng).unwrap();
            let mut entry = CodeEntry::start(&offer.code(), &offer.announce().unwrap(), rng).unwrap();
            let c2 = offer.on_c1(entry.c1(), NOW + 5, rng).unwrap().unwrap();
            let mls = key("invitee/mls");
            let InviteeOutcome::Joined { sas, .. } = entry.on_c2(&c2, invitee_keys(&mls), rng).unwrap() else {
                panic!("right code must verify")
            };
            (state, offer.code().to_string(), c2, sas)
        }
        assert_eq!(run(1), run(1));
        let (a, b) = (run(1), run(2));
        assert_ne!(a.0, b.0);
        assert_ne!(a.1, b.1);
        assert_ne!(a.2, b.2);
    }

    #[test]
    fn a_code_run_pairs_and_binds_the_slot() {
        let (mut creator, slot) = creator();
        let rng = &mut OsRng;
        let mut offer = creator.offer_code(&slot, NOW, rng).unwrap();
        let code = offer.code();

        let mut entry = CodeEntry::start(&code.to_lowercase(), &offer.announce().unwrap(), rng).unwrap();
        let c2 = offer.on_c1(entry.c1(), NOW + 5, rng).unwrap().unwrap();
        // PC-10: the same C1 gets the same C2; a different later C1 is ignored.
        assert_eq!(offer.on_c1(entry.c1(), NOW + 6, rng).unwrap().unwrap(), c2);
        let other = CodeEntry::start(&code, &offer.announce().unwrap(), rng).unwrap();
        assert!(offer.on_c1(other.c1(), NOW + 6, rng).unwrap().is_none());

        let mls = key("invitee/mls");
        let InviteeOutcome::Joined { state: mut invitee, c3, sas: invitee_sas } = entry.on_c2(&c2, invitee_keys(&mls), &mut OsRng).unwrap() else {
            panic!("right code must verify")
        };
        let InitiatorOutcome::Verified(verified) = offer.on_c3(&mut creator, &c3, NOW + 15).unwrap() else {
            panic!("tagV must verify")
        };
        assert_eq!(verified.sas, invitee_sas);
        assert_eq!(verified.sas.len(), 4);

        // The code-mode session never accepts a QR observation (PC-13).
        let q2_text = circlepost_core::formation::qr::encode(&invitee.invitee.as_ref().unwrap().q2).unwrap();
        assert!(creator.scan_response(&q2_text, NOW + 16, &mut OsRng).is_err());

        // Both sides use the code-mode Q (PC-14), so the CP-FP-001 exchange
        // runs through to the attestation.
        let challenge = creator.confirm_code(verified, NOW + 20, &mut OsRng).unwrap().outbound;
        assert_eq!(challenge.len(), 1);
        let session = creator.slots.iter().find(|s| s.slot_id == slot).unwrap().session.clone().unwrap();
        assert!(session.code);
        assert_eq!(session.q.as_deref(), Some(invitee.invitee.as_ref().unwrap().q.as_str()));

        let response = deliver(&mut invitee, &challenge[0], NOW + 21).outbound;
        let confirm = deliver(&mut creator, &response[0], NOW + 22).outbound;
        assert!(deliver(&mut invitee, &confirm[0], NOW + 23).outbound.is_empty());
        let acceptance = invitee.consent(NOW + 24, &mut OsRng).unwrap().outbound;
        let attestation = deliver(&mut creator, &acceptance[0], NOW + 25).outbound;
        deliver(&mut invitee, &attestation[0], NOW + 26);
        assert!(invitee.invitee.as_ref().unwrap().attestation.is_some());
        assert!(creator.slots.iter().find(|s| s.slot_id == slot).unwrap().binding.is_some());
    }

    #[test]
    fn a_wrong_code_fails_on_both_sides_and_stops_after_three_runs() {
        let (mut creator, slot) = creator();
        let rng = &mut OsRng;
        for run in 1..=MAX_FAILED_RUNS {
            let mut offer = creator.offer_code(&slot, NOW + u64::from(run), rng).unwrap();
            let right = offer.code();
            // Same nameplate, one password symbol changed.
            let last = if right.ends_with('0') { '1' } else { '0' };
            let wrong = format!("{}{last}", &right[..right.len() - 1]);
            let mut entry = CodeEntry::start(&wrong, &offer.announce().unwrap(), rng).unwrap();
            let c2 = offer.on_c1(entry.c1(), NOW + u64::from(run), rng).unwrap().unwrap();
            let mls = key("invitee/mls");
            // PC-11: the invitee detects it and sends no C3.
            assert!(matches!(entry.on_c2(&c2, invitee_keys(&mls), &mut OsRng).unwrap(), InviteeOutcome::WrongCode));
            assert!(entry.on_c2(&c2, invitee_keys(&mls), &mut OsRng).is_err(), "the run is over");
        }
    }

    #[test]
    fn a_bad_tag_v_consumes_the_code_and_three_stop_the_slot() {
        let (mut creator, slot) = creator();
        let rng = &mut OsRng;
        let q2 = super::vectors()["inputs"]["qr2Text"].as_str().unwrap().to_string();
        for run in 1..=MAX_FAILED_RUNS {
            let mut offer = creator.offer_code(&slot, NOW, rng).unwrap();
            let entry = CodeEntry::start(&offer.code(), &offer.announce().unwrap(), rng).unwrap();
            let c2: Value = serde_json::from_slice(&offer.on_c1(entry.c1(), NOW, rng).unwrap().unwrap()).unwrap();
            let forged = Message::Three {
                code_session_id: c2["codeSessionID"].as_str().unwrap().into(),
                q2: q2.clone(),
                tag_v: encode_b64url(&[7u8; 32]),
            }
            .encode()
            .unwrap();
            assert!(matches!(offer.on_c3(&mut creator, &forged, NOW).unwrap(), InitiatorOutcome::WrongCode { failures } if failures == run));
            assert!(offer.on_c3(&mut creator, &forged, NOW).is_err(), "the code is consumed");
        }
        assert!(creator.offer_code(&slot, NOW, rng).is_err(), "PC-5 stop");
        creator.continue_code_pairing(&slot).unwrap();
        assert!(creator.offer_code(&slot, NOW, rng).is_ok());
    }
}
