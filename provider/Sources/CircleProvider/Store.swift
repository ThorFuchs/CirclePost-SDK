import SQLiteSwift

/// The provider's SQLite schema: one database for the whole namespace, every
/// Circle-scoped table keyed by circle_id. The Node provider keeps one file
/// per Circle plus a namespace file; the rows and their meaning are the same.
///
/// Schema version 2 (draft.22, CDA-E04) is a fresh-store schema: the
/// namespace holds only current records, FormationID -> Provider-generated
/// CircleID, with no tombstone and no lifetime ledger. A store written by an
/// earlier version (draft.20, user_version 1) is refused, never migrated.
enum Store {
    static let fileName = "circle-provider.sqlite"
    /// The store's `PRAGMA user_version`.
    static let schemaVersion = 2

    static let migrations = [
        // Version 1 was the draft.20 schema (client-chosen CircleIDs and
        // permanent custody rows). A fresh file passes through this empty
        // step; a version 1 file never reaches version 2 (see below).
        SQLiteMigration(version: 1, name: "cda-local-provider-fresh") { (_: SQLiteTransaction) throws(SQLiteError) in },
        SQLiteMigration(version: 2, name: "cda-local-provider-draft22-e04") { (t: SQLiteTransaction) throws(SQLiteError) in
            let tables = try t.query("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")
            guard tables.isEmpty else {
                throw SQLiteError.invalidConfiguration(
                    "the store holds an earlier schema (draft.20); fresh stores only, no migration")
            }
            try t.executeScript(schema)
        },
    ]

    private static func idCheck(_ c: String) -> String {
        "length(\(c))=22 AND \(c) NOT GLOB '*[^A-Za-z0-9_-]*' AND substr(\(c),22,1) IN ('A','Q','g','w')"
    }

    static let schema = """
            CREATE TABLE circle_records(
              formation_id TEXT PRIMARY KEY NOT NULL CHECK(\(idCheck("formation_id"))),
              circle_id TEXT NOT NULL UNIQUE CHECK(\(idCheck("circle_id"))),
              phase TEXT NOT NULL CHECK(phase IN ('reserved','committed')),
              CHECK(circle_id <> formation_id)
            ) STRICT;
            CREATE TRIGGER record_insert_reserved BEFORE INSERT ON circle_records WHEN NEW.phase<>'reserved'
              BEGIN SELECT RAISE(ABORT,'first record must be reserved'); END;
            CREATE TRIGGER record_transition BEFORE UPDATE ON circle_records
              WHEN NEW.formation_id IS NOT OLD.formation_id OR NEW.circle_id IS NOT OLD.circle_id
                OR NOT (OLD.phase='reserved' AND NEW.phase='committed')
              BEGIN SELECT RAISE(ABORT,'invalid record transition'); END;
            CREATE TRIGGER record_delete_committed BEFORE DELETE ON circle_records WHEN OLD.phase<>'committed'
              BEGIN SELECT RAISE(ABORT,'uncertain reservation cannot be released'); END;
            CREATE TABLE circles(
              circle_id TEXT PRIMARY KEY NOT NULL REFERENCES circle_records(circle_id),
              circle_state TEXT NOT NULL CHECK(circle_state IN ('pending','active','closed')),
              formation_id TEXT NOT NULL UNIQUE,
              formation_profile TEXT NOT NULL,
              creator_member_id TEXT NOT NULL,
              formation_issued_at INTEGER NOT NULL,
              formation_expires_at INTEGER NOT NULL,
              formation_outcome TEXT NOT NULL CHECK(formation_outcome IN ('pending','activated','aborted','expired')),
              formation_abort_member_id TEXT,
              formation_context_commitment TEXT NOT NULL,
              roster_commitment TEXT NOT NULL,
              formation_descriptor_jcs BLOB NOT NULL,
              provision_jcs BLOB NOT NULL,
              head_sequence INTEGER NOT NULL DEFAULT 0 CHECK(head_sequence >= 0),
              retention_floor INTEGER NOT NULL DEFAULT 1 CHECK(retention_floor BETWEEN 1 AND head_sequence + 1),
              closed_at INTEGER,
              final_head INTEGER,
              retained_message_count INTEGER NOT NULL DEFAULT 0,
              retained_payload_bytes INTEGER NOT NULL DEFAULT 0,
              created_at INTEGER NOT NULL
            ) STRICT;
            CREATE TABLE members(
              circle_id TEXT NOT NULL REFERENCES circles(circle_id),
              member_id TEXT NOT NULL,
              initial_key_id TEXT NOT NULL,
              member_state TEXT NOT NULL CHECK(member_state IN ('pending','active','departed')),
              PRIMARY KEY(circle_id, member_id)
            ) STRICT;
            CREATE TABLE member_keys(
              circle_id TEXT NOT NULL,
              member_id TEXT NOT NULL,
              key_id TEXT NOT NULL,
              public_key BLOB NOT NULL CHECK(length(public_key) = 32),
              key_state TEXT NOT NULL CHECK(key_state IN ('pending','active','retired','expired','revoked')),
              registered_at INTEGER NOT NULL,
              activated_at INTEGER,
              retired_at INTEGER,
              PRIMARY KEY(circle_id, member_id, key_id),
              FOREIGN KEY(circle_id, member_id) REFERENCES members(circle_id, member_id)
            ) STRICT;
            CREATE UNIQUE INDEX member_keys_material ON member_keys(circle_id, public_key);
            CREATE UNIQUE INDEX member_keys_one_active ON member_keys(circle_id, member_id) WHERE key_state = 'active';
            CREATE TABLE rotations(
              circle_id TEXT NOT NULL,
              member_id TEXT NOT NULL,
              new_key_id TEXT NOT NULL,
              old_key_id TEXT NOT NULL,
              rotation_state TEXT NOT NULL CHECK(rotation_state IN ('pending','confirmed','expired','cancelled')),
              created_at INTEGER NOT NULL,
              expires_at INTEGER NOT NULL CHECK(expires_at = created_at + 3600),
              confirmed_at INTEGER,
              PRIMARY KEY(circle_id, member_id, new_key_id)
            ) STRICT;
            CREATE UNIQUE INDEX rotations_one_pending ON rotations(circle_id, member_id) WHERE rotation_state = 'pending';
            CREATE TABLE formation_confirmations(
              circle_id TEXT NOT NULL,
              member_id TEXT NOT NULL,
              initial_key_id TEXT NOT NULL,
              confirmed_at INTEGER NOT NULL,
              PRIMARY KEY(circle_id, member_id)
            ) STRICT;
            CREATE TABLE resource_windows(
              circle_id TEXT NOT NULL,
              member_id TEXT NOT NULL,
              minute_bucket INTEGER NOT NULL,
              data_count INTEGER NOT NULL,
              control_count INTEGER NOT NULL,
              day_bucket INTEGER NOT NULL,
              new_appends INTEGER NOT NULL,
              PRIMARY KEY(circle_id, member_id)
            ) STRICT;
            CREATE TABLE request_nonces(
              circle_id TEXT NOT NULL,
              member_id TEXT NOT NULL,
              key_id TEXT NOT NULL,
              nonce TEXT NOT NULL,
              expires_at INTEGER NOT NULL,
              consumed_at INTEGER NOT NULL,
              PRIMARY KEY(circle_id, member_id, key_id, nonce)
            ) STRICT;
            CREATE INDEX request_nonces_expiry ON request_nonces(circle_id, expires_at);
            CREATE TABLE leave_receipts(
              circle_id TEXT NOT NULL,
              member_id TEXT NOT NULL,
              authorizing_key_id TEXT NOT NULL,
              departed_at INTEGER NOT NULL,
              receipt_expires_at INTEGER NOT NULL CHECK(receipt_expires_at = departed_at + 86400),
              PRIMARY KEY(circle_id, member_id)
            ) STRICT;
            CREATE TABLE messages(
              circle_id TEXT NOT NULL,
              sequence INTEGER NOT NULL CHECK(sequence >= 1),
              sender_member_id TEXT NOT NULL,
              message_id TEXT NOT NULL,
              payload BLOB NOT NULL CHECK(length(payload) BETWEEN 1 AND 65536),
              payload_sha256 TEXT NOT NULL,
              stored_at INTEGER NOT NULL,
              PRIMARY KEY(circle_id, sequence),
              UNIQUE(circle_id, sender_member_id, message_id)
            ) STRICT;
            CREATE INDEX messages_stored_at ON messages(circle_id, stored_at);
            """
}

/// Row access inside one transaction; a missing or mistyped column is a
/// provider fault (503), never a client error.
struct Tx {
    let t: SQLiteTransaction

    func rows(_ sql: String, _ args: [SQLiteValue] = []) throws -> [SQLiteRow] {
        try t.query(sql, args)
    }

    func row(_ sql: String, _ args: [SQLiteValue] = []) throws -> SQLiteRow? {
        let r = try rows(sql, args)
        guard r.count <= 1 else { throw ProviderFault("ambiguous row: \(sql)") }
        return r.first
    }

    func one(_ sql: String, _ args: [SQLiteValue] = []) throws -> SQLiteRow {
        guard let r = try row(sql, args) else { throw ProviderFault("missing row: \(sql)") }
        return r
    }

    func exists(_ sql: String, _ args: [SQLiteValue] = []) throws -> Bool { try !rows(sql, args).isEmpty }

    func exec(_ sql: String, _ args: [SQLiteValue] = []) throws { _ = try t.execute(sql, args) }

    func count(_ sql: String, _ args: [SQLiteValue] = []) throws -> Int64 { try one(sql, args).int("n") }
}

extension SQLiteRow {
    func int(_ name: String) throws -> Int64 {
        guard case .integer(let v) = self[name] else { throw ProviderFault("column \(name) is not an integer") }
        return v
    }

    func optionalInt(_ name: String) throws -> Int64? {
        switch self[name] {
        case .null: return nil
        case .integer(let v): return v
        default: throw ProviderFault("column \(name) is not an integer or NULL")
        }
    }

    func text(_ name: String) throws -> String {
        guard case .text(let v) = self[name] else { throw ProviderFault("column \(name) is not text") }
        return v
    }

    func optionalText(_ name: String) throws -> String? {
        switch self[name] {
        case .null: return nil
        case .text(let v): return v
        default: throw ProviderFault("column \(name) is not text or NULL")
        }
    }

    func blob(_ name: String) throws -> [UInt8] {
        guard case .blob(let v) = self[name] else { throw ProviderFault("column \(name) is not a BLOB") }
        return v
    }
}
