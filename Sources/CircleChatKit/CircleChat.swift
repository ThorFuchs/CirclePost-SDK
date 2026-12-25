// The chat of one active Circle: Pull and archive, send with the own echo as
// the only proof of storage, Leave. Every operation runs alone (one at a
// time per Circle), so a Pull never interleaves with a send's prepare.
import CirclePost
import Foundation

/// What the last refresh found.
public struct ChatState: Equatable, Sendable {
    public var closed: Bool
    /// A sticky engine block (retention gap, policy): nothing more is read or sent.
    public var blocked: String?
    /// An own record is still pending (unknown outcome); retried on refresh.
    public var pending: Bool
    /// Earliest UTC second the pending record may be sent again.
    public var retryAfter: UInt64?
    public var leaving: Bool
    /// Records are missing from this chat and cannot be read any more. Show
    /// it also when the Circle is closed (CP-MLS-001 §9).
    public var historyIncomplete: Bool
}

/// The chat of one active Circle: read and store, send, leave.
///
/// The operations run one after the other.
public actor CircleChat {
    public let member: CircleMember
    public let store: any ChatStore
    public nonisolated var circleID: String { member.circleID.text }
    /// How often a message is prepared again after a head change.
    public static let maxAttempts = 3

    private let clock: @Sendable () -> UInt64
    private var retryAfter: UInt64?
    private var locked = false
    private var waiters: [CheckedContinuation<Void, Never>] = []

    public init(member: CircleMember, store: any ChatStore, clock: @escaping @Sendable () -> UInt64 = { UInt64(Date().timeIntervalSince1970) }) {
        self.member = member
        self.store = store
        self.clock = clock
    }

    public func messages() async throws -> [ChatMessage] {
        try await store.messages(circleID: circleID)
    }

    /// Resends a pending record when due, pulls to the head and archives
    /// every new event.
    @discardableResult
    public func refresh() async throws -> ChatState {
        await acquire()
        defer { release() }
        let session = try member.session()
        do {
            try await resumeIfDue(session)
            _ = try await session.pull()
        } catch {
            try? await archiveEvents(session)
            throw error
        }
        try await archiveEvents(session)
        return try state()
    }

    /// Stores the text as not sent, then sends it; a record that lost the head
    /// to another one is prepared again, at most `maxAttempts` times.
    public func send(_ text: String) async throws {
        let payload = try ChatPayload.encode(text)
        await acquire()
        defer { release() }
        let intent = UUID().uuidString.lowercased()
        try await store.apply([.append(ChatMessage(id: intent, sequence: nil, sender: member.memberID.text, own: true, kind: .text,
                                                   text: text, delivery: .notSent, epoch: nil))], circleID: circleID)
        try await deliver(payload, intent: intent, session: try member.session())
    }

    /// Sends an own message again for which no attempt succeeded
    /// (`notSent`, `failed`). It stays the same message. Does nothing while an
    /// attempt may still succeed, or after one has.
    public func sendAgain(_ id: String) async throws {
        await acquire()
        defer { release() }
        let session = try member.session()
        try await archiveEvents(session)
        guard let message = try await store.messages(circleID: circleID).first(where: { $0.id == id && $0.own })
        else { throw ChatDeviceError.unknownMessage(id) }
        switch message.delivery {
        case .sending, .stored: return
        case .notSent, .failed: try await deliver(try ChatPayload.encode(message.text), intent: id, session: session)
        }
    }

    private func deliver(_ payload: Data, intent: String, session: CircleSession) async throws {
        do {
            try await resumeIfDue(session, force: true)
            try await sendAttempts(payload, intent: intent, session: session)
        } catch {
            try? await archiveEvents(session)
            throw error
        }
        try? await archiveEvents(session)
    }

    private func sendAttempts(_ payload: Data, intent: String, session: CircleSession) async throws {
        for _ in 0..<Self.maxAttempts {
            switch try await session.send(payload, intentRef: intent) {
            case .accepted:
                retryAfter = nil
                return
            case .notAccepted:
                try await archiveEvents(session)
                continue
            case let .pending(_, _, after):
                retryAfter = after.map { clock() + $0 }
                return
            }
        }
    }

    /// Leaves the Circle (CP-CL-001); the chat stays readable.
    public func leave() async throws -> LeaveOutcome {
        await acquire()
        defer { release() }
        let outcome = try await member.leave()
        let session = try member.session()
        try? await archiveEvents(session)
        return outcome
    }

    public func state() throws -> ChatState {
        let status = try member.engine.status(circleId: circleID)
        return ChatState(closed: status.phase == .closed, blocked: status.blocked, pending: status.pending != nil,
                         retryAfter: retryAfter, leaving: status.leaving, historyIncomplete: status.historyIncomplete)
    }

    // MARK: -

    private func resumeIfDue(_ session: CircleSession, force: Bool = false) async throws {
        guard try member.engine.status(circleId: circleID).pending != nil else { return }
        if !force, let due = retryAfter, due > clock() { return }
        switch try await session.resumePending() {
        case let .pending(_, _, after)?: retryAfter = after.map { clock() + $0 }
        default: retryAfter = nil
        }
    }

    /// Archives the engine's events, acknowledges them, and brings the
    /// delivery state of the own messages in line with the engine.
    private func archiveEvents(_ session: CircleSession) async throws {
        try await archiveNewEvents(session)
        // The engine's durable state decides, not the way a send ended: it
        // is right after an error, a crash and a later resolution as well.
        var changes: [ChatStoreChange] = []
        for message in try await store.messages(circleID: circleID) where message.own && message.delivery != .stored {
            switch try session.intentState(message.id) {
            case let .accepted(_, sequence):
                changes.append(.ownEcho(intent: message.id, sequence: sequence, epoch: message.epoch))
            case let state:
                let delivery = ChatMessage.Delivery(state)
                if delivery != message.delivery { changes.append(.setDelivery(id: message.id, delivery)) }
            }
        }
        if !changes.isEmpty { try await store.apply(changes, circleID: circleID) }
    }

    private func archiveNewEvents(_ session: CircleSession) async throws {
        let events = try session.events()
        guard let last = events.last else { return }
        var changes: [ChatStoreChange] = []
        for event in events {
            switch event.kind {
            case .application:
                let text = event.plaintext.flatMap(ChatPayload.decode)
                changes.append(.append(ChatMessage(
                    id: event.messageId ?? "seq-\(event.sequence)", sequence: event.sequence, sender: event.senderMemberId,
                    own: false, kind: text == nil ? .unsupported : .text, text: text ?? "", delivery: .stored, epoch: event.epoch)))
            case .ownEcho:
                if let intent = event.intentRef { changes.append(.ownEcho(intent: intent, sequence: event.sequence, epoch: event.epoch)) }
            case .peerCommit, .attemptNotAccepted:
                continue // The engine keeps the outcome of the attempt.
            }
        }
        if !changes.isEmpty { try await store.apply(changes, circleID: circleID) }
        try session.acknowledge(through: last.sequence)
    }

    private func acquire() async {
        if !locked { locked = true; return }
        await withCheckedContinuation { waiters.append($0) }
    }

    private func release() {
        if waiters.isEmpty { locked = false } else { waiters.removeFirst().resume() }
    }
}
