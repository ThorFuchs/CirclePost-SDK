// Core/Pull for one active Circle (CP-0001 §6, CP-AP-001 §9, CP-MLS-001):
// the circlepost-mls core prepares and integrates records, CirclePostClient moves them.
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
    /// Another record took the slot (`circlepost.head_changed`, resolved by Pull).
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
    /// Set when processing stopped at a sticky block (CP-MLS-001 §5), a
    /// retention gap included.
    public let blocked: String?
    /// Set once the log reported closure (CP-CL-001); the head is then the
    /// final head and Pull drains to it.
    public var closedAt: UInt64? = nil
}

/// Outcome of a Leave attempt (CP-CL-001).
public enum LeaveOutcome: Equatable, Sendable {
    /// The provider closed the Circle (or returned the original receipt on
    /// an exact retry). The engine is closed at `receipt.finalHead`.
    case left(LeaveReceipt)
    /// The outcome is unknown. The leave intent stays durable and sends stay
    /// suspended; call `leave()` again (same key, fresh proof) before
    /// `receiptExpiresAt` to obtain the original receipt.
    case pending(reason: String, retryAfter: UInt64?)
}

public enum CircleSessionError: Error, Equatable {
    /// A pending record exists; resolve it first (`resumePending()` or Pull).
    case pendingRecord(messageID: String)
    /// The provider answered a send with a problem that is not a
    /// retryable or head-change outcome.
    case refused(httpStatus: Int, code: String)
    /// The engine is blocked; no further records are processed or sent.
    case blocked(String)
    /// The Circle is closed (CP-CL-001): no record can be stored any more.
    case closed(finalHead: UInt64?)
    /// A leave intent is durable: sends and key rotation stay suspended.
    case leaving
    /// The pending rotation to this key expired before confirmation
    /// (CP-KL-001, 3600 s). The old key stays active; the retained key is
    /// spent and must not be used again: rotate to a fresh key.
    case rotationExpired(newKeyID: String)
}

/// One member's Core/Pull session for one Circle.
public struct CircleSession: Sendable {
    public let engine: CircleMls
    public let client: CirclePostClient
    public let credential: MemberCredential
    public let circleID: CircleID
    let clock: @Sendable () -> UInt64

    public init(
        engine: CircleMls,
        client: CirclePostClient,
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

    /// The same session with another authorization credential (after a key
    /// rotation).
    public func with(credential: MemberCredential) -> CircleSession {
        CircleSession(engine: engine, client: client, credential: credential, circleID: circleID, clock: clock)
    }

    // MARK: - Pull

    /// Fetches every entry after the local cursor up to the head observed by
    /// the provider and hands them to the engine strictly in order. A closed
    /// log closes the engine at the final head; `circlepost.cursor_expired` with a
    /// floor beyond the next sequence is a retention gap and blocks the
    /// engine at its durable cursor (CP-MLS-001: no skip).
    @discardableResult
    public func pull() async throws -> PullResult {
        var integrated = 0
        var headAtRead: UInt64 = 0
        var closedAt: UInt64?
        while true {
            let status = try engine.status(circleId: circleID.text)
            if let blocked = status.blocked {
                return PullResult(integrated: integrated, cursor: status.cursor, headAtRead: headAtRead, blocked: blocked, closedAt: closedAt)
            }
            // A drained closed Circle has nothing left to read; after the
            // own Leave the provider no longer serves this Member at all.
            if status.phase == .closed, let finalHead = status.finalHead, status.cursor == finalHead {
                return PullResult(integrated: integrated, cursor: status.cursor, headAtRead: max(headAtRead, finalHead), blocked: nil, closedAt: closedAt)
            }
            let page: MessagePage
            do {
                page = try await client.fetch(circleID, after: status.cursor, as: credential)
            } catch let CirclePostError.problem(problem, _) where problem.code == "circlepost.cursor_expired" {
                guard let floor = problem.retentionFloor, floor > status.cursor + 1 else { throw CirclePostError.problem(problem, retryAfterSeconds: nil) }
                try engine.markGap(circleId: circleID.text, retentionFloor: floor)
                continue
            }
            headAtRead = page.headAtRead
            if page.stateAtRead == .closed {
                closedAt = page.closedAt
                // Idempotent for the same final head; a different one is a
                // provider contradiction and surfaces as an engine error.
                try engine.markClosed(circleId: circleID.text, finalHead: page.headAtRead)
            }
            for message in page.messages {
                let outcome = try engine.receive(circleId: circleID.text, entry: LogEntry(
                    sequence: message.sequence,
                    senderMemberId: message.senderMemberID.text,
                    messageId: message.messageID.text,
                    payload: message.payload))
                if case let .blocked(reason, detail) = outcome {
                    let cursor = try engine.status(circleId: circleID.text).cursor
                    return PullResult(integrated: integrated, cursor: cursor, headAtRead: headAtRead, blocked: "\(reason): \(detail)", closedAt: closedAt)
                }
                integrated += 1
            }
            if !page.hasMore || page.messages.isEmpty {
                let cursor = try engine.status(circleId: circleID.text).cursor
                return PullResult(integrated: integrated, cursor: cursor, headAtRead: headAtRead, blocked: nil, closedAt: closedAt)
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
        let status = try engine.status(circleId: circleID.text)
        if status.leaving { throw CircleSessionError.leaving }
        if let pending = status.pending {
            throw CircleSessionError.pendingRecord(messageID: pending.messageId)
        }
        let pulled = try await pull()
        if let blocked = pulled.blocked { throw CircleSessionError.blocked(blocked) }
        let afterPull = try engine.status(circleId: circleID.text)
        if afterPull.phase == .closed { throw CircleSessionError.closed(finalHead: afterPull.finalHead) }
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
        } catch let CirclePostError.problem(problem, retryAfter) {
            switch (problem.status, problem.code) {
            case (409, "circlepost.head_changed"):
                // The slot is taken. Pull integrates the winner, which
                // resolves the own record as not accepted.
                let pulled = try await pull()
                if let blocked = pulled.blocked { throw CircleSessionError.blocked(blocked) }
                if try engine.pendingRecord(circleId: circleID.text)?.messageId == record.messageId {
                    return .pending(messageID: record.messageId, reason: "head changed; awaiting the log", retryAfter: nil)
                }
                return .notAccepted(messageID: record.messageId)
            case (503, _), (429, "circlepost.rate_limited"):
                return .pending(messageID: record.messageId, reason: problem.code, retryAfter: retryAfter)
            case (410, "circlepost.circle_closed"):
                // Closed before this record was stored: Pull drains to the
                // final head; the record can never be accepted.
                let pulled = try await pull()
                if let blocked = pulled.blocked { throw CircleSessionError.blocked(blocked) }
                throw CircleSessionError.closed(finalHead: try engine.status(circleId: circleID.text).finalHead)
            default:
                throw CircleSessionError.refused(httpStatus: problem.status, code: problem.code)
            }
        } catch let error as CirclePostError where error.outcomeUnknown {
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

    // MARK: - Leave and closure (CP-CL-001)

    /// Leaves the Circle, closing it for every Member. The leave intent is
    /// made durable first, so sends and rotation stay suspended across a
    /// crash; an unknown outcome is resolved by calling `leave()` again,
    /// which returns the provider's original receipt. The session drains
    /// to the head first: once departed, this Member can only replay its
    /// receipt. Records stored after that read but before the Leave
    /// (`receipt.finalHead` beyond the cursor) can no longer be read; such
    /// a Circle is erased with `erase(abandon: true)`.
    public func leave() async throws -> LeaveOutcome {
        try engine.beginLeave(circleId: circleID.text)
        if try engine.status(circleId: circleID.text).blocked == nil {
            _ = try? await pull()
        }
        let receipt: LeaveReceipt
        do {
            receipt = try await client.leave(circleID, as: credential)
        } catch let CirclePostError.problem(problem, retryAfter) where problem.status == 503 || problem.code == "circlepost.rate_limited" {
            return .pending(reason: problem.code, retryAfter: retryAfter)
        } catch let error as CirclePostError where error.outcomeUnknown {
            return .pending(reason: String(describing: error), retryAfter: nil)
        }
        try engine.markClosed(circleId: circleID.text, finalHead: receipt.finalHead)
        return .left(receipt)
    }

    /// Erases the live MLS state once the closed Circle is drained, or, with
    /// `abandon`, at any point (retention gap, blocked Circle). Unacknowledged
    /// app events are kept.
    public func erase(abandon: Bool = false) throws {
        try engine.erase(circleId: circleID.text, abandon: abandon)
    }

    // MARK: - Authorization key rotation (CP-KL-001)

    /// Rotates this Member's authorization key in two phases. `retain` must
    /// durably and securely store `newKey` before Phase 1 is sent; after a
    /// crash or unknown outcome call again with the retained key (an exact
    /// pending retry). Returns the credential to use from now on; the old
    /// key is refused by the provider once confirmed.
    public func rotateAuthorizationKey(
        to newKey: CircleSDK.AuthorizationKey = .generate(),
        retain: (CircleSDK.AuthorizationKey) throws -> Void
    ) async throws -> MemberCredential {
        let status = try engine.status(circleId: circleID.text)
        if status.leaving { throw CircleSessionError.leaving }
        if status.phase == .closed { throw CircleSessionError.closed(finalHead: status.finalHead) }
        try retain(newKey)
        let body = Data(#"{"algorithm":"ed25519","publicKey":"\#(newKey.publicKeyBase64URL)"}"#.utf8)
        let next = MemberCredential(memberID: credential.memberID, key: newKey)
        do {
            let pending = try await client.registerKeyRotation(circleID, newKeyID: newKey.keyID, body: body, as: credential)
            guard pending.oldKeyID == credential.key.keyID else {
                throw CirclePostError.inconsistentResponse("rotation of another key")
            }
        } catch let CirclePostError.problem(problem, _)
            where problem.code == "circlepost.authorization_key_inactive" || problem.code == "circlepost.authorization_key_rotation_conflict" {
            // An earlier attempt may already have confirmed: the old key is
            // then retired, and confirming with the new key replays the
            // confirmed status (CP-KL-001 confirmed retry). A conflict for a
            // retained key means it is already known to the provider: the
            // confirmation tells whether it is confirmed or expired.
        }
        let confirmed: AuthorizationKeyRotationStatus
        do {
            confirmed = try await client.confirmKeyRotation(circleID, as: next)
        } catch let CirclePostError.problem(problem, _) where problem.code == "circlepost.authorization_key_rotation_expired" {
            throw CircleSessionError.rotationExpired(newKeyID: newKey.keyID.text)
        }
        guard confirmed.state == .confirmed else {
            throw CirclePostError.inconsistentResponse("rotation not confirmed: \(confirmed.state)")
        }
        return next
    }
}
