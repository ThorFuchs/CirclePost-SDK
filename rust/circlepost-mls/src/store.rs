//! SQLite schema and row access. Sequences and cursors are stored as 20-digit
//! zero-padded decimal TEXT: exact UInt64, ordered, never a signed INTEGER.

use rusqlite::{params, Connection, OptionalExtension, Transaction};

use crate::error::{CircleMlsError, Result};
use crate::types::{CircleEvent, EventKind, Phase, PreparedRecord, RecordKind, RosterEntry};

pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS circle (
    formation_id   TEXT PRIMARY KEY,
    circle_id      TEXT UNIQUE,
    member_id      TEXT NOT NULL,
    origin         TEXT NOT NULL,
    signature_key  BLOB NOT NULL,
    phase          TEXT NOT NULL,
    roster         TEXT,
    engine         BLOB NOT NULL,
    cursor         TEXT NOT NULL,
    epoch          TEXT NOT NULL,
    final_head     TEXT,
    blocked        TEXT,
    key_package    INTEGER NOT NULL DEFAULT 0,
    lane_records   INTEGER NOT NULL DEFAULT 0,
    lane_unechoed  INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE IF NOT EXISTS outbox (
    formation_id     TEXT PRIMARY KEY REFERENCES circle(formation_id) ON DELETE CASCADE,
    message_id       TEXT NOT NULL,
    at_head          TEXT NOT NULL,
    kind             TEXT NOT NULL,
    bytes            BLOB NOT NULL,
    intent_ref       TEXT,
    epoch            TEXT NOT NULL,
    cancelled        INTEGER NOT NULL DEFAULT 0,
    receipt_sequence TEXT,
    receipt_digest   BLOB
) STRICT;
CREATE TABLE IF NOT EXISTS attempt (
    formation_id TEXT NOT NULL REFERENCES circle(formation_id) ON DELETE CASCADE,
    message_id  TEXT NOT NULL,
    disposition TEXT NOT NULL,
    sequence    TEXT NOT NULL,
    digest      BLOB NOT NULL,
    PRIMARY KEY (formation_id, message_id)
) STRICT;
CREATE TABLE IF NOT EXISTS attempt_intent (
    id           INTEGER PRIMARY KEY,
    formation_id TEXT NOT NULL REFERENCES circle(formation_id) ON DELETE CASCADE,
    intent_ref   TEXT NOT NULL,
    message_id   TEXT NOT NULL,
    UNIQUE (formation_id, message_id)
) STRICT;
CREATE INDEX IF NOT EXISTS attempt_intent_ref ON attempt_intent (formation_id, intent_ref);
CREATE TABLE IF NOT EXISTS event (
    formation_id        TEXT NOT NULL REFERENCES circle(formation_id) ON DELETE CASCADE,
    sequence         TEXT NOT NULL,
    ordinal          INTEGER NOT NULL,
    kind             TEXT NOT NULL,
    sender_member_id TEXT,
    message_id       TEXT,
    plaintext        BLOB,
    intent_ref       TEXT,
    epoch            TEXT NOT NULL,
    PRIMARY KEY (formation_id, sequence, ordinal)
) STRICT;
CREATE TABLE IF NOT EXISTS leave_intent (
    formation_id TEXT PRIMARY KEY REFERENCES circle(formation_id) ON DELETE CASCADE
) STRICT;
CREATE TABLE IF NOT EXISTS formation (
    formation_id         TEXT PRIMARY KEY,
    recipient_key_digest TEXT NOT NULL UNIQUE,
    state                TEXT NOT NULL,
    pending_engine       BLOB
) STRICT;
CREATE TABLE IF NOT EXISTS formation_input (
    formation_id     TEXT NOT NULL REFERENCES formation(formation_id) ON DELETE CASCADE,
    envelope_id      TEXT NOT NULL,
    digest           TEXT NOT NULL,
    semantic_key     TEXT NOT NULL,
    response         TEXT NOT NULL,
    response_expires INTEGER NOT NULL,
    PRIMARY KEY (formation_id, envelope_id),
    UNIQUE (formation_id, semantic_key)
) STRICT;
"#;

/// Attempts of a database written before `attempt_intent` existed: what its
/// events and outbox still know. The table is an addition, so the schema
/// version stays.
const BACKFILL: &str = r#"
INSERT OR IGNORE INTO attempt_intent (formation_id, intent_ref, message_id)
    SELECT formation_id, intent_ref, message_id FROM event
    WHERE kind IN ('own_echo', 'attempt_not_accepted') AND intent_ref IS NOT NULL AND message_id IS NOT NULL
    ORDER BY formation_id, sequence, ordinal;
INSERT OR IGNORE INTO attempt_intent (formation_id, intent_ref, message_id)
    SELECT formation_id, intent_ref, message_id FROM outbox WHERE intent_ref IS NOT NULL;
"#;

/// Schema version (SQLite `user_version`). Version 2 was CDA edition
/// 0.1.0-draft.22 (erratum CDA-E04): memberships are keyed by FormationID
/// (the MLS group_id) and carry the service-assigned CircleID once pinned.
/// Version 3 is CirclePost edition 0.1.0-draft.23 (erratum CP-E01): the same
/// tables, but every domain-separation and MLS-Exporter label changed, so
/// state of an earlier edition cannot interoperate with draft.23 peers.
pub(crate) const SCHEMA_VERSION: i64 = 3;

pub(crate) fn open(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let tables: i64 = conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'", [], |r| r.get(0))?;
    match (version, tables) {
        (SCHEMA_VERSION, _) => {}
        (0, 0) => {}
        _ => {
            // No migration: CP-E01 changes every label (and CDA-E04 changed
            // group_id, records and routes), so earlier-edition state cannot
            // interoperate. Fail closed; the app discards it.
            return Err(CircleMlsError::Storage(format!(
                "database schema version {version} predates CirclePost edition 0.1.0-draft.23; it cannot be migrated"
            )));
        }
    }
    conn.execute_batch(SCHEMA)?;
    conn.execute_batch(BACKFILL)?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

pub(crate) fn dec(v: u64) -> String {
    format!("{v:020}")
}

pub(crate) fn undec(s: &str) -> Result<u64> {
    if s.len() != 20 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(CircleMlsError::Storage(format!("corrupt decimal {s}")));
    }
    s.parse().map_err(|_| CircleMlsError::Storage(format!("corrupt decimal {s}")))
}

/// One Circle membership's durable state.
pub(crate) struct CircleRow {
    /// Local key and raw MLS group_id (CP-MLS-001 §2).
    pub formation_id: String,
    /// Provider-assigned CircleID once pinned (log AAD, provider routes).
    pub circle_id: Option<String>,
    pub member_id: String,
    pub origin: String,
    pub signature_key: Vec<u8>,
    pub phase: Phase,
    pub roster: Option<Vec<RosterEntry>>,
    pub engine: Vec<u8>,
    pub cursor: u64,
    pub epoch: u64,
    pub final_head: Option<u64>,
    pub blocked: Option<String>,
    pub key_package_issued: bool,
    /// Records prepared in the current epoch's application lane (abandoned included).
    pub lane_records: u64,
    /// Application records prepared since the last verified own echo.
    pub lane_unechoed: u64,
}

pub(crate) fn load(tx: &Transaction, formation_id: &str) -> Result<CircleRow> {
    let row = tx
        .query_row(
            "SELECT formation_id, member_id, origin, signature_key, phase, roster, engine, cursor, epoch, final_head,
                    blocked, key_package, lane_records, lane_unechoed, circle_id FROM circle WHERE formation_id = ?1",
            params![formation_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Vec<u8>>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, Option<String>>(9)?,
                    r.get::<_, Option<String>>(10)?,
                    r.get::<_, i64>(11)?,
                    r.get::<_, i64>(12)?,
                    r.get::<_, i64>(13)?,
                    r.get::<_, Option<String>>(14)?,
                ))
            },
        )
        .optional()?
        .ok_or(CircleMlsError::UnknownCircle)?;
    let roster = match row.5 {
        Some(json) => Some(serde_json::from_str(&json).map_err(|e| CircleMlsError::Storage(e.to_string()))?),
        None => None,
    };
    Ok(CircleRow {
        formation_id: row.0,
        circle_id: row.14,
        member_id: row.1,
        origin: row.2,
        signature_key: row.3,
        phase: Phase::parse(&row.4)?,
        roster,
        engine: row.6,
        cursor: undec(&row.7)?,
        epoch: undec(&row.8)?,
        final_head: row.9.as_deref().map(undec).transpose()?,
        blocked: row.10,
        key_package_issued: row.11 != 0,
        lane_records: row.12 as u64,
        lane_unechoed: row.13 as u64,
    })
}

pub(crate) fn insert(tx: &Transaction, row: &CircleRow) -> Result<()> {
    let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM circle WHERE formation_id = ?1)", params![row.formation_id], |r| r.get(0))?;
    if exists {
        return Err(CircleMlsError::NotPermitted("a membership for this FormationID already exists; formation is never restarted in place".into()));
    }
    tx.execute(
        "INSERT INTO circle (formation_id, member_id, origin, signature_key, phase, engine, cursor, epoch)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![row.formation_id, row.member_id, row.origin, row.signature_key, row.phase.as_str(), row.engine, dec(row.cursor), dec(row.epoch)],
    )?;
    Ok(())
}

pub(crate) fn save(tx: &Transaction, row: &CircleRow) -> Result<()> {
    let roster = row.roster.as_ref().map(|r| serde_json::to_string(r).expect("roster serializes"));
    tx.execute(
        "UPDATE circle SET phase = ?2, roster = ?3, engine = ?4, cursor = ?5, epoch = ?6, final_head = ?7, blocked = ?8,
                key_package = ?9, lane_records = ?10, lane_unechoed = ?11 WHERE formation_id = ?1",
        params![
            row.formation_id,
            row.phase.as_str(),
            roster,
            row.engine,
            dec(row.cursor),
            dec(row.epoch),
            row.final_head.map(dec),
            row.blocked,
            row.key_package_issued as i64,
            row.lane_records as i64,
            row.lane_unechoed as i64,
        ],
    )?;
    Ok(())
}

/// The FormationID of the membership that pinned `circle_id`, if any.
pub(crate) fn formation_for_circle(tx: &Transaction, circle_id: &str) -> Result<Option<String>> {
    Ok(tx
        .query_row("SELECT formation_id FROM circle WHERE circle_id = ?1", params![circle_id], |r| r.get(0))
        .optional()?)
}

/// Resolves a pinned provider CircleID to its membership's FormationID.
/// Ordinary operations exist only once the CircleID is pinned.
pub(crate) fn resolve(tx: &Transaction, circle_id: &str) -> Result<String> {
    formation_for_circle(tx, circle_id)?.ok_or(CircleMlsError::UnknownCircle)
}

/// Pins the provider-assigned CircleID on an unpinned membership.
pub(crate) fn pin_circle(tx: &Transaction, formation_id: &str, circle_id: &str) -> Result<()> {
    tx.execute("UPDATE circle SET circle_id = ?2 WHERE formation_id = ?1 AND circle_id IS NULL", params![formation_id, circle_id])?;
    Ok(())
}

/// Sticky block: only the reason is written; engine state stays at the last
/// trustworthy snapshot.
pub(crate) fn block(tx: &Transaction, formation_id: &str, reason: &str) -> Result<()> {
    tx.execute("UPDATE circle SET blocked = ?2 WHERE formation_id = ?1 AND blocked IS NULL", params![formation_id, reason])?;
    Ok(())
}

/// Durable leave intent (CP-CL-001): sends, rotation and Push stay
/// suspended from before the first Leave transmission.
pub(crate) fn leave_intended(tx: &Transaction, formation_id: &str) -> Result<bool> {
    Ok(tx
        .query_row("SELECT 1 FROM leave_intent WHERE formation_id = ?1", params![formation_id], |_| Ok(()))
        .optional()?
        .is_some())
}

pub(crate) struct OutboxRow {
    pub record: PreparedRecord,
    pub receipt: Option<(u64, Vec<u8>)>,
}

pub(crate) fn load_outbox(tx: &Transaction, formation_id: &str) -> Result<Option<OutboxRow>> {
    let r = tx
        .query_row(
            "SELECT message_id, at_head, kind, bytes, intent_ref, epoch, cancelled, receipt_sequence, receipt_digest
             FROM outbox WHERE formation_id = ?1",
            params![formation_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<Vec<u8>>>(8)?,
                ))
            },
        )
        .optional()?;
    let Some(r) = r else { return Ok(None) };
    let receipt = match (r.7, r.8) {
        (Some(s), Some(d)) => Some((undec(&s)?, d)),
        _ => None,
    };
    Ok(Some(OutboxRow {
        record: PreparedRecord {
            message_id: r.0,
            at_head: undec(&r.1)?,
            kind: RecordKind::parse(&r.2)?,
            bytes: r.3,
            intent_ref: r.4,
            cancelled: r.6 != 0,
        },
        receipt,
    }))
}

pub(crate) fn insert_outbox(tx: &Transaction, formation_id: &str, record: &PreparedRecord, epoch: u64) -> Result<()> {
    tx.execute(
        "INSERT INTO outbox (formation_id, message_id, at_head, kind, bytes, intent_ref, epoch) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![formation_id, record.message_id, dec(record.at_head), record.kind.as_str(), record.bytes, record.intent_ref, dec(epoch)],
    )?;
    if let Some(intent_ref) = &record.intent_ref {
        tx.execute(
            "INSERT INTO attempt_intent (formation_id, intent_ref, message_id) VALUES (?1, ?2, ?3)",
            params![formation_id, intent_ref, record.message_id],
        )?;
    }
    Ok(())
}

/// The MessageIDs prepared for one intent, latest first.
pub(crate) fn intent_attempts(tx: &Transaction, formation_id: &str, intent_ref: &str) -> Result<Vec<String>> {
    let mut stmt = tx.prepare("SELECT message_id FROM attempt_intent WHERE formation_id = ?1 AND intent_ref = ?2 ORDER BY id DESC")?;
    let rows = stmt.query_map(params![formation_id, intent_ref], |r| r.get(0))?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

pub(crate) fn delete_outbox(tx: &Transaction, formation_id: &str) -> Result<()> {
    tx.execute("DELETE FROM outbox WHERE formation_id = ?1", params![formation_id])?;
    Ok(())
}

pub(crate) fn record_attempt(tx: &Transaction, formation_id: &str, message_id: &str, disposition: &str, sequence: u64, digest: &[u8]) -> Result<()> {
    tx.execute(
        "INSERT INTO attempt (formation_id, message_id, disposition, sequence, digest) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![formation_id, message_id, disposition, dec(sequence), digest],
    )?;
    Ok(())
}

pub(crate) fn load_attempt(tx: &Transaction, formation_id: &str, message_id: &str) -> Result<Option<(String, u64, Vec<u8>)>> {
    let r = tx
        .query_row(
            "SELECT disposition, sequence, digest FROM attempt WHERE formation_id = ?1 AND message_id = ?2",
            params![formation_id, message_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?)),
        )
        .optional()?;
    r.map(|(d, s, g)| Ok((d, undec(&s)?, g))).transpose()
}

pub(crate) fn insert_event(tx: &Transaction, formation_id: &str, event: &CircleEvent) -> Result<()> {
    let ordinal: i64 = tx.query_row(
        "SELECT COUNT(*) FROM event WHERE formation_id = ?1 AND sequence = ?2",
        params![formation_id, dec(event.sequence)],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO event (formation_id, sequence, ordinal, kind, sender_member_id, message_id, plaintext, intent_ref, epoch)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            formation_id,
            dec(event.sequence),
            ordinal,
            event.kind.as_str(),
            event.sender_member_id,
            event.message_id,
            event.plaintext,
            event.intent_ref,
            dec(event.epoch)
        ],
    )?;
    Ok(())
}

pub(crate) fn events(conn: &Connection, formation_id: &str) -> Result<Vec<CircleEvent>> {
    let mut stmt = conn.prepare(
        "SELECT sequence, kind, sender_member_id, message_id, plaintext, intent_ref, epoch FROM event
         WHERE formation_id = ?1 ORDER BY sequence, ordinal",
    )?;
    let rows = stmt.query_map(params![formation_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<Vec<u8>>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, String>(6)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let r = row?;
        out.push(CircleEvent {
            sequence: undec(&r.0)?,
            kind: EventKind::parse(&r.1)?,
            sender_member_id: r.2,
            message_id: r.3,
            plaintext: r.4,
            intent_ref: r.5,
            epoch: undec(&r.6)?,
        });
    }
    Ok(out)
}

// MARK: Formation (CP-FP-001)

/// True when this database already holds a membership row or a formation
/// attempt for the FormationID.
pub(crate) fn formation_exists(tx: &Transaction, formation_id: &str) -> Result<bool> {
    let circle: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM circle WHERE formation_id = ?1)", params![formation_id], |r| r.get(0))?;
    let formation: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM formation WHERE formation_id = ?1)", params![formation_id], |r| r.get(0))?;
    Ok(circle || formation)
}

pub(crate) fn formation_ids(tx: &Transaction) -> Result<Vec<String>> {
    let mut statement = tx.prepare("SELECT formation_id FROM formation ORDER BY rowid")?;
    let rows = statement.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

pub(crate) fn insert_formation(tx: &Transaction, formation_id: &str, digest: &str, state: &str, pending_engine: Option<&[u8]>) -> Result<()> {
    tx.execute(
        "INSERT INTO formation (formation_id, recipient_key_digest, state, pending_engine) VALUES (?1, ?2, ?3, ?4)",
        params![formation_id, digest, state, pending_engine],
    )?;
    Ok(())
}

pub(crate) fn load_formation(tx: &Transaction, formation_id: &str) -> Result<(String, Option<Vec<u8>>)> {
    tx.query_row("SELECT state, pending_engine FROM formation WHERE formation_id = ?1", params![formation_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .ok_or_else(|| CircleMlsError::NotPermitted("unknown formation".into()))
}

pub(crate) fn formation_for_recipient(tx: &Transaction, digest: &str) -> Result<Option<String>> {
    Ok(tx
        .query_row("SELECT formation_id FROM formation WHERE recipient_key_digest = ?1", params![digest], |r| r.get(0))
        .optional()?)
}

pub(crate) fn save_formation(tx: &Transaction, formation_id: &str, state: &str, pending_engine: Option<&[u8]>) -> Result<()> {
    tx.execute(
        "UPDATE formation SET state = ?2, pending_engine = ?3 WHERE formation_id = ?1",
        params![formation_id, state, pending_engine],
    )?;
    Ok(())
}

/// A previously admitted input: (digest, response, response_expires).
pub(crate) fn formation_input(tx: &Transaction, formation_id: &str, envelope_id: &str) -> Result<Option<(String, String, u64)>> {
    Ok(tx
        .query_row(
            "SELECT digest, response, response_expires FROM formation_input WHERE formation_id = ?1 AND envelope_id = ?2",
            params![formation_id, envelope_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64)),
        )
        .optional()?)
}

pub(crate) fn formation_semantic_seen(tx: &Transaction, formation_id: &str, semantic_key: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM formation_input WHERE formation_id = ?1 AND semantic_key = ?2)",
        params![formation_id, semantic_key],
        |r| r.get(0),
    )?)
}

pub(crate) fn formation_input_count(tx: &Transaction, formation_id: &str) -> Result<u64> {
    let n: i64 = tx.query_row("SELECT COUNT(*) FROM formation_input WHERE formation_id = ?1", params![formation_id], |r| r.get(0))?;
    Ok(n as u64)
}

pub(crate) fn insert_formation_input(
    tx: &Transaction,
    formation_id: &str,
    envelope_id: &str,
    digest: &str,
    semantic_key: &str,
    response: &str,
    response_expires: u64,
) -> Result<()> {
    tx.execute(
        "INSERT INTO formation_input (formation_id, envelope_id, digest, semantic_key, response, response_expires)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![formation_id, envelope_id, digest, semantic_key, response, response_expires as i64],
    )?;
    Ok(())
}

/// True when the Circle was formed through CP-FP-001 and the attempt has not
/// recorded activation: no application or self-update records before then.
pub(crate) fn formation_awaiting_activation(tx: &Transaction, formation_id: &str) -> Result<bool> {
    let state: Option<String> = tx
        .query_row("SELECT state FROM formation WHERE formation_id = ?1", params![formation_id], |r| r.get(0))
        .optional()?;
    let Some(state) = state else { return Ok(false) };
    let value: serde_json::Value = serde_json::from_str(&state).map_err(|e| CircleMlsError::Storage(e.to_string()))?;
    let activated = value["finalization"]["activated"] == serde_json::Value::Bool(true);
    Ok(!activated || !value["stopped"].is_null())
}

pub(crate) fn circle_exists(tx: &Transaction, formation_id: &str) -> Result<bool> {
    Ok(tx.query_row("SELECT 1 FROM circle WHERE formation_id = ?1", params![formation_id], |_| Ok(())).optional()?.is_some())
}

/// Custody: drops cached formation responses (exact envelopes) of an attempt;
/// the replay facts (envelope IDs, digests, semantic keys) stay.
pub(crate) fn formation_clear_responses(tx: &Transaction, formation_id: &str) -> Result<()> {
    tx.execute("UPDATE formation_input SET response = '[]' WHERE formation_id = ?1", params![formation_id])?;
    Ok(())
}
