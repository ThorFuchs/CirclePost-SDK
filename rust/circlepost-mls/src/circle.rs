//! The CP-MLS-001 facade. Every public operation runs in one IMMEDIATE SQLite
//! transaction: load the Circle row and engine snapshot, operate, then write
//! engine snapshot, cursor, outbox and events together, or roll back.

use std::collections::BTreeSet;
use std::sync::Mutex;

use openmls::prelude::{tls_codec::*, *};
use openmls_basic_credential::SignatureKeyPair;
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use sha2::{Digest, Sha256};

use circlepost_core::engine::Settled;

use crate::error::{engine, CircleMlsError, Result};
use crate::profile::*;
use crate::provider::CircleProvider;
use crate::store::{self, dec, CircleRow, OutboxRow};
use crate::types::*;

/// Durable multi-Circle MLS client state in one SQLite database.
#[derive(uniffi::Object)]
pub struct CircleMls {
    conn: Mutex<Connection>,
}

fn formation(msg: impl Into<String>) -> CircleMlsError {
    CircleMlsError::Formation(msg.into())
}

fn not_permitted(msg: impl Into<String>) -> CircleMlsError {
    CircleMlsError::NotPermitted(msg.into())
}

struct Loaded {
    row: CircleRow,
    provider: CircleProvider,
}

impl Loaded {
    fn signer(&self) -> Result<SignatureKeyPair> {
        SignatureKeyPair::read(self.provider.storage(), &self.row.signature_key, SUITE.signature_algorithm())
            .ok_or_else(|| CircleMlsError::Storage("signature key missing".into()))
    }

    fn credential(&self) -> Result<CredentialWithKey> {
        Ok(CredentialWithKey {
            credential: BasicCredential::new(identifier(&self.row.member_id)?.to_vec()).into(),
            signature_key: self.row.signature_key.clone().into(),
        })
    }

    /// The pinned provider-assigned CircleID (bound in the log AAD).
    fn pinned(&self) -> Result<&str> {
        self.row.circle_id.as_deref().ok_or_else(|| not_permitted("the provider-assigned CircleID is not pinned yet"))
    }

    fn group(&self) -> Result<MlsGroup> {
        let gid = GroupId::from_slice(&identifier(&self.row.formation_id)?);
        MlsGroup::load(self.provider.storage(), &gid)
            .map_err(engine)?
            .ok_or_else(|| CircleMlsError::Storage("group state missing".into()))
    }

    fn roster(&self) -> Result<&Vec<RosterEntry>> {
        self.row.roster.as_ref().ok_or_else(|| CircleMlsError::Storage("roster missing".into()))
    }

    fn persist(&mut self, tx: &Transaction) -> Result<()> {
        self.row.engine = self.provider.snapshot();
        store::save(tx, &self.row)
    }
}

/// Exact (identity, signature key) set of the group's leaves.
fn leaf_set(group: &MlsGroup) -> Result<BTreeSet<(Vec<u8>, Vec<u8>)>> {
    group
        .members()
        .map(|m| {
            let basic = BasicCredential::try_from(m.credential.clone()).map_err(|_| formation("non-basic credential"))?;
            Ok((basic.identity().to_vec(), m.signature_key.clone()))
        })
        .collect()
}

fn roster_set(roster: &[RosterEntry]) -> Result<BTreeSet<(Vec<u8>, Vec<u8>)>> {
    roster.iter().map(|e| Ok((identifier(&e.member_id)?.to_vec(), e.signature_key.clone()))).collect()
}

fn check_roster(roster: &[RosterEntry], self_id: &str, self_key: &[u8]) -> Result<()> {
    if !(2..=8).contains(&roster.len()) {
        return Err(CircleMlsError::InvalidInput("roster must have 2..8 members".into()));
    }
    let mut ids = BTreeSet::new();
    let mut keys = BTreeSet::new();
    for e in roster {
        identifier(&e.member_id)?;
        if e.signature_key.len() != 32 {
            return Err(CircleMlsError::InvalidInput("signature key must be 32 octets".into()));
        }
        if !ids.insert(e.member_id.clone()) || !keys.insert(e.signature_key.clone()) {
            return Err(CircleMlsError::InvalidInput("duplicate roster member or key".into()));
        }
    }
    if !roster.iter().any(|e| e.member_id == self_id && e.signature_key == self_key) {
        return Err(CircleMlsError::InvalidInput("roster does not contain this endpoint's bound key".into()));
    }
    Ok(())
}

/// Formation postconditions (CP-MLS-001 §2): epoch 1, group_id, suite,
/// exact pinned roster, empty GroupContext extensions.
fn verify_formed(group: &MlsGroup, row: &CircleRow, roster: &[RosterEntry]) -> Result<FormationResult> {
    if group.group_id().as_slice() != identifier(&row.formation_id)? {
        return Err(formation("group_id differs from FormationID"));
    }
    if group.epoch().as_u64() != 1 {
        return Err(formation("formation must end at epoch 1"));
    }
    if group.ciphersuite() != SUITE {
        return Err(formation("ciphersuite"));
    }
    if leaf_set(group)? != roster_set(roster)? || group.members().count() != roster.len() {
        return Err(formation("group leaves differ from the pinned roster"));
    }
    let context = group.public_group().group_context();
    if context.extensions().iter().count() != 0 {
        return Err(formation("initial GroupContext extensions must be empty"));
    }
    Ok(FormationResult {
        welcome: None,
        epoch: 1,
        epoch_authenticator: group.epoch_authenticator().as_slice().to_vec(),
        group_context: context.tls_serialize_detached().map_err(engine)?,
    })
}

/// A fresh MLS signature key pair in a new engine snapshot: (public key, snapshot).
pub(crate) fn new_mls_identity() -> Result<(Vec<u8>, Vec<u8>)> {
    let provider = CircleProvider::new();
    let signer = SignatureKeyPair::new(SUITE.signature_algorithm()).map_err(engine)?;
    signer.store(provider.storage()).map_err(engine)?;
    Ok((signer.to_public_vec(), provider.snapshot()))
}

/// Inserts a Circle membership in the Forming phase with the given identity.
pub(crate) fn insert_forming(tx: &Transaction, formation_id: &str, member_id: &str, origin: &str, key: &[u8], engine: Vec<u8>) -> Result<()> {
    check_origin(origin)?;
    store::insert(
        tx,
        &CircleRow {
            formation_id: formation_id.into(),
            circle_id: None,
            member_id: member_id.into(),
            origin: origin.into(),
            signature_key: key.to_vec(),
            phase: Phase::Forming,
            roster: None,
            engine,
            cursor: 0,
            epoch: 0,
            final_head: None,
            blocked: None,
            key_package_issued: false,
            lane_records: 0,
            lane_unechoed: 0,
        },
    )
}

fn sha256(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}

impl CircleMls {
    pub(crate) fn with_tx<T>(&self, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut conn = self.conn.lock().map_err(|_| CircleMlsError::Storage("lock poisoned".into()))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    fn load(tx: &Transaction, formation_id: &str) -> Result<Loaded> {
        let row = store::load(tx, formation_id)?;
        if row.phase == Phase::Erased {
            return Err(not_permitted("operational state erased"));
        }
        let provider = CircleProvider::from_snapshot(&row.engine)?;
        Ok(Loaded { row, provider })
    }

    fn check_can_prepare(l: &Loaded, tx: &Transaction, at_head: u64, message_id: &str) -> Result<()> {
        if l.row.phase != Phase::Active {
            return Err(not_permitted("sending requires an active, unclosed Circle"));
        }
        if store::formation_awaiting_activation(tx, &l.row.formation_id)? {
            return Err(not_permitted("formation not yet activated: no application records before CirclePost activation"));
        }
        if let Some(b) = &l.row.blocked {
            return Err(not_permitted(format!("blocked: {b}")));
        }
        if store::leave_intended(tx, &l.row.formation_id)? {
            return Err(not_permitted("leave in progress: sends are suspended"));
        }
        if store::load_outbox(tx, &l.row.formation_id)?.is_some() {
            return Err(not_permitted("one unresolved attempt per Circle"));
        }
        if l.row.cursor != at_head {
            return Err(not_permitted("reconcile to the current head before preparing"));
        }
        if at_head >= MAX_SEQUENCE {
            return Err(not_permitted("no assignable sequence left"));
        }
        check_message_id(message_id)?;
        if store::load_attempt(tx, &l.row.formation_id, message_id)?.is_some() {
            return Err(CircleMlsError::InvalidInput("MessageID already used".into()));
        }
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    fn integrate(
        tx: &Transaction,
        l: &mut Loaded,
        entry: &LogEntry,
        slot: Option<OutboxRow>,
    ) -> Result<std::result::Result<ReceiveOutcome, (BlockReason, String)>> {
        use BlockReason::*;
        let block = |r: BlockReason, d: &str| Ok(Err((r, d.to_string())));
        let formation_id = l.row.formation_id.clone();
        let circle_id = l.pinned()?.to_string();

        if entry.payload.is_empty()
            || entry.payload.len() > MAX_RECORD_BYTES
            || mls_header(&entry.payload) != Some((MLS10, WIRE_PRIVATE_MESSAGE))
        {
            return block(BadFraming, "not one mls10 PrivateMessage");
        }

        // Own sender: only the exact durable attempt at this slot is an echo.
        if entry.sender_member_id == l.row.member_id {
            let Some(o) = slot.filter(|o| o.record.message_id == entry.message_id && o.record.bytes == entry.payload) else {
                return block(UnwitnessedOwnRecord, "own-attributed record without a matching attempt");
            };
            let digest = sha256(&entry.payload);
            if let Some((s, d)) = &o.receipt {
                if *s != entry.sequence || *d != digest {
                    return block(ReceiptConflict, "receipt differs from the own echo");
                }
            }
            if o.record.kind == RecordKind::SelfUpdate {
                let mut group = l.group()?;
                if group.pending_commit().is_none() {
                    return block(InvalidRecord, "staged own Commit missing");
                }
                group.merge_pending_commit(&l.provider).map_err(engine)?;
                if leaf_set(&group)? != roster_set(l.roster()?)? {
                    return block(PolicyViolation, "own Commit changed the roster");
                }
                l.row.epoch = group.epoch().as_u64();
                l.row.lane_records = 0;
            }
            l.row.lane_unechoed = 0;
            l.row.cursor = entry.sequence;
            store::delete_outbox(tx, &formation_id)?;
            store::record_attempt(tx, &formation_id, &entry.message_id, "accepted", entry.sequence, &digest)?;
            store::insert_event(
                tx,
                &formation_id,
                &CircleEvent {
                    sequence: entry.sequence,
                    kind: EventKind::OwnEcho,
                    sender_member_id: Some(entry.sender_member_id.clone()),
                    message_id: Some(entry.message_id.clone()),
                    plaintext: None,
                    intent_ref: o.record.intent_ref.clone(),
                    epoch: l.row.epoch,
                },
            )?;
            l.persist(tx)?;
            return Ok(Ok(ReceiveOutcome::OwnEcho { message_id: o.record.message_id, kind: o.record.kind, epoch: l.row.epoch }));
        }

        // A receipt for our attempt at this slot contradicts a peer record here.
        if slot.as_ref().is_some_and(|o| o.receipt.is_some()) {
            return block(ReceiptConflict, "known receipt for this slot names our record");
        }

        let Ok(msg) = MlsMessageIn::tls_deserialize_exact(entry.payload.as_slice()) else {
            return block(BadFraming, "MLSMessage does not parse exactly");
        };
        let Ok(protocol) = msg.try_into_protocol_message() else {
            return block(BadFraming, "not a protocol message");
        };
        let mut group = l.group()?;
        let current = group.epoch().as_u64();
        let epoch = protocol.epoch().as_u64();
        if epoch < current {
            return block(StaleEpoch, "record of an earlier epoch");
        }
        if epoch > current {
            return block(FutureEpoch, "record of a later epoch");
        }
        let processed = match group.process_message(&l.provider, protocol) {
            Ok(p) => p,
            Err(e) => return block(InvalidRecord, &format!("{e:?}")),
        };

        // Verified MLS sender must be the log sender with its pinned key.
        let Sender::Member(index) = processed.sender() else {
            return block(SenderMismatch, "sender is not a member");
        };
        let Some(member) = group.members().find(|m| m.index == *index) else {
            return block(SenderMismatch, "unknown leaf");
        };
        let identity = BasicCredential::try_from(member.credential.clone()).map(|b| b.identity().to_vec()).ok();
        let pinned = l.roster()?.iter().find(|e| e.member_id == entry.sender_member_id).cloned();
        match (identity, pinned) {
            (Some(id), Some(p)) if id == identifier(&entry.sender_member_id)? && member.signature_key == p.signature_key => {}
            _ => return block(SenderMismatch, "MLS sender differs from log sender or pinned key"),
        }

        let expected = log_aad(&l.row.origin, &circle_id, &entry.sender_member_id, &entry.message_id, entry.sequence - 1)?;
        if processed.aad() != expected.as_slice() {
            return block(AadMismatch, "authenticated_data differs from the expected binding");
        }

        let mut events = Vec::new();
        let outcome = match processed.into_content() {
            ProcessedMessageContent::ApplicationMessage(app) => {
                let plaintext = app.into_bytes();
                events.push(CircleEvent {
                    sequence: entry.sequence,
                    kind: EventKind::Application,
                    sender_member_id: Some(entry.sender_member_id.clone()),
                    message_id: Some(entry.message_id.clone()),
                    plaintext: Some(plaintext.clone()),
                    intent_ref: None,
                    epoch: current,
                });
                if slot.as_ref().is_some_and(|o| o.record.kind == RecordKind::SelfUpdate) {
                    group.clear_pending_commit(l.provider.storage()).map_err(engine)?;
                }
                ReceiveOutcome::Application {
                    sender_member_id: entry.sender_member_id.clone(),
                    plaintext,
                    not_accepted_message_id: slot.as_ref().map(|o| o.record.message_id.clone()),
                }
            }
            ProcessedMessageContent::StagedCommitMessage(staged) => {
                if staged.queued_proposals().count() != 0 || staged.update_path_leaf_node().is_none() {
                    return block(PolicyViolation, "Commit is not an empty-proposal self-update with a path");
                }
                if group.pending_commit().is_some() {
                    group.clear_pending_commit(l.provider.storage()).map_err(engine)?;
                }
                group.merge_staged_commit(&l.provider, *staged).map_err(engine)?;
                let next = group.epoch().as_u64();
                if next != current + 1 || leaf_set(&group)? != roster_set(l.roster()?)? {
                    return block(PolicyViolation, "Commit changed the roster or epoch unexpectedly");
                }
                l.row.epoch = next;
                l.row.lane_records = 0;
                l.row.lane_unechoed = 0;
                events.push(CircleEvent {
                    sequence: entry.sequence,
                    kind: EventKind::PeerCommit,
                    sender_member_id: Some(entry.sender_member_id.clone()),
                    message_id: Some(entry.message_id.clone()),
                    plaintext: None,
                    intent_ref: None,
                    epoch: next,
                });
                ReceiveOutcome::PeerCommit {
                    sender_member_id: entry.sender_member_id.clone(),
                    epoch: next,
                    not_accepted_message_id: slot.as_ref().map(|o| o.record.message_id.clone()),
                }
            }
            _ => return block(PolicyViolation, "content type not admitted"),
        };

        // A verified peer record at our attempt's slot proves nonacceptance.
        if let Some(o) = &slot {
            store::delete_outbox(tx, &formation_id)?;
            store::record_attempt(tx, &formation_id, &o.record.message_id, "not_accepted", entry.sequence, &sha256(&o.record.bytes))?;
            events.insert(
                0,
                CircleEvent {
                    sequence: entry.sequence,
                    kind: EventKind::AttemptNotAccepted,
                    sender_member_id: None,
                    message_id: Some(o.record.message_id.clone()),
                    plaintext: None,
                    intent_ref: if o.record.cancelled { None } else { o.record.intent_ref.clone() },
                    epoch: l.row.epoch,
                },
            );
        }
        for e in &events {
            store::insert_event(tx, &formation_id, e)?;
        }
        l.row.cursor = entry.sequence;
        l.persist(tx)?;
        Ok(Ok(outcome))
    }

    pub(crate) fn create_key_package_tx(tx: &Transaction, formation_id: &str, not_before: u64, not_after: u64) -> Result<Vec<u8>> {
        if not_after <= not_before || not_after - not_before > MAX_KEY_PACKAGE_LIFETIME {
            return Err(CircleMlsError::InvalidInput("KeyPackage lifetime must be 1..86400 seconds".into()));
        }
        let mut l = Self::load(tx, formation_id)?;
        if l.row.phase != Phase::Forming || l.row.key_package_issued {
            return Err(not_permitted("one KeyPackage per attempt, before formation"));
        }
        let bundle = KeyPackage::builder()
            .key_package_lifetime(Lifetime::init(not_before, not_after))
            .build(SUITE, &l.provider, &l.signer()?, l.credential()?)
            .map_err(engine)?;
        let bytes = MlsMessageOut::from(bundle.key_package().clone()).to_bytes().map_err(engine)?;
        l.row.key_package_issued = true;
        l.persist(tx)?;
        Ok(bytes)
    }

    /// Framing, signature, suite, last-resort and lifetime checks of one
    /// complete KeyPackage MLSMessage; returns it with its MemberID.
    fn admit_key_package(l: &Loaded, bytes: &[u8], max_not_after: Option<u64>) -> Result<(KeyPackage, String)> {
        if mls_header(bytes) != Some((MLS10, WIRE_KEY_PACKAGE)) {
            return Err(formation("not an mls10 mls_key_package"));
        }
        let msg = MlsMessageIn::tls_deserialize_exact(bytes).map_err(|_| formation("KeyPackage framing"))?;
        let MlsMessageBodyIn::KeyPackage(kp_in) = msg.extract() else {
            return Err(formation("not a KeyPackage"));
        };
        let kp = kp_in
            .validate(l.provider.crypto(), ProtocolVersion::Mls10)
            .map_err(|e| formation(format!("KeyPackage invalid: {e:?}")))?;
        if kp.ciphersuite() != SUITE {
            return Err(formation("KeyPackage ciphersuite"));
        }
        if kp.last_resort() {
            return Err(formation("last-resort KeyPackage"));
        }
        let life = kp.life_time();
        if life.not_after().saturating_sub(life.not_before()) > MAX_KEY_PACKAGE_LIFETIME {
            return Err(formation("KeyPackage lifetime exceeds 86400 seconds"));
        }
        if max_not_after.is_some_and(|limit| life.not_after() > limit) {
            return Err(formation("KeyPackage lifetime ends after the finalization deadline"));
        }
        let basic = BasicCredential::try_from(kp.leaf_node().credential().clone()).map_err(|_| formation("KeyPackage credential is not basic"))?;
        let member = encode_b64url(basic.identity());
        Ok((kp, member))
    }

    /// Creator, at offer admission: the KeyPackage is admissible, ends by
    /// `max_not_after` and belongs to exactly `member_id` with the bound MLS
    /// signature key.
    pub(crate) fn check_key_package_tx(tx: &Transaction, formation_id: &str, bytes: &[u8], member_id: &str, signature_key: &[u8], max_not_after: u64) -> Result<()> {
        let l = Self::load(tx, formation_id)?;
        let (kp, member) = Self::admit_key_package(&l, bytes, Some(max_not_after))?;
        if member != member_id || kp.leaf_node().signature_key().as_slice() != signature_key {
            return Err(formation("KeyPackage is not the offering member's bound identity"));
        }
        Ok(())
    }

    pub(crate) fn create_group_tx(tx: &Transaction, formation_id: &str, roster: Vec<RosterEntry>, key_packages: Vec<Vec<u8>>, max_not_after: Option<u64>) -> Result<FormationResult> {
        let mut l = Self::load(tx, formation_id)?;
        if l.row.phase != Phase::Forming || l.row.key_package_issued {
            return Err(not_permitted("creator formation requires a fresh attempt"));
        }
        check_roster(&roster, &l.row.member_id, &l.row.signature_key)?;
        if key_packages.len() != roster.len() - 1 {
            return Err(formation("exactly one KeyPackage per noncreator"));
        }
        let mut covered = BTreeSet::new();
        let mut kps = Vec::new();
        for bytes in &key_packages {
            let (kp, member) = Self::admit_key_package(&l, bytes, max_not_after)?;
            let entry = roster
                .iter()
                .find(|e| e.member_id == member && e.member_id != l.row.member_id)
                .ok_or_else(|| formation("KeyPackage identity is not a noncreator roster member"))?;
            if kp.leaf_node().signature_key().as_slice() != entry.signature_key.as_slice() {
                return Err(formation("KeyPackage signature key differs from the bound key"));
            }
            if !covered.insert(member) {
                return Err(formation("two KeyPackages for one member"));
            }
            kps.push(kp);
        }

        let signer = l.signer()?;
        let mut group = MlsGroup::new_with_group_id(
            &l.provider,
            &signer,
            &create_config(),
            GroupId::from_slice(&identifier(formation_id)?),
            l.credential()?,
        )
        .map_err(engine)?;
        if group.epoch().as_u64() != 0 {
            return Err(formation("creator must start at epoch 0"));
        }
        let bundle = group
            .commit_builder()
            .propose_adds(kps)
            .force_self_update(true)
            .load_psks(l.provider.storage())
            .map_err(engine)?
            .build(l.provider.rand(), l.provider.crypto(), &signer, |_| true)
            .map_err(engine)?
            .stage_commit(&l.provider)
            .map_err(engine)?;
        if group.pending_commit().and_then(|c| c.update_path_leaf_node()).is_none() {
            return Err(formation("initial Add Commit lacks an UpdatePath"));
        }
        let welcome = bundle
            .to_welcome_msg()
            .ok_or_else(|| formation("no Welcome"))?
            .to_bytes()
            .map_err(engine)?;
        group.merge_pending_commit(&l.provider).map_err(engine)?;
        let mut result = verify_formed(&group, &l.row, &roster)?;
        result.welcome = Some(welcome);
        l.row.phase = Phase::Active;
        l.row.roster = Some(roster);
        l.row.epoch = 1;
        l.persist(tx)?;
        Ok(result)
    }

    pub(crate) fn join_group_tx(tx: &Transaction, formation_id: &str, roster: Vec<RosterEntry>, welcome: Vec<u8>) -> Result<FormationResult> {
        let mut l = Self::load(tx, formation_id)?;
        if l.row.phase != Phase::Forming || !l.row.key_package_issued {
            return Err(not_permitted("join requires this attempt's KeyPackage"));
        }
        check_roster(&roster, &l.row.member_id, &l.row.signature_key)?;
        if mls_header(&welcome) != Some((MLS10, WIRE_WELCOME)) {
            return Err(formation("not an mls10 mls_welcome"));
        }
        let msg = MlsMessageIn::tls_deserialize_exact(welcome.as_slice()).map_err(|_| formation("Welcome framing"))?;
        let MlsMessageBodyIn::Welcome(w) = msg.extract() else {
            return Err(formation("not a Welcome"));
        };
        let group = StagedWelcome::new_from_welcome(&l.provider, &join_config(), w, None)
            .map_err(|e| formation(format!("Welcome rejected: {e:?}")))?
            .into_group(&l.provider)
            .map_err(engine)?;
        let result = verify_formed(&group, &l.row, &roster)?;
        l.row.phase = Phase::Active;
        l.row.roster = Some(roster);
        l.row.epoch = 1;
        l.persist(tx)?;
        Ok(result)
    }

    /// Custody discard of an unfinished formation's MLS state (§5.5): the
    /// engine state and any outbox entry go, the row stays as Erased so the
    /// FormationID is never reused locally.
    pub(crate) fn abandon_tx(tx: &Transaction, formation_id: &str) -> Result<()> {
        if !store::circle_exists(tx, formation_id)? {
            return Ok(());
        }
        let mut row = store::load(tx, formation_id)?;
        if row.phase == Phase::Erased {
            return Ok(());
        }
        row.engine = Vec::new();
        row.phase = Phase::Erased;
        store::delete_outbox(tx, formation_id)?;
        store::save(tx, &row)
    }

    pub(crate) fn pin_circle_id_tx(tx: &Transaction, formation_id: &str, circle_id: &str) -> Result<()> {
        let row = store::load(tx, formation_id)?;
        match row.circle_id.as_deref() {
            Some(pinned) if pinned == circle_id => Ok(()),
            Some(_) => store::block(tx, formation_id, "circle_conflict: provider reported a different CircleID for this formation"),
            None => {
                if store::formation_for_circle(tx, circle_id)?.is_some() {
                    return Err(not_permitted("CircleID already pinned by another local membership"));
                }
                store::pin_circle(tx, formation_id, circle_id)
            }
        }
    }

    pub(crate) fn readiness_exporter_tx(tx: &Transaction, formation_id: &str, context: Vec<u8>) -> Result<Vec<u8>> {
        let l = Self::load(tx, formation_id)?;
        if l.row.phase != Phase::Active {
            return Err(not_permitted("readiness requires a formed group"));
        }
        l.group()?.export_secret(l.provider.crypto(), READINESS_LABEL, &context, 32).map_err(engine)
    }
}

impl CircleMls {
    /// Settles the pending attempt as not accepted on closed-admission-window
    /// evidence (CP-MLS-001 §9). The caller, the core session, has seen
    /// `410 circlepost.message_id_expired` for the exact retry and then an
    /// active head equal to `at_head`. Disposition, staged branch, outbox and
    /// event change in one transaction; burned generations stay burned.
    /// Returns `false` and changes nothing when a receipt is known or the
    /// cursor is not at `at_head`.
    ///
    /// The event carries the sequence of the cursor (no log entry belongs to
    /// it), so acknowledging it never covers a record still to come.
    pub fn release_expired(&self, circle_id: &str, message_id: &str) -> Result<bool> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            let mut l = Self::load(tx, &fid)?;
            if l.row.phase != Phase::Active {
                return Err(not_permitted("releasing an attempt requires an active, unclosed Circle"));
            }
            if let Some(b) = &l.row.blocked {
                return Err(not_permitted(format!("blocked: {b}")));
            }
            let Some(o) = store::load_outbox(tx, &fid)?.filter(|o| o.record.message_id == message_id) else {
                return Err(not_permitted("no such pending record"));
            };
            if o.receipt.is_some() || l.row.cursor != o.record.at_head {
                return Ok(false);
            }
            if o.record.kind == RecordKind::SelfUpdate {
                l.group()?.clear_pending_commit(l.provider.storage()).map_err(engine)?;
            }
            store::delete_outbox(tx, &fid)?;
            store::record_attempt(tx, &fid, message_id, "not_accepted", o.record.at_head + 1, &sha256(&o.record.bytes))?;
            store::insert_event(
                tx,
                &fid,
                &CircleEvent {
                    sequence: l.row.cursor,
                    kind: EventKind::AttemptNotAccepted,
                    sender_member_id: None,
                    message_id: Some(message_id.into()),
                    plaintext: None,
                    intent_ref: if o.record.cancelled { None } else { o.record.intent_ref },
                    epoch: l.row.epoch,
                },
            )?;
            l.persist(tx)?;
            Ok(true)
        })
    }

    /// The durable disposition of a prepared record; `None` while unresolved.
    pub fn settled(&self, circle_id: &str, message_id: &str) -> Result<Option<Settled>> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            settled(tx, &fid, message_id)
        })
    }
}

fn settled(tx: &Transaction, formation_id: &str, message_id: &str) -> Result<Option<Settled>> {
    Ok(match store::load_attempt(tx, formation_id, message_id)? {
        Some((d, sequence, _)) if d == "accepted" => Some(Settled::Accepted { sequence }),
        Some(_) => Some(Settled::NotAccepted),
        None => None,
    })
}

#[uniffi::export]
impl CircleMls {
    /// Opens (or creates) the database at `path`.
    #[uniffi::constructor]
    pub fn open(path: &str) -> Result<Self> {
        let conn = Connection::open(path)?;
        store::open(&conn)?;
        Ok(CircleMls { conn: Mutex::new(conn) })
    }

    #[uniffi::constructor]
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        store::open(&conn)?;
        Ok(CircleMls { conn: Mutex::new(conn) })
    }

    // MARK: Formation (CP-MLS-001 §2, CP-FP-001)

    /// Starts this endpoint's membership of a Circle attempt: generates a fresh
    /// MLS signature key pair, never reused across Circles or attempts.
    /// Returns the raw 32-octet signature public key to bind in formation.
    pub fn begin_formation(&self, formation_id: &str, member_id: &str, origin: &str) -> Result<Vec<u8>> {
        identifier(formation_id)?;
        identifier(member_id)?;
        check_origin(origin)?;
        self.with_tx(|tx| {
            let (key, engine) = new_mls_identity()?;
            insert_forming(tx, formation_id, member_id, origin, &key, engine)?;
            Ok(key)
        })
    }

    /// Noncreator: the single fresh, non-last-resort KeyPackage of this
    /// attempt, as a complete TLS MLSMessage (mls_key_package). The lifetime
    /// is exactly `not_before..not_after` (UTC seconds, at most 86400).
    pub fn create_key_package(&self, formation_id: &str, not_before: u64, not_after: u64) -> Result<Vec<u8>> {
        self.with_tx(|tx| Self::create_key_package_tx(tx, formation_id, not_before, not_after))
    }

    /// Creator: verifies every noncreator KeyPackage against the pinned
    /// roster, creates epoch 0 and the single Add Commit with populated
    /// UpdatePath, merges to epoch 1 and returns the Welcome.
    pub fn create_group(&self, formation_id: &str, roster: Vec<RosterEntry>, key_packages: Vec<Vec<u8>>) -> Result<FormationResult> {
        self.with_tx(|tx| Self::create_group_tx(tx, formation_id, roster, key_packages, None))
    }

    /// Noncreator: consumes the Welcome with embedded ratchet_tree and verifies
    /// epoch 1 against the locally pinned roster. One-use: the KeyPackage
    /// private material is consumed by the engine.
    pub fn join_group(&self, formation_id: &str, roster: Vec<RosterEntry>, welcome: Vec<u8>) -> Result<FormationResult> {
        self.with_tx(|tx| Self::join_group_tx(tx, formation_id, roster, welcome))
    }

    /// Purpose-bound readiness exporter (CP-FP-001 §5.4.1). Does not consume
    /// message generations and changes no durable state.
    pub fn readiness_exporter(&self, formation_id: &str, context: Vec<u8>) -> Result<Vec<u8>> {
        self.with_tx(|tx| Self::readiness_exporter_tx(tx, formation_id, context))
    }

    /// Pins the provider-assigned CircleID of this membership, taken from the
    /// first validated CircleStatus for its FormationID (CP-FP-001 §6.4).
    /// From here on the membership is addressed by that CircleID and every
    /// log record binds it in its authenticated_data (CP-MLS-001 §3).
    /// Repeating the same CircleID is a no-op. A different CircleID for an
    /// already pinned membership is a sticky safety conflict: the Circle is
    /// blocked and stays pinned to the first value. A CircleID already pinned
    /// by another local membership is refused and changes nothing.
    ///
    /// Callers of [`Self::formation_delivery_outcome`] never need this: the
    /// formation state machine pins the CircleID itself.
    pub fn pin_circle_id(&self, formation_id: &str, circle_id: &str) -> Result<()> {
        identifier(circle_id)?;
        self.with_tx(|tx| Self::pin_circle_id_tx(tx, formation_id, circle_id))
    }

    // MARK: Sending (CP-MLS-001 §3, §4, §6, §9)

    /// Prepares one application record for exactly `at_head`. The bytes,
    /// burned generation and outbox entry are durable before this returns;
    /// transmit them unchanged (with a fresh HTTP proof per try).
    pub fn prepare_application(
        &self,
        circle_id: &str,
        at_head: u64,
        message_id: &str,
        plaintext: Vec<u8>,
        intent_ref: Option<String>,
    ) -> Result<PreparedRecord> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            let mut l = Self::load(tx, &fid)?;
            Self::check_can_prepare(&l, tx, at_head, message_id)?;
            if l.row.lane_records >= MAX_RECORDS_PER_LANE || l.row.lane_unechoed >= MAX_FORWARD_STEPS {
                return Err(not_permitted("sending lane exhausted; a self-update is required"));
            }
            let aad = log_aad(&l.row.origin, circle_id, &l.row.member_id, message_id, at_head)?;
            let mut group = l.group()?;
            group.set_aad(aad);
            let bytes = group
                .create_message(&l.provider, &l.signer()?, &plaintext)
                .map_err(engine)?
                .to_bytes()
                .map_err(engine)?;
            if bytes.len() > MAX_RECORD_BYTES {
                // Nothing was exposed; the transaction rolls back the generation.
                return Err(CircleMlsError::InvalidInput("record exceeds 65536 octets".into()));
            }
            debug_assert_eq!(mls_header(&bytes), Some((MLS10, WIRE_PRIVATE_MESSAGE)));
            let record = PreparedRecord {
                message_id: message_id.into(),
                at_head,
                kind: RecordKind::Application,
                bytes,
                intent_ref,
                cancelled: false,
            };
            l.row.lane_records += 1;
            l.row.lane_unechoed += 1;
            store::insert_outbox(tx, &fid, &record, l.row.epoch)?;
            l.persist(tx)?;
            Ok(record)
        })
    }

    /// Prepares an empty-proposal self-update Commit with a fresh UpdatePath.
    /// The Commit stays staged until its exact own echo is next in the log.
    pub fn prepare_self_update(&self, circle_id: &str, at_head: u64, message_id: &str) -> Result<PreparedRecord> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            let mut l = Self::load(tx, &fid)?;
            Self::check_can_prepare(&l, tx, at_head, message_id)?;
            let aad = log_aad(&l.row.origin, circle_id, &l.row.member_id, message_id, at_head)?;
            let signer = l.signer()?;
            let mut group = l.group()?;
            group.set_aad(aad);
            let bundle = group
                .commit_builder()
                .force_self_update(true)
                .load_psks(l.provider.storage())
                .map_err(engine)?
                .build(l.provider.rand(), l.provider.crypto(), &signer, |_| true)
                .map_err(engine)?
                .stage_commit(&l.provider)
                .map_err(engine)?;
            let pending = group.pending_commit().ok_or_else(|| engine("no staged commit"))?;
            if pending.queued_proposals().count() != 0 || pending.update_path_leaf_node().is_none() {
                return Err(engine("self-update must be an empty-proposal Commit with a path"));
            }
            let bytes = bundle.into_commit().to_bytes().map_err(engine)?;
            if bytes.len() > MAX_RECORD_BYTES || mls_header(&bytes) != Some((MLS10, WIRE_PRIVATE_MESSAGE)) {
                return Err(engine("Commit is not a bounded PrivateMessage"));
            }
            let record = PreparedRecord {
                message_id: message_id.into(),
                at_head,
                kind: RecordKind::SelfUpdate,
                bytes,
                intent_ref: None,
                cancelled: false,
            };
            store::insert_outbox(tx, &fid, &record, l.row.epoch)?;
            l.persist(tx)?;
            Ok(record)
        })
    }

    /// The unresolved prepared record, if any.
    pub fn pending_record(&self, circle_id: &str) -> Result<Option<PreparedRecord>> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            store::load(tx, &fid)?;
            Ok(store::load_outbox(tx, &fid)?.map(|o| o.record))
        })
    }

    /// User cancellation: the record is never transmitted again but stays
    /// pending until the log resolves it.
    pub fn cancel_pending(&self, circle_id: &str) -> Result<()> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            store::load(tx, &fid)?;
            let n = tx.execute("UPDATE outbox SET cancelled = 1 WHERE formation_id = ?1", params![&fid])?;
            if n == 0 {
                return Err(not_permitted("no pending record"));
            }
            Ok(())
        })
    }

    /// Records a verified AppendReceipt. A receipt that contradicts the
    /// pending record or an earlier resolution blocks the Circle.
    pub fn record_receipt(&self, circle_id: &str, message_id: &str, sequence: u64, digest: Vec<u8>) -> Result<()> {
        if digest.len() != 32 {
            return Err(CircleMlsError::InvalidInput("digest must be 32 octets".into()));
        }
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            store::load(tx, &fid)?;
            if let Some(o) = store::load_outbox(tx, &fid)?.filter(|o| o.record.message_id == message_id) {
                if sequence != o.record.at_head + 1 || digest != sha256(&o.record.bytes) {
                    store::block(tx, &fid, "receipt_conflict: receipt contradicts the prepared record")?;
                    return Ok(());
                }
                tx.execute(
                    "UPDATE outbox SET receipt_sequence = ?2, receipt_digest = ?3 WHERE formation_id = ?1",
                    params![&fid, dec(sequence), digest],
                )?;
                return Ok(());
            }
            match store::load_attempt(tx, &fid, message_id)? {
                Some((d, s, g)) if d == "accepted" && s == sequence && g == digest => Ok(()),
                Some(_) => {
                    store::block(tx, &fid, "receipt_conflict: late receipt contradicts a resolved attempt")?;
                    Ok(())
                }
                None => Err(CircleMlsError::InvalidInput("receipt for an unknown MessageID".into())),
            }
        })
    }

    // MARK: Receiving (CP-MLS-001 §5)

    /// Processes the next contiguous log entry (`cursor + 1`). On success the
    /// engine state, cursor, outbox resolution and app events commit together.
    pub fn receive(&self, circle_id: &str, entry: LogEntry) -> Result<ReceiveOutcome> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            let mut l = Self::load(tx, &fid)?;
            match l.row.phase {
                Phase::Active | Phase::Closed => {}
                _ => return Err(not_permitted("receiving requires a formed group")),
            }
            if let Some(b) = &l.row.blocked {
                return Err(not_permitted(format!("blocked: {b}")));
            }
            if entry.sequence == 0 || entry.sequence != l.row.cursor.wrapping_add(1) || entry.sequence > MAX_SEQUENCE {
                return Err(CircleMlsError::InvalidInput("entry is not the next sequence".into()));
            }
            if let Some(f) = l.row.final_head {
                if entry.sequence > f {
                    return Err(CircleMlsError::InvalidInput("entry beyond the frozen final head".into()));
                }
            }
            identifier(&entry.sender_member_id)?;
            check_message_id(&entry.message_id)?;
            let outbox = store::load_outbox(tx, &fid)?;
            let slot = outbox.filter(|o| o.record.at_head + 1 == entry.sequence);
            match Self::integrate(tx, &mut l, &entry, slot)? {
                Ok(outcome) => Ok(outcome),
                Err((reason, detail)) => {
                    store::block(tx, &fid, &format!("{}: {detail}", reason.as_str()))?;
                    Ok(ReceiveOutcome::Blocked { reason, detail })
                }
            }
        })
    }

    // MARK: State, events and closure

    pub fn status(&self, circle_id: &str) -> Result<EngineStatus> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            let row = store::load(tx, &fid)?;
            let leaving = store::leave_intended(tx, &fid)?;
            // After the own Leave or an erasure nothing more can be read.
            let unread = (leaving || row.phase == Phase::Erased) && row.final_head.is_some_and(|f| row.cursor < f);
            Ok(EngineStatus {
                history_incomplete: row.blocked.is_some() || unread,
                phase: row.phase,
                cursor: row.cursor,
                epoch: row.epoch,
                final_head: row.final_head,
                blocked: row.blocked,
                pending: store::load_outbox(tx, &fid)?.map(|o| o.record),
                leaving,
            })
        })
    }

    /// What became of the application record sent with `intent_ref`, from
    /// durable state, also after its events are acknowledged and after a
    /// failed or interrupted send. An accepted attempt decides over a later
    /// one, and an unresolved one over one not accepted.
    pub fn intent_state(&self, circle_id: &str, intent_ref: &str) -> Result<IntentState> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            let mut state = IntentState::NotSent;
            for message_id in store::intent_attempts(tx, &fid, intent_ref)? {
                match settled(tx, &fid, &message_id)? {
                    Some(Settled::Accepted { sequence }) => return Ok(IntentState::Accepted { message_id, sequence }),
                    None => state = IntentState::Unresolved { message_id },
                    Some(Settled::NotAccepted) if state == IntentState::NotSent => state = IntentState::NotAccepted { message_id },
                    Some(Settled::NotAccepted) => {}
                }
            }
            Ok(state)
        })
    }

    /// Unacknowledged app-visible events in log order.
    pub fn events(&self, circle_id: &str) -> Result<Vec<CircleEvent>> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            store::load(tx, &fid)?;
            store::events(tx, &fid)
        })
    }

    /// The app integrated every event through `through_sequence` durably.
    pub fn acknowledge_events(&self, circle_id: &str, through_sequence: u64) -> Result<()> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            store::load(tx, &fid)?;
            tx.execute("DELETE FROM event WHERE formation_id = ?1 AND sequence <= ?2", params![&fid, dec(through_sequence)])?;
            Ok(())
        })
    }

    /// Verified closure (CP-CL-001): sticky no-send; entries through
    /// `final_head` may still be processed.
    pub fn mark_closed(&self, circle_id: &str, final_head: u64) -> Result<()> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            let mut row = store::load(tx, &fid)?;
            match row.phase {
                Phase::Active => {}
                Phase::Closed if row.final_head == Some(final_head) => return Ok(()),
                _ => return Err(not_permitted("only an active Circle can close")),
            }
            if final_head < row.cursor {
                return Err(CircleMlsError::InvalidInput("final head behind the local cursor".into()));
            }
            row.phase = Phase::Closed;
            row.final_head = Some(final_head);
            store::save(tx, &row)
        })
    }

    /// Persists the leave intent before the first Leave transmission
    /// (CP-CL-001). Sticky and idempotent: from here on no record can be
    /// prepared; a pending record may still be resolved by the log.
    pub fn begin_leave(&self, circle_id: &str) -> Result<()> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            let row = store::load(tx, &fid)?;
            if !matches!(row.phase, Phase::Active | Phase::Closed) {
                return Err(not_permitted("leave requires a formed, unerased Circle"));
            }
            tx.execute("INSERT OR IGNORE INTO leave_intent(formation_id) VALUES (?1)", params![fid])?;
            Ok(())
        })
    }

    /// A verified retention gap (CP-MLS-001: `circlepost.cursor_expired` with a
    /// floor beyond `cursor + 1`). Blocks at the durable cursor, sticky: there
    /// is no skip; recovery is abandonment or a new Circle.
    pub fn mark_gap(&self, circle_id: &str, retention_floor: u64) -> Result<()> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            let row = store::load(tx, &fid)?;
            if !matches!(row.phase, Phase::Active | Phase::Closed) {
                return Err(not_permitted("a gap applies only to a formed, unerased Circle"));
            }
            if retention_floor <= row.cursor.saturating_add(1) {
                return Err(CircleMlsError::InvalidInput("floor does not lie beyond the next sequence".into()));
            }
            let detail = format!(
                "retention_gap: sequences {}..{} expired before integration",
                row.cursor + 1,
                retention_floor - 1
            );
            store::block(tx, &fid, &detail)
        })
    }

    /// Erases live operational MLS secrets and staged state (logical
    /// deletion). Allowed once a closed Circle is drained, or on explicit
    /// abandonment. Unacknowledged events are kept.
    pub fn erase(&self, circle_id: &str, abandon: bool) -> Result<()> {
        self.with_tx(|tx| {
            let fid = store::resolve(tx, circle_id)?;
            let mut row = store::load(tx, &fid)?;
            let drained = row.phase == Phase::Closed && row.final_head == Some(row.cursor);
            if !(drained || abandon) {
                return Err(not_permitted("erase requires a drained closed Circle or explicit abandonment"));
            }
            row.engine = Vec::new();
            row.phase = Phase::Erased;
            store::delete_outbox(tx, &fid)?;
            store::save(tx, &row)
        })
    }
}

