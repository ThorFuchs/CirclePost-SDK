// The ChatStore on Swift-SQLite's model layer (macOS, Linux). Every write
// goes through one SQLiteModelStore, so a SQLiteModelContext or a
// SQLiteLiveQuery on the main actor sees the saves without polling. Message
// batches use the same ChatStoreChange semantics as the JSON archive and are
// written as one conditional transaction.
import CircleChatKit
import Foundation
import SQLiteSwift
import SQLiteSwiftModels

/// A Circle record as a row of `chat_circles`. Unsigned values are decimal
/// text, so nothing is truncated.
public struct CircleRow: SQLiteRecord {
    public var id: String
    /// The Provider-assigned CircleID once pinned; NULL before.
    public var circleID: String?
    public var memberID: String
    public var creator: Bool
    public var deliveryOrigin: String
    public var labelsJSON: String
    public var createdAt: String
    public var activated: Bool
    public var stopped: String?
    public var closed: Bool

    static let idColumn = SQLiteColumn("id", \CircleRow.id, .text)
    static let circleColumn = SQLiteColumn("circle_id", \CircleRow.circleID, .optional(.text))
    static let memberColumn = SQLiteColumn("member_id", \CircleRow.memberID, .text)
    static let creatorColumn = SQLiteColumn("creator", \CircleRow.creator, .bool)
    static let originColumn = SQLiteColumn("delivery_origin", \CircleRow.deliveryOrigin, .text)
    static let labelsColumn = SQLiteColumn("labels_json", \CircleRow.labelsJSON, .text)
    static let createdColumn = SQLiteColumn("created_at", \CircleRow.createdAt, .text)
    static let activatedColumn = SQLiteColumn("activated", \CircleRow.activated, .bool)
    static let stoppedColumn = SQLiteColumn("stopped", \CircleRow.stopped, .optional(.text))
    static let closedColumn = SQLiteColumn("closed", \CircleRow.closed, .bool)

    public static let descriptor = SQLiteRecordDescriptor(
        table: "chat_circles", key: idColumn,
        columns: circleColumn, memberColumn, creatorColumn, originColumn, labelsColumn, createdColumn, activatedColumn,
        stoppedColumn, closedColumn
    ) { row throws(SQLiteError) in
        CircleRow(id: try row.value(idColumn), circleID: try row.value(circleColumn), memberID: try row.value(memberColumn),
                  creator: try row.value(creatorColumn), deliveryOrigin: try row.value(originColumn),
                  labelsJSON: try row.value(labelsColumn), createdAt: try row.value(createdColumn),
                  activated: try row.value(activatedColumn), stopped: try row.value(stoppedColumn), closed: try row.value(closedColumn))
    }

    init(_ r: CircleRecord) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        self.init(id: r.formationID, circleID: r.circleID, memberID: r.memberID, creator: r.creator, deliveryOrigin: r.deliveryOrigin,
                  labelsJSON: String(decoding: try encoder.encode(r.labels), as: UTF8.self), createdAt: String(r.createdAt),
                  activated: r.activated, stopped: r.stopped, closed: r.closed)
    }

    init(id: String, circleID: String?, memberID: String, creator: Bool, deliveryOrigin: String, labelsJSON: String,
         createdAt: String, activated: Bool, stopped: String?, closed: Bool) {
        self.id = id; self.circleID = circleID; self.memberID = memberID; self.creator = creator
        self.deliveryOrigin = deliveryOrigin; self.labelsJSON = labelsJSON; self.createdAt = createdAt
        self.activated = activated; self.stopped = stopped; self.closed = closed
    }

    public func record() throws -> CircleRecord {
        guard let created = UInt64(createdAt) else { throw SQLiteChatStoreError.corrupt("created_at \(createdAt)") }
        var r = CircleRecord(formationID: id, circleID: circleID, memberID: memberID, creator: creator, deliveryOrigin: deliveryOrigin,
                             labels: try JSONDecoder().decode([String: String].self, from: Data(labelsJSON.utf8)), createdAt: created)
        r.activated = activated
        r.stopped = stopped
        r.closed = closed
        return r
    }
}

/// A chat message as a row of `chat_messages`; the key is
/// `<CircleID>/<message id>`, `position` keeps insertion order per Circle.
public struct MessageRow: SQLiteRecord {
    public var id: String
    public var circleID: String
    public var messageID: String
    public var position: Int64
    public var sequence: String?
    public var sender: String?
    public var own: Bool
    public var kind: String
    public var text: String
    public var delivery: String
    public var epoch: String?

    static let idColumn = SQLiteColumn("id", \MessageRow.id, .text)
    static let circleColumn = SQLiteColumn("circle_id", \MessageRow.circleID, .text)
    static let messageColumn = SQLiteColumn("message_id", \MessageRow.messageID, .text)
    static let positionColumn = SQLiteColumn("position", \MessageRow.position, .integer)
    static let sequenceColumn = SQLiteColumn("sequence", \MessageRow.sequence, .optional(.text))
    static let senderColumn = SQLiteColumn("sender", \MessageRow.sender, .optional(.text))
    static let ownColumn = SQLiteColumn("own", \MessageRow.own, .bool)
    static let kindColumn = SQLiteColumn("kind", \MessageRow.kind, .text)
    static let textColumn = SQLiteColumn("text", \MessageRow.text, .text)
    static let deliveryColumn = SQLiteColumn("delivery", \MessageRow.delivery, .text)
    static let epochColumn = SQLiteColumn("epoch", \MessageRow.epoch, .optional(.text))

    public static let descriptor = SQLiteRecordDescriptor(
        table: "chat_messages", key: idColumn,
        columns: circleColumn, messageColumn, positionColumn, sequenceColumn, senderColumn, ownColumn, kindColumn, textColumn,
        deliveryColumn, epochColumn
    ) { row throws(SQLiteError) in
        MessageRow(id: try row.value(idColumn), circleID: try row.value(circleColumn), messageID: try row.value(messageColumn),
                   position: try row.value(positionColumn), sequence: try row.value(sequenceColumn), sender: try row.value(senderColumn),
                   own: try row.value(ownColumn), kind: try row.value(kindColumn), text: try row.value(textColumn),
                   delivery: try row.value(deliveryColumn), epoch: try row.value(epochColumn))
    }

    init(_ m: ChatMessage, circleID: String, position: Int64) {
        self.init(id: circleID + "/" + m.id, circleID: circleID, messageID: m.id, position: position, sequence: m.sequence.map(String.init),
                  sender: m.sender, own: m.own, kind: m.kind.rawValue, text: m.text, delivery: m.delivery.rawValue,
                  epoch: m.epoch.map(String.init))
    }

    init(id: String, circleID: String, messageID: String, position: Int64, sequence: String?, sender: String?, own: Bool,
         kind: String, text: String, delivery: String, epoch: String?) {
        self.id = id; self.circleID = circleID; self.messageID = messageID; self.position = position; self.sequence = sequence
        self.sender = sender; self.own = own; self.kind = kind; self.text = text; self.delivery = delivery; self.epoch = epoch
    }

    public func message() throws -> ChatMessage {
        func number(_ text: String?, _ name: String) throws -> UInt64? {
            guard let text else { return nil }
            guard let value = UInt64(text) else { throw SQLiteChatStoreError.corrupt("\(name) \(text)") }
            return value
        }
        guard let kind = ChatMessage.Kind(rawValue: kind), let delivery = ChatMessage.Delivery(rawValue: delivery) else {
            throw SQLiteChatStoreError.corrupt("message \(id)")
        }
        return ChatMessage(id: messageID, sequence: try number(sequence, "sequence"), sender: sender, own: own, kind: kind, text: text,
                           delivery: delivery, epoch: try number(epoch, "epoch"))
    }
}

public enum SQLiteChatStoreError: Error, Equatable {
    case corrupt(String)
    /// Another writer changed the same rows each time (should not happen
    /// with one writer per profile).
    case conflict
}

/// The records and messages of a chat in one SQLite database.
public final class SQLiteChatStore: ChatStore {
    public let database: SQLiteDatabase
    /// The one store every write goes through; give it to a
    /// SQLiteModelContext to follow the chat live.
    public let modelStore: SQLiteModelStore

    static let migrations = [
        SQLiteMigration(version: 1, name: "chat circles and messages", sql: """
            CREATE TABLE chat_circles (
                id TEXT PRIMARY KEY, circle_id TEXT NOT NULL, member_id TEXT NOT NULL,
                creator INTEGER NOT NULL, delivery_origin TEXT NOT NULL, labels_json TEXT NOT NULL,
                created_at TEXT NOT NULL, activated INTEGER NOT NULL, stopped TEXT, closed INTEGER NOT NULL,
                revision INTEGER NOT NULL CHECK (revision >= 1), incarnation BLOB NOT NULL);
            CREATE TABLE chat_messages (
                id TEXT PRIMARY KEY, circle_id TEXT NOT NULL, message_id TEXT NOT NULL,
                position INTEGER NOT NULL, sequence TEXT, sender TEXT, own INTEGER NOT NULL,
                kind TEXT NOT NULL, text TEXT NOT NULL, delivery TEXT NOT NULL, epoch TEXT,
                revision INTEGER NOT NULL CHECK (revision >= 1), incarnation BLOB NOT NULL,
                UNIQUE (circle_id, position));
            CREATE INDEX chat_messages_sequence ON chat_messages (circle_id, sequence);
            """),
        SQLiteModelSchema.migration(version: 2),
        // CDA draft.22 (E04): the Provider assigns the CircleID at the first
        // provision, so a record exists before its CircleID is known. SQLite
        // cannot drop NOT NULL in place: rebuild chat_circles, keeping rows.
        SQLiteMigration(version: 3, name: "circle_id assigned by the provider", sql: """
            CREATE TABLE chat_circles_v3 (
                id TEXT PRIMARY KEY, circle_id TEXT, member_id TEXT NOT NULL,
                creator INTEGER NOT NULL, delivery_origin TEXT NOT NULL, labels_json TEXT NOT NULL,
                created_at TEXT NOT NULL, activated INTEGER NOT NULL, stopped TEXT, closed INTEGER NOT NULL,
                revision INTEGER NOT NULL CHECK (revision >= 1), incarnation BLOB NOT NULL);
            INSERT INTO chat_circles_v3 (id, circle_id, member_id, creator, delivery_origin, labels_json, created_at,
                activated, stopped, closed, revision, incarnation)
                SELECT id, circle_id, member_id, creator, delivery_origin, labels_json, created_at,
                activated, stopped, closed, revision, incarnation FROM chat_circles;
            DROP TABLE chat_circles;
            ALTER TABLE chat_circles_v3 RENAME TO chat_circles;
            """),
    ]

    /// Large enough for a whole chat; results are never truncated.
    static let allRows = SQLiteQueryLimits(maxRows: 1_000_000, maxBytes: 256 << 20)

    public init(database: SQLiteDatabase) {
        self.database = database
        modelStore = SQLiteModelStore(database: database)
    }

    /// Opens (and migrates) the store's file, e.g. `<profile>/chat.sqlite`.
    public static func open(path: String) async throws -> SQLiteChatStore {
        var configuration = SQLiteConfiguration(path: path)
        configuration.limits = SQLiteLimits(hardMaxResultBytes: 256 << 20)
        #if os(iOS)
        configuration.fileProtection = .completeUntilFirstUserAuthentication
        #endif
        return SQLiteChatStore(database: try await SQLiteDatabase.open(configuration, migrations: migrations))
    }

    public func close() async { await database.close() }

    // MARK: Circles

    public func records() async throws -> [CircleRecord] {
        try await database.read { tx throws(SQLiteError) in
            try tx.fetchAll(CircleRow.self, limits: Self.allRows)
        }.map { try $0.value.record() }.sorted { $0.createdAt < $1.createdAt }
    }

    public func record(formationID: String) async throws -> CircleRecord? {
        try await database.read { tx throws(SQLiteError) in
            try tx.fetch(CircleRow.self, id: formationID)
        }?.value.record()
    }

    public func save(_ record: CircleRecord) async throws {
        let row = try CircleRow(record)
        for _ in 0..<3 {
            let current = try await database.read { tx throws(SQLiteError) in try tx.fetch(CircleRow.self, id: row.id) }
            if current?.value == row { return }
            let write: SQLiteRecordWrite = current.map { .update(row, expecting: $0.version) } ?? .insert(row)
            if case .committed = try await modelStore.writeRecords([write]) { return }
        }
        throw SQLiteChatStoreError.conflict
    }

    public func remove(formationID: String) async throws {
        for _ in 0..<3 {
            guard let current = try await database.read({ tx throws(SQLiteError) in try tx.fetch(CircleRow.self, id: formationID) })
            else { return }
            if case .committed = try await modelStore.writeRecords([.delete(CircleRow.self, id: formationID, expecting: current.version)]) {
                return
            }
        }
        throw SQLiteChatStoreError.conflict
    }

    // MARK: Messages

    public func messages(circleID: String) async throws -> [ChatMessage] {
        try await messageRows(circleID: circleID).map { try $0.value.message() }
    }

    private func messageRows(circleID: String) async throws -> [SQLiteRecordSnapshot<MessageRow>] {
        try await database.read { tx throws(SQLiteError) in
            try tx.fetchAll(MessageRow.self, sql: "SELECT * FROM chat_messages WHERE circle_id = ? ORDER BY position",
                            [.text(circleID)], limits: Self.allRows)
        }
    }

    public func apply(_ changes: [ChatStoreChange], circleID: String) async throws {
        guard !changes.isEmpty else { return }
        // The rows a batch can touch: those with a referenced id or sequence.
        var ids = Set<String>()
        var sequences = Set<String>()
        for change in changes {
            switch change {
            case let .append(m):
                ids.insert(m.id)
                if let s = m.sequence { sequences.insert(String(s)) }
            case let .ownEcho(intent, _, _): ids.insert(intent)
            case let .setDelivery(id, _): ids.insert(id)
            }
        }
        let idList = Array(ids), sequenceList = Array(sequences)
        for _ in 0..<3 {
            let (touched, last) = try await database.read { tx throws(SQLiteError) in
                var sql = "SELECT * FROM chat_messages WHERE circle_id = ? AND (message_id IN (\(Self.marks(idList.count)))"
                if !sequenceList.isEmpty { sql += " OR sequence IN (\(Self.marks(sequenceList.count)))" }
                sql += ") ORDER BY position"
                let rows = try tx.fetchAll(MessageRow.self, sql: sql, [.text(circleID)] + idList.map(SQLiteValue.text) + sequenceList.map(SQLiteValue.text),
                                           limits: Self.allRows)
                let last = try tx.fetchAll(MessageRow.self, sql: "SELECT * FROM chat_messages WHERE circle_id = ? ORDER BY position DESC LIMIT 1",
                                           [.text(circleID)])
                return (rows, last.first?.value.position ?? 0)
            }
            var messages = try touched.map { try $0.value.message() }
            let before = Dictionary(uniqueKeysWithValues: zip(messages.map(\.id), touched))
            ChatStoreChange.apply(changes, to: &messages)
            var position = last
            var writes: [SQLiteRecordWrite] = []
            for message in messages {
                if let old = before[message.id] {
                    let row = MessageRow(message, circleID: circleID, position: old.value.position)
                    if row != old.value { writes.append(.update(row, expecting: old.version)) }
                } else {
                    position += 1
                    writes.append(.insert(MessageRow(message, circleID: circleID, position: position)))
                }
            }
            if writes.isEmpty { return }
            if case .committed = try await modelStore.writeRecords(writes) { return }
        }
        throw SQLiteChatStoreError.conflict
    }

    public func eraseMessages(circleID: String) async throws {
        for _ in 0..<3 {
            let rows = try await messageRows(circleID: circleID)
            if rows.isEmpty { return }
            let writes = rows.map { SQLiteRecordWrite.delete(MessageRow.self, id: $0.value.id, expecting: $0.version) }
            if case .committed = try await modelStore.writeRecords(writes) { return }
        }
        throw SQLiteChatStoreError.conflict
    }

    private static func marks(_ n: Int) -> String { Array(repeating: "?", count: n).joined(separator: ",") }
}
