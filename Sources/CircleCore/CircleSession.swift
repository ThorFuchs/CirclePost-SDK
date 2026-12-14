// Core/Pull for one active Circle (CP-0001 §6, CP-AP-001 §9, CP-MLS-001).
// Since S16b-2b (SDK-D21 §3.6) every decision runs in the Rust core's
// session machine over the FFI (`CoreSessionDriver`): it prepares, signs
// (through the Swift key), checks and integrates; Swift only moves the
// prepared requests over the client's transport. Pull is authoritative: the own record counts as sent only once its exact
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

    /// Runs one command in the core. The core session holds no state between
    /// commands (the engine is durable), so each command gets a fresh one.
    private func run(_ command: SessionCommand, next: CircleSDK.AuthorizationKey? = nil) async throws -> SessionCompletion {
        let driver = try CoreSessionDriver(
            engine: engine, origin: client.origin, circleID: circleID, memberID: credential.memberID,
            transport: client.transport, clock: clock)
        do {
            return try await driver.run(
                command, signer: AuthorizationKeySigner(credential.key), next: next.map(AuthorizationKeySigner.init))
        } catch let error as SessionException {
            throw Self.translate(error)
        }
    }

    // MARK: - Pull

    /// Fetches every entry after the local cursor up to the head observed by
    /// the provider and hands them to the engine strictly in order. A closed
    /// log closes the engine at the final head; `circlepost.cursor_expired` with a
    /// floor beyond the next sequence is a retention gap and blocks the
    /// engine at its durable cursor (CP-MLS-001: no skip).
    @discardableResult
    public func pull() async throws -> PullResult {
        guard case let .pulled(integrated, cursor, headAtRead, blocked, closedAt) = try await run(.pull) else {
            throw CirclePostError.inconsistentResponse("the core answered Pull with another completion")
        }
        return PullResult(integrated: Int(integrated), cursor: cursor, headAtRead: headAtRead, blocked: blocked, closedAt: closedAt)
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
        try Self.sent(try await run(.send(plaintext: plaintext, intentRef: intentRef)))
    }

    /// Pulls to the head, prepares an empty-proposal self-update Commit and
    /// sends it once. The new epoch applies when its own echo is integrated.
    public func selfUpdate() async throws -> SendOutcome {
        try Self.sent(try await run(.selfUpdate))
    }

    /// Sends the unresolved prepared record again, exactly as prepared
    /// (same MessageID, atHead and bytes; a fresh HTTP proof). `nil` when no
    /// record is pending.
    public func resumePending() async throws -> SendOutcome? {
        let completion = try await run(.resumePending)
        if case .nothingPending = completion { return nil }
        return try Self.sent(completion)
    }

    private static func sent(_ completion: SessionCompletion) throws -> SendOutcome {
        switch completion {
        case let .sent(.accepted(messageID, sequence)): return .accepted(messageID: messageID, sequence: sequence)
        case let .sent(.notAccepted(messageID)): return .notAccepted(messageID: messageID)
        case let .sent(.pending(messageID, reason, retryAfter)): return .pending(messageID: messageID, reason: reason, retryAfter: retryAfter)
        default: throw CirclePostError.inconsistentResponse("the core answered a send with \(completion)")
        }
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
        switch try await run(.leave) {
        case let .left(closedAt, finalHead, departedAt, receiptExpiresAt):
            return .left(try LeaveReceipt(json: .object([
                "circleID": .string(circleID.text),
                "memberID": .string(credential.memberID.text),
                "state": .string("closed"),
                "closedAt": .integer(closedAt),
                "finalHead": .string(String(finalHead)),
                "departedAt": .integer(departedAt),
                "receiptExpiresAt": .integer(receiptExpiresAt),
            ])))
        case let .leavePending(reason, retryAfter):
            return .pending(reason: reason, retryAfter: retryAfter)
        case let other:
            throw CirclePostError.inconsistentResponse("the core answered Leave with \(other)")
        }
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
        let completion = try await run(.rotateKey(newPublicKey: newKey.privateKey.publicKey.rawRepresentation), next: newKey)
        guard case let .rotated(newKeyID) = completion, newKeyID == newKey.keyID.text else {
            throw CirclePostError.inconsistentResponse("rotation not confirmed: \(completion)")
        }
        return MemberCredential(memberID: credential.memberID, key: newKey)
    }

    // MARK: - Errors

    /// The core's errors as this module and CircleSDK name them.
    static func translate(_ error: SessionException) -> Error {
        switch error {
        case let .PendingRecord(messageID): CircleSessionError.pendingRecord(messageID: messageID)
        case let .Refused(httpStatus, code): CircleSessionError.refused(httpStatus: Int(httpStatus), code: code)
        case let .Blocked(reason): CircleSessionError.blocked(reason)
        case let .Closed(finalHead): CircleSessionError.closed(finalHead: finalHead)
        case .Leaving: CircleSessionError.leaving
        case let .RotationExpired(newKeyID): CircleSessionError.rotationExpired(newKeyID: newKeyID)
        case let .CirclePost(_, failure, _): circlePostError(failure)
        case .Busy, .MissingNewKey, .Engine, .InvalidInput: error
        }
    }

    static func circlePostError(_ failure: CirclePostFailure) -> Error {
        switch failure {
        case let .problem(p, retryAfter):
            var members: [String: JSONValue] = [
                "type": .string(p.problemType), "title": .string(p.title),
                "status": .integer(UInt64(p.status)), "code": .string(p.code),
            ]
            if let detail = p.detail { members["detail"] = .string(detail) }
            if let requestID = p.requestId { members["requestID"] = .string(requestID) }
            if let v = p.requestedCursor { members["requestedCursor"] = .string(String(v)) }
            if let v = p.retentionFloor { members["retentionFloor"] = .string(String(v)) }
            if let v = p.head { members["head"] = .string(String(v)) }
            // The core already checked the problem; a refusal here would be a
            // contract mismatch between the two readers.
            guard let problem = try? Problem(json: .object(members)) else {
                return CirclePostError.untrustedResponse("problem \(p.status) \(p.code)")
            }
            return CirclePostError.problem(problem, retryAfterSeconds: retryAfter)
        case let .untrustedResponse(reason): return CirclePostError.untrustedResponse(reason)
        case let .transport(failure):
            let transport: TransportError = switch failure {
            case let .network(message): .network(message)
            case let .responseTooLarge(limit): .responseTooLarge(limit: Int(clamping: limit))
            case .responseHeadersTooLarge: .responseHeadersTooLarge
            case let .invalidRequest(message): .invalidRequest(message)
            }
            return CirclePostError.transport(transport)
        case let .inconsistentResponse(reason): return CirclePostError.inconsistentResponse(reason)
        case let .invalidRequest(reason): return CirclePostError.invalidRequest(reason)
        case let .circleIdConflict(pinned, received):
            guard let pinned = try? CircleID(pinned), let received = try? CircleID(received) else {
                return CirclePostError.inconsistentResponse("CircleID conflict: \(pinned), \(received)")
            }
            return CirclePostError.circleIDConflict(pinned: pinned, received: received)
        }
    }
}
