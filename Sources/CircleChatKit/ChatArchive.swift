// What the chat app keeps itself, next to the engine database: the list of
// its Circles and, per Circle, the messages it has shown. The engine hands
// out each received plaintext once (an event, until acknowledged), and the
// own echo carries no plaintext at all, so the app stores both here before it
// acknowledges. Same directory rules as the engine (CircleStorage): excluded
// from backups, protected until first unlock on iOS.
import CirclePost
import Foundation

/// One Circle (or formation attempt) on this device, keyed by its FormationID
/// for its whole life. The CircleID is assigned by the Provider at the first
/// provision (CP-FP-001 §6.1, erratum E04): `nil` until the core has pinned
/// it, then the pinned value. Messages exist only for an activated, and so
/// pinned, Circle and are kept under that CircleID.
public struct CircleRecord: Codable, Equatable, Sendable, Identifiable {
    public var id: String { formationID }
    public var formationID: String
    public var circleID: String?
    public var memberID: String
    public var creator: Bool
    public var deliveryOrigin: String
    /// Display labels by MemberID, from the bound roster (initiator-attested).
    public var labels: [String: String]
    public var createdAt: UInt64
    public var activated: Bool = false
    public var stopped: String? = nil
    public var closed: Bool = false
    /// The Circle's title: the other members' labels.
    public var title: String {
        let others = labels.filter { $0.key != memberID }.map(\.value).sorted()
        return others.isEmpty ? "Circle" : others.joined(separator: ", ")
    }
    public var ownLabel: String? { labels[memberID] }

    public init(formationID: String, circleID: String? = nil, memberID: String, creator: Bool, deliveryOrigin: String,
                labels: [String: String], createdAt: UInt64) {
        self.formationID = formationID
        self.circleID = circleID
        self.memberID = memberID
        self.creator = creator
        self.deliveryOrigin = deliveryOrigin
        self.labels = labels
        self.createdAt = createdAt
    }
}

/// One line of a chat.
public struct ChatMessage: Codable, Equatable, Sendable, Identifiable {
    public enum Kind: String, Codable, Sendable {
        case text
        /// A record whose plaintext is not this demo's format.
        case unsupported
    }
    /// The states of CP-MLS-001 §9 that belong to one message; an app must
    /// not show one as another. An incomplete history belongs to the Circle:
    /// `ChatState.historyIncomplete`.
    public enum Delivery: String, Codable, Sendable {
        /// Only on this device: no record was ever prepared for it.
        case notSent
        /// Unresolved: a record was prepared, and whether the log has it is
        /// not known yet.
        case sending
        /// Accepted: in the log at `sequence` (own echo integrated, or
        /// received). Says nothing about receipt or reading by others.
        case stored
        /// Proven not accepted; the text is still here, not sent again.
        case failed

        init(_ state: IntentState) {
            switch state {
            case .notSent: self = .notSent
            case .unresolved: self = .sending
            case .accepted: self = .stored
            case .notAccepted: self = .failed
            }
        }
    }

    /// The intent reference for own messages, else the MessageID.
    public var id: String
    public var sequence: UInt64?
    public var sender: String?
    public var own: Bool
    public var kind: Kind
    public var text: String
    public var delivery: Delivery
    public var epoch: UInt64?

    public init(id: String, sequence: UInt64?, sender: String?, own: Bool, kind: Kind, text: String, delivery: Delivery, epoch: UInt64?) {
        self.id = id
        self.sequence = sequence
        self.sender = sender
        self.own = own
        self.kind = kind
        self.text = text
        self.delivery = delivery
        self.epoch = epoch
    }
}

/// The JSON ChatStore: circles.json and one `<CircleID>.messages.json` per
/// Circle, each written atomically.
public final class ChatArchive: ChatStore, @unchecked Sendable {
    public let directory: URL
    private let lock = NSLock()

    public init(directory: URL) throws {
        self.directory = directory
        try CircleStorage.prepare(directory)
    }

    // MARK: Circles

    private var circlesFile: URL { directory.appendingPathComponent("circles.json") }

    public func records() -> [CircleRecord] {
        lock.withLock { (try? read([CircleRecord].self, circlesFile)) ?? [] }
    }

    public func record(formationID: String) -> CircleRecord? {
        records().first { $0.formationID == formationID }
    }

    /// Inserts or replaces the record with the same FormationID.
    public func save(_ record: CircleRecord) throws {
        try lock.withLock {
            var all = (try? read([CircleRecord].self, circlesFile)) ?? []
            if let i = all.firstIndex(where: { $0.formationID == record.formationID }) { all[i] = record } else { all.append(record) }
            try write(all, circlesFile)
        }
    }

    public func remove(formationID: String) throws {
        try lock.withLock {
            let all = ((try? read([CircleRecord].self, circlesFile)) ?? []).filter { $0.formationID != formationID }
            try write(all, circlesFile)
        }
    }

    // MARK: Messages

    private func messagesFile(_ circleID: String) -> URL { directory.appendingPathComponent("\(circleID).messages.json") }

    public func messages(circleID: String) -> [ChatMessage] {
        lock.withLock { (try? read([ChatMessage].self, messagesFile(circleID))) ?? [] }
    }

    /// Applies `change` to the Circle's messages and writes them atomically.
    public func updateMessages<T>(circleID: String, _ change: (inout [ChatMessage]) throws -> T) throws -> T {
        try lock.withLock {
            let file = messagesFile(circleID)
            var all = (try? read([ChatMessage].self, file)) ?? []
            let result = try change(&all)
            try write(all, file)
            return result
        }
    }

    public func apply(_ changes: [ChatStoreChange], circleID: String) throws {
        try updateMessages(circleID: circleID) { ChatStoreChange.apply(changes, to: &$0) }
    }

    public func eraseMessages(circleID: String) throws {
        try lock.withLock {
            let file = messagesFile(circleID)
            if FileManager.default.fileExists(atPath: file.path) { try FileManager.default.removeItem(at: file) }
        }
    }

    // MARK: Files

    private func read<T: Decodable>(_ type: T.Type, _ url: URL) throws -> T {
        try JSONDecoder().decode(type, from: Data(contentsOf: url))
    }

    private func write<T: Encodable>(_ value: T, _ url: URL) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        #if os(iOS)
        try encoder.encode(value).write(to: url, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        #else
        try encoder.encode(value).write(to: url, options: .atomic)
        #endif
    }
}
