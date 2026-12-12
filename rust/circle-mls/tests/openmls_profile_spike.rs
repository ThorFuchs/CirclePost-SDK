//! Engine-fit spike: OpenMLS 0.9.2 against the CP-MLS-001 (circlepost-mls-v1)
//! operations the Circle SDK needs. This is engine-capability evidence only:
//! it is not CirclePost conformance, interop, or native-device qualification.

use openmls::prelude::{tls_codec::*, *};
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::OpenMlsRustCrypto;

const SUITE: Ciphersuite = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;

struct Endpoint {
    provider: OpenMlsRustCrypto,
    signer: SignatureKeyPair,
    credential: CredentialWithKey,
}

fn endpoint(member_id: [u8; 16]) -> Endpoint {
    let provider = OpenMlsRustCrypto::default();
    let signer = SignatureKeyPair::new(SUITE.signature_algorithm()).unwrap();
    signer.store(provider.storage()).unwrap();
    let credential = CredentialWithKey {
        credential: BasicCredential::new(member_id.to_vec()).into(),
        signature_key: signer.to_public_vec().into(),
    };
    Endpoint { provider, signer, credential }
}

fn create_config() -> MlsGroupCreateConfig {
    MlsGroupCreateConfig::builder()
        .ciphersuite(SUITE)
        .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
        .max_past_epochs(0)
        .sender_ratchet_configuration(SenderRatchetConfiguration::new(0, 1000))
        .use_ratchet_tree_extension(true)
        .build()
}

fn join_config() -> MlsGroupJoinConfig {
    MlsGroupJoinConfig::builder()
        .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
        .max_past_epochs(0)
        .sender_ratchet_configuration(SenderRatchetConfiguration::new(0, 1000))
        .use_ratchet_tree_extension(true)
        .build()
}

fn to_protocol(bytes: &[u8]) -> ProtocolMessage {
    MlsMessageIn::tls_deserialize_exact(bytes)
        .unwrap()
        .try_into_protocol_message()
        .unwrap()
}

/// Header of a TLS MLSMessage: version (uint16) then wire_format (uint16).
fn header(bytes: &[u8]) -> (u16, u16) {
    (
        u16::from_be_bytes([bytes[0], bytes[1]]),
        u16::from_be_bytes([bytes[2], bytes[3]]),
    )
}

struct Circle {
    members: Vec<(Endpoint, MlsGroup)>,
}

/// Formation per CP-MLS-001 §2: raw 16-byte group_id, BasicCredential = raw
/// MemberID, creator epoch 0, one Add Commit carrying all noncreator
/// KeyPackages with populated UpdatePath, Welcome with ratchet_tree.
fn form(n: usize) -> Circle {
    let circle_id = [0x42u8; 16];
    let creator = endpoint([1u8; 16]);
    let mut group = MlsGroup::new_with_group_id(
        &creator.provider,
        &creator.signer,
        &create_config(),
        GroupId::from_slice(&circle_id),
        creator.credential.clone(),
    )
    .unwrap();
    assert_eq!(group.epoch().as_u64(), 0);

    let mut peers = Vec::new();
    let mut kps = Vec::new();
    for i in 2..=n as u8 {
        let e = endpoint([i; 16]);
        let kp = KeyPackage::builder()
            .build(SUITE, &e.provider, &e.signer, e.credential.clone())
            .unwrap();
        kps.push(kp.key_package().clone());
        peers.push(e);
    }
    let bundle = group
        .commit_builder()
        .propose_adds(kps)
        .force_self_update(true)
        .load_psks(creator.provider.storage())
        .unwrap()
        .build(creator.provider.rand(), creator.provider.crypto(), &creator.signer, |_| true)
        .unwrap()
        .stage_commit(&creator.provider)
        .unwrap();
    assert!(
        group.pending_commit().unwrap().update_path_leaf_node().is_some(),
        "initial Add Commit must carry a populated UpdatePath"
    );
    let welcome_bytes = bundle.to_welcome_msg().unwrap().to_bytes().unwrap();
    assert_eq!(header(&welcome_bytes), (1, 3), "mls10 / mls_welcome");
    group.merge_pending_commit(&creator.provider).unwrap();
    assert_eq!(group.epoch().as_u64(), 1);

    let mut members = vec![(creator, group)];
    for e in peers {
        let MlsMessageBodyIn::Welcome(welcome) =
            MlsMessageIn::tls_deserialize_exact(&welcome_bytes).unwrap().extract()
        else {
            panic!("expected Welcome")
        };
        let g = StagedWelcome::new_from_welcome(&e.provider, &join_config(), welcome, None)
            .unwrap()
            .into_group(&e.provider)
            .unwrap();
        members.push((e, g));
    }
    Circle { members }
}

#[test]
fn formation_epoch1_roster_and_authenticator() {
    let c = form(3);
    let auth0 = c.members[0].1.epoch_authenticator().as_slice().to_vec();
    assert_eq!(auth0.len(), 32);
    for (i, (_, g)) in c.members.iter().enumerate() {
        assert_eq!(g.epoch().as_u64(), 1);
        assert_eq!(g.group_id().as_slice(), &[0x42u8; 16]);
        assert_eq!(g.ciphersuite(), SUITE);
        assert_eq!(g.epoch_authenticator().as_slice(), &auth0[..]);
        let ids: Vec<Vec<u8>> = g.members().map(|m| m.credential.serialized_content().to_vec()).collect();
        assert_eq!(ids, vec![vec![1u8; 16], vec![2u8; 16], vec![3u8; 16]], "member {i}");
        // GroupContext is exposed for the exact TLS serialization binding.
        assert!(!g.public_group().group_context().tls_serialize_detached().unwrap().is_empty());
    }
}

#[test]
fn readiness_exporter_is_group_common_and_does_not_consume_ratchet() {
    let mut c = form(2);
    let ctx = br#"{"memberID":"AQEBAQEBAQEBAQEBAQEBAQ"}"#;
    let a = c.members[0].1.export_secret(c.members[0].0.provider.crypto(), "CirclePost/formation/1/readiness", ctx, 32).unwrap();
    let b = c.members[1].1.export_secret(c.members[1].0.provider.crypto(), "CirclePost/formation/1/readiness", ctx, 32).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.len(), 32);
    // Regular messaging still works at generation 0 after export.
    let (ea, ga) = &mut c.members[0];
    let msg = ga.create_message(&ea.provider, &ea.signer, b"hello").unwrap().to_bytes().unwrap();
    let (eb, gb) = &mut c.members[1];
    let p = gb.process_message(&eb.provider, to_protocol(&msg)).unwrap();
    assert!(matches!(p.into_content(), ProcessedMessageContent::ApplicationMessage(_)));
}

#[test]
fn private_message_with_exact_authenticated_data() {
    let mut c = form(3);
    let aad = br#"["CirclePost/1/MLS-log","https://delivery.example","QkJCQkJCQkJCQkJCQkJCQg","AQEBAQEBAQEBAQEBAQEBAQ","m1.example","7"]"#.to_vec();
    let bytes = {
        let (e, g) = &mut c.members[0];
        g.set_aad(aad.clone());
        g.create_message(&e.provider, &e.signer, b"payload").unwrap().to_bytes().unwrap()
    };
    assert_eq!(header(&bytes), (1, 2), "mls10 / mls_private_message");
    let (e, g) = &mut c.members[1];
    let p = g.process_message(&e.provider, to_protocol(&bytes)).unwrap();
    assert_eq!(p.aad(), &aad[..]);
    match p.sender() {
        Sender::Member(idx) => {
            let m = g.member(*idx).unwrap();
            assert_eq!(m.serialized_content(), &[1u8; 16]);
        }
        _ => panic!("sender must be a member"),
    }
}

#[test]
fn staged_self_update_survives_reload_and_merges_on_own_echo() {
    let mut c = form(2);
    let gid = c.members[0].1.group_id().clone();
    let commit = {
        let (e, g) = &mut c.members[0];
        let bundle = g
            .commit_builder()
            .force_self_update(true)
            .load_psks(e.provider.storage())
            .unwrap()
            .build(e.provider.rand(), e.provider.crypto(), &e.signer, |_| true)
            .unwrap()
            .stage_commit(&e.provider)
            .unwrap();
        // Empty-proposal Commit with populated path; not merged at creation.
        let pc = g.pending_commit().unwrap();
        assert_eq!(pc.queued_proposals().count(), 0);
        assert!(pc.update_path_leaf_node().is_some());
        assert_eq!(g.epoch().as_u64(), 1);
        bundle.into_commit().to_bytes().unwrap()
    };
    assert_eq!(header(&commit), (1, 2), "Commit sent as PrivateMessage");
    // Simulated crash: reload from durable storage; staged branch persists.
    let (e0, _) = &c.members[0];
    let mut reloaded = MlsGroup::load(e0.provider.storage(), &gid).unwrap().unwrap();
    assert!(reloaded.pending_commit().is_some());
    assert_eq!(reloaded.epoch().as_u64(), 1);
    // Own echo at the next log slot -> merge the staged commit.
    reloaded.merge_pending_commit(&e0.provider).unwrap();
    assert_eq!(reloaded.epoch().as_u64(), 2);
    // Peer integrates the same Commit from the log.
    let (e1, g1) = &mut c.members[1];
    let p = g1.process_message(&e1.provider, to_protocol(&commit)).unwrap();
    let ProcessedMessageContent::StagedCommitMessage(sc) = p.into_content() else { panic!() };
    assert_eq!(sc.queued_proposals().count(), 0);
    g1.merge_staged_commit(&e1.provider, *sc).unwrap();
    assert_eq!(g1.epoch_authenticator().as_slice(), reloaded.epoch_authenticator().as_slice());
}

#[test]
fn competing_commit_loses_and_staged_branch_is_discarded() {
    let mut c = form(2);
    let make_commit = |e: &Endpoint, g: &mut MlsGroup| {
        g.commit_builder()
            .force_self_update(true)
            .load_psks(e.provider.storage())
            .unwrap()
            .build(e.provider.rand(), e.provider.crypto(), &e.signer, |_| true)
            .unwrap()
            .stage_commit(&e.provider)
            .unwrap()
            .into_commit()
            .to_bytes()
            .unwrap()
    };
    let (ea, ga) = &mut c.members[0];
    let _losing = make_commit(ea, ga);
    let (eb, gb) = &mut c.members[1];
    let winning = make_commit(eb, gb);
    // Log order: B's commit occupies the slot. A sees a peer commit while it
    // holds its own staged branch: process, discard own branch, merge peer's.
    let (ea, ga) = &mut c.members[0];
    let p = ga.process_message(&ea.provider, to_protocol(&winning)).unwrap();
    let ProcessedMessageContent::StagedCommitMessage(sc) = p.into_content() else { panic!() };
    ga.clear_pending_commit(ea.provider.storage()).unwrap();
    ga.merge_staged_commit(&ea.provider, *sc).unwrap();
    let (eb, gb) = &mut c.members[1];
    gb.merge_pending_commit(&eb.provider).unwrap();
    assert_eq!(c.members[0].1.epoch().as_u64(), 2);
    assert_eq!(
        c.members[0].1.epoch_authenticator().as_slice(),
        c.members[1].1.epoch_authenticator().as_slice()
    );
}

#[test]
fn no_previous_epoch_secrets_retained() {
    let mut c = form(2);
    // B prepares an application message in epoch 1 but it is delivered late.
    let stale = {
        let (e, g) = &mut c.members[1];
        g.create_message(&e.provider, &e.signer, b"late").unwrap().to_bytes().unwrap()
    };
    // A advances to epoch 2.
    let commit = {
        let (e, g) = &mut c.members[0];
        let b = g.self_update(&e.provider, &e.signer, Default::default()).unwrap();
        g.merge_pending_commit(&e.provider).unwrap();
        b.into_commit().to_bytes().unwrap()
    };
    let _ = commit;
    let (e, g) = &mut c.members[0];
    assert_eq!(g.epoch().as_u64(), 2);
    assert!(
        g.process_message(&e.provider, to_protocol(&stale)).is_err(),
        "max_past_epochs(0): old-epoch record must not decrypt"
    );
}
