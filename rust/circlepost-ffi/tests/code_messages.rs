//! The CP-PC-001 carrier helpers of the circlepost_ffi namespace (SDK-D20,
//! SDK-D21): a carrier routes the four code messages by these facts.

use circlepost_ffi::*;

const ORIGIN: &str = "https://delivery.example";
const NOW: u64 = 1_796_040_000;

fn auth(i: u8) -> AuthorizationPublicKey {
    let key = formation::keys::FormationSigner::from_seed(&[i + 100; 32]).unwrap().public_key().to_vec();
    AuthorizationPublicKey { key_id: profile::encode_b64url(&[i; 16]), public_key: key }
}

#[test]
fn code_messages_are_told_from_envelopes_and_routed() {
    let creator = CircleMls::open_in_memory().unwrap();
    let st = creator.formation_create(ORIGIN.into(), "Anna".into(), vec!["Ben".into()], auth(0), NOW).unwrap();
    let slot = st.slots.iter().find(|s| !s.own).unwrap().slot_id.clone();
    let offer = creator.formation_offer_code(st.formation_id, slot, NOW).unwrap();
    let code = offer.code().unwrap();

    let announce = code_message_info(offer.announce().unwrap()).unwrap();
    assert_eq!(announce.kind, CodeMessageKind::Announce);
    assert_eq!(announce.nameplate, Some(code_nameplate(code.to_lowercase()).unwrap()));

    let entry = FormationCodeEntry::new(code, offer.announce().unwrap()).unwrap();
    let c1 = code_message_info(entry.c1().unwrap()).unwrap();
    assert_eq!(c1.kind, CodeMessageKind::One);
    assert_eq!((c1.nameplate, c1.code_session_id.clone()), (announce.nameplate, announce.code_session_id));
    let c2 = code_message_info(offer.on_c1(entry.c1().unwrap(), NOW + 1).unwrap().unwrap()).unwrap();
    assert_eq!((c2.kind, c2.nameplate, c2.code_session_id), (CodeMessageKind::Two, None, c1.code_session_id));
}

#[test]
fn envelopes_and_garbage_are_not_code_messages() {
    assert!(code_message_info(b"{}".to_vec()).is_err());
    assert!(code_message_info(b"not json".to_vec()).is_err());
    assert!(code_nameplate("not a code".into()).is_err());
}
