// The app's own record of Circles and messages, behind one protocol so that a
// platform can choose its storage: the JSON ChatArchive (iOS, tests) or the
// SQLite store in CircleChatSQLite (macOS, Linux). Message changes come as one
// atomic batch, so a chat acknowledges engine events only after the batch
// that archives them is durable.
import Foundation

/// One change to a Circle's messages.
public enum ChatStoreChange: Equatable, Sendable {
    /// Appends `message`, unless a message with the same id, or a message
    /// with the same log sequence, is already there.
    case append(ChatMessage)
    /// Integrates the own echo of the message with intent reference `intent`:
    /// its log sequence and epoch, delivery `stored`. No effect if unknown.
    case ownEcho(intent: String, sequence: UInt64, epoch: UInt64?)
    /// Sets the delivery state of the message `id`. No effect if unknown.
    case setDelivery(id: String, ChatMessage.Delivery)

    /// The one definition of what a batch does; every store applies it.
    public static func apply(_ changes: [ChatStoreChange], to messages: inout [ChatMessage]) {
        for change in changes {
            switch change {
            case let .append(message):
                if messages.contains(where: { $0.id == message.id }) { continue }
                if let sequence = message.sequence, messages.contains(where: { $0.sequence == sequence }) { continue }
                messages.append(message)
            case let .ownEcho(intent, sequence, epoch):
                if let i = messages.firstIndex(where: { $0.own && $0.id == intent }) {
                    messages[i].sequence = sequence
                    messages[i].delivery = .stored
                    messages[i].epoch = epoch
                }
            case let .setDelivery(id, delivery):
                if let i = messages.firstIndex(where: { $0.id == id }) { messages[i].delivery = delivery }
            }
        }
    }
}

/// Durable app storage of one profile's Circle records and messages.
/// Messages keep their insertion order.
public protocol ChatStore: Sendable {
    func records() async throws -> [CircleRecord]
    func record(formationID: String) async throws -> CircleRecord?
    /// Inserts or replaces the record with this FormationID.
    func save(_ record: CircleRecord) async throws
    func remove(formationID: String) async throws
    func messages(circleID: String) async throws -> [ChatMessage]
    /// Applies `changes` in order, atomically: all of them are durable when
    /// this returns, or none.
    func apply(_ changes: [ChatStoreChange], circleID: String) async throws
    func eraseMessages(circleID: String) async throws
}
