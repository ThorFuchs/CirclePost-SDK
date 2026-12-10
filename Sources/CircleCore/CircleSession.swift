// Core/Pull for one active Circle (CDA-0001 §6, CDA-AP-001 §9, CDA-MLS-001):
// the circle-mls core prepares and integrates records, CDAClient moves them.
// Pull is authoritative: the own record counts as sent only once its exact
// echo is integrated from the log. The session never retargets a prepared
// record and never resubmits it with different bytes, MessageID or atHead.
import CircleMLS
import CircleSDK
import Foundation

/// Outcome of one send attempt of a prepared record.
public enum SendOutcome: Equatable, Sendable {
    /// The provider stored the record at `sequence` and its own echo has been
    /// integrated from the log.
    case accepted(messageID: String, sequence: UInt64)
    /// Another record took the slot (`cda.head_changed`, resolved by Pull).
    /// The record is void; prepare a new one for the same intent if wanted.
    case notAccepted(messageID: String)
    /// The outcome is unknown (transport, 503, 429). The record stays
    /// pending; `resumePending()` sends exactly the same request again.
    case pending(messageID: String, reason: String, retryAfter: UInt64?)
}

/// Result of one Pull to the head observed by the provider.
public struct PullResult: Equatable, Sendable {
    /// Entries integrated by this Pull.
    public let integrated: Int
    /// The local cursor afterwards.
    public let cursor: UInt64
    /// The provider's head at the last read.
    public let headAtRead: UInt64
    /// Set when processing stopped at a sticky block (CDA-MLS-001 §5).
    public let blocked: String?
}

public enum CircleSessionError: Error, Equatable {
    /// A pending record exists; resolve it first (`resumePending()` or Pull).
    case pendingRecord(messageID: String)
    /// The provider answered a send with a problem that is not a
    /// retryable or head-change outcome.
    case refused(httpStatus: Int, code: String)
    /// The engine is blocked; no further records are processed or sent.
    case blocked(String)
}

/// One member's Core/Pull session for one Circle.
public struct CircleSession: Sendable {
    public let engine: CircleMls
    public let client: CDAClient
    public let credential: MemberCredential
    public let circleID: CircleID
    let clock: @Sendable () -> UInt64

    public init(
        engine: CircleMls,
        client: CDAClient,
        credential: MemberCredential,
        circleID: CircleID,
        clock: @escaping @Sendable () -> UInt64 = { UInt64(Date().timeIntervalSince1970) }
    ) {
        self.engine = engine
        self.client = client
        self.credential = credential
        self.circleID = circleID
        self.clock = clock
    }

    // MARK: - Pull

    /// Fetches every entry after the local cursor up to the head observed by
    /// the provider and hands them to the engine strictly in order.
    @discardableResult
    public func pull() async throws -> PullResult {
        var integrated = 0
        var headAtRead: UInt64 = 0
        while true {
            let status = try engine.status(circleId: circleID.text)
            if let blocked = status.blocked {
                return PullResult(integrated: integrated, cursor: status.cursor, headAtRead: headAtRead, blocked: blocked)
            }
            let page = try await client.fetch(circleID, after: status.cursor, as: credential)
            headAtRead = page.headAtRead
            for message in page.messages {
                let outcome = try engine.receive(circleId: circleID.text, entry: LogEntry(
                    sequence: message.sequence,
                    senderMemberId: message.senderMemberID.text,
                    messageId: message.messageID.text,
                    payload: message.payload))
                if case let .blocked(reason, detail) = outcome {
                    let cursor = try engine.status(circleId: circleID.text).cursor
                    return PullResult(integrated: integrated, cursor: cursor, headAtRead: headAtRead, blocked: "\(reason): \(detail)")
                }
                integrated += 1
            }
            if !page.hasMore || page.messages.isEmpty {
                let cursor = try engine.status(circleId: circleID.text).cursor
                return PullResult(integrated: integrated, cursor: cursor, headAtRead: headAtRead, blocked: nil)
            }
        }
    }

    /// The engine's unacknowledged app events in log order.
    public func events() throws -> [CircleEvent] {
        try engine.events(circleId: circleID.text)
    }

    /// Confirms that the app has durably integrated every event through `sequence`.
    public func acknowledge(through sequence: UInt64) throws {
        try engine.acknowledgeEvents(circleId: circleID.text, throughSequence: sequence)
    }

    // MARK: - Send

    /// Pulls to the head, prepares one application record at that head and
    /// sends it once.
    public func send(_ plaintext: Data, intentRef: String? = nil) async throws -> SendOutcome {
        try await prepareAndSend { atHead, messageID in
            try engine.prepareApplication(
                circleId: circleID.text, atHead: atHead, messageId: messageID, plaintext: plaintext, intentRef: intentRef)
        }
    }

    /// Pulls to the head, prepares an empty-proposal self-update Commit and
    /// sends it once. The new epoch applies when its own echo is integrated.
    public func selfUpdate() async throws -> SendOutcome {
        try await prepareAndSend { atHead, messageID in
            try engine.prepareSelfUpdate(circleId: circleID.text, atHead: atHead, messageId: messageID)
        }
    }

    /// Sends the unresolved prepared record again, exactly as prepared
    /// (same MessageID, atHead and bytes; a fresh HTTP proof). `nil` when no
    /// record is pending.
    public func resumePending() async throws -> SendOutcome? {
        guard let record = try engine.pendingRecord(circleId: circleID.text), !record.cancelled else { return nil }
        return try await transmit(record)
    }

    private func prepareAndSend(_ prepare: (UInt64, String) throws -> PreparedRecord) async throws -> SendOutcome {
        if let pending = try engine.pendingRecord(circleId: circleID.text) {
            throw CircleSessionError.pendingRecord(messageID: pending.messageId)
        }
        let pulled = try await pull()
        if let blocked = pulled.blocked { throw CircleSessionError.blocked(blocked) }
        let messageID = try MessageID(issuedAt: clock())
        let record = try prepare(pulled.cursor, messageID.text)
        return try await transmit(record)
    }

    private func transmit(_ record: PreparedRecord) async throws -> SendOutcome {
        let messageID = try MessageID(record.messageId)
        let sequence: UInt64
        do {
            let result = try await client.append(
                circleID, atHead: record.atHead, messageID: messageID, payload: record.bytes, as: credential)
            try engine.recordReceipt(
                circleId: circleID.text, messageId: record.messageId,
                sequence: result.receipt.sequence, digest: result.receipt.payloadDigest.sha256)
            sequence = result.receipt.sequence
        } catch let CDAError.problem(problem, retryAfter) {
            switch (problem.status, problem.code) {
            case (409, "cda.head_changed"):
                // The slot is taken. Pull integrates the winner, which
                // resolves the own record as not accepted.
                let pulled = try await pull()
                if let blocked = pulled.blocked { throw CircleSessionError.blocked(blocked) }
                if try engine.pendingRecord(circleId: circleID.text)?.messageId == record.messageId {
                    return .pending(messageID: record.messageId, reason: "head changed; awaiting the log", retryAfter: nil)
                }
                return .notAccepted(messageID: record.messageId)
            case (503, _), (429, "cda.rate_limited"):
                return .pending(messageID: record.messageId, reason: problem.code, retryAfter: retryAfter)
            default:
                throw CircleSessionError.refused(httpStatus: problem.status, code: problem.code)
            }
        } catch let error as CDAError where error.outcomeUnknown {
            return .pending(messageID: record.messageId, reason: String(describing: error), retryAfter: nil)
        }
        // Stored. Only the integrated own echo makes it final.
        let pulled = try await pull()
        if let blocked = pulled.blocked { throw CircleSessionError.blocked(blocked) }
        guard try engine.pendingRecord(circleId: circleID.text) == nil else {
            return .pending(messageID: record.messageId, reason: "own echo not yet integrated", retryAfter: nil)
        }
        return .accepted(messageID: record.messageId, sequence: sequence)
    }
}
