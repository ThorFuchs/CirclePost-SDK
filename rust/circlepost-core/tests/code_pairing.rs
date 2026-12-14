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
