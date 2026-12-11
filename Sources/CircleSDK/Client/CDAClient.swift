import Crypto
import Foundation

/// A Member's Circle-scoped authorization credential.
public struct MemberCredential: Sendable {
    public let memberID: MemberID
    public let key: AuthorizationKey

    public init(memberID: MemberID, key: AuthorizationKey) {
        self.memberID = memberID
        self.key = key
    }
}

/// Result of an Append: the provider's receipt and whether this request
/// created the message (201) or replayed an earlier identical Append (200).
public struct AppendResult: Sendable, Equatable {
    public let receipt: AppendReceipt
    public let created: Bool
}

/// Result of an operation returning `CircleStatus`, with its HTTP status
/// (provision: 201 created / 200 replay; activation: 202 still pending / 200).
public struct CircleStatusResult: Sendable, Equatable {
    public let status: CircleStatus
    public let httpStatus: Int
}

/// Typed CDA V1 client for one pinned provider origin.
///
/// Each call signs a fresh request (new nonce), sends it once and validates the
/// response against the operation's wire contract and the request it answers.
/// The client never retries: after `CDAError.outcomeUnknown` the caller retries
/// explicitly, and an Append retry MUST reuse the same MessageID, payload and
/// atHead (CDA-AP-001 §9). A `Retry-After` hint is surfaced on
/// `CDAError.problem` for the caller's backoff policy.
public struct CDAClient: Sendable {
    public let origin: ProviderOrigin
    let transport: any CDATransport
    let signer: RequestSigner
    let clock: @Sendable () -> Int64
    let signatureLifetime: Int64

    public init(
        origin: ProviderOrigin,
        transport: any CDATransport = URLSessionTransport(),
        signatureLifetime: Int64 = 300,
        clock: @escaping @Sendable () -> Int64 = { Int64(Date().timeIntervalSince1970) }
    ) {
        self.origin = origin
        self.transport = transport
        self.signer = RequestSigner()
        self.clock = clock
        self.signatureLifetime = signatureLifetime
    }

    // MARK: - Generic exchange

    /// Prepares the exact request for an operation: unsigned discovery, or a
    /// signed protected request with a fresh nonce.
    public func prepare(_ operation: CDAOperation, as credential: MemberCredential?) throws -> SignedRequest {
        try Self.checkRequestBounds(operation)
        if !operation.isProtected {
            return SignedRequest(
                method: operation.method,
                targetURI: try operation.target().uri(at: origin),
                headers: [("Cache-Control", "no-store, no-cache")],
                body: nil,
                signatureBase: ""
            )
        }
        guard let credential else { throw CDAError.invalidRequest("\(operation.operationID) requires a credential") }
        return try signer.sign(
            operation, origin: origin, memberID: credential.memberID, key: credential.key,
            now: clock(), lifetime: signatureLifetime
        )
    }

    /// Sends one operation and returns the contract-validated response.
    public func exchange(_ operation: CDAOperation, as credential: MemberCredential?) async throws -> ValidatedResponse {
        let request: SignedRequest
        do {
            request = try prepare(operation, as: credential)
        } catch let error as CDAError {
            throw error
        } catch {
            throw CDAError.invalidRequest(String(describing: error))
        }
        let response: HTTPResponse
        do {
            response = try await transport.send(request, responseLimit: ResponseValidator.responseLimit(for: operation))
        } catch let error as TransportError {
            throw CDAError.transport(error)
        } catch {
            throw CDAError.transport(.network(String(describing: error)))
        }
        return try ResponseValidator.validate(response, for: operation)
    }

    static func checkRequestBounds(_ operation: CDAOperation) throws {
        switch operation.content {
        case .none:
            break
        case let .json(body):
            guard body.count <= 16_384 else { throw CDAError.invalidRequest("control body exceeds 16384 octets") }
        case let .octetStream(payload):
            guard (1...65_536).contains(payload.count) else { throw CDAError.invalidRequest("Append payload must be 1..65536 octets") }
        }
        if case let .appendMessage(_, atHead, _, _) = operation, atHead >= 18_446_744_073_709_551_614 {
            throw CDAError.invalidRequest("atHead leaves no assignable sequence")
        }
    }

    private func decode<T: CDAWireObject>(_ type: T.Type, _ response: ValidatedResponse, _ op: CDAOperation) throws -> T {
        guard let body = response.body else { throw CDAError.untrustedResponse("\(op.operationID): missing body") }
        do {
            return try T(json: body)
        } catch {
            throw CDAError.untrustedResponse("\(op.operationID) \(response.status): \(error)")
        }
    }

    // MARK: - Operations

    /// Public discovery. Decoding fails unless the provider is compatible with
    /// this SDK's edition (CDA-0001 G.3).
    public func capabilities() async throws -> Capabilities {
        let op = CDAOperation.getCapabilities
        return try decode(Capabilities.self, try await exchange(op, as: nil), op)
    }

    /// `PUT /v1/formations/{formationID}` (CDA-FP-001 §6.1). The returned
    /// status carries the Provider-assigned CircleID. With `pinnedCircleID`
    /// (once the caller has pinned one for this formation), a different
    /// CircleID is a sticky conflict (`CDAError.circleIDConflict`).
    public func provisionCircle(
        _ formationID: FormationID, body: Data, as credential: MemberCredential, pinnedCircleID: CircleID? = nil
    ) async throws -> CircleStatusResult {
        try await circleStatus(.provisionCircle(formationID, body: body), formationID, pinnedCircleID, credential)
    }

    /// `POST /v1/formations/{formationID}/activation`. Every activation
    /// response carries the Provider-assigned CircleID (CDA-0001 §4.3).
    public func confirmActivation(
        _ formationID: FormationID, body: Data, as credential: MemberCredential, pinnedCircleID: CircleID? = nil
    ) async throws -> CircleStatusResult {
        let result = try await circleStatus(.confirmCircleActivation(formationID, body: body), formationID, pinnedCircleID, credential)
        if result.httpStatus == 202, result.status.state != .pending {
            throw CDAError.inconsistentResponse("202 for a Circle that is not pending")
        }
        return result
    }

    /// `POST /v1/formations/{formationID}/formation-abort`.
    public func abortFormation(
        _ formationID: FormationID, body: Data, as credential: MemberCredential, pinnedCircleID: CircleID? = nil
    ) async throws -> CircleStatusResult {
        try await circleStatus(.abortCircleFormation(formationID, body: body), formationID, pinnedCircleID, credential)
    }

    private func circleStatus(
        _ op: CDAOperation, _ formationID: FormationID, _ pinnedCircleID: CircleID?, _ credential: MemberCredential
    ) async throws -> CircleStatusResult {
        let response = try await exchange(op, as: credential)
        let status = try decode(CircleStatus.self, response, op)
        guard status.formationID == formationID else { throw CDAError.inconsistentResponse("CircleStatus for another formation") }
        if let pinnedCircleID, status.circleID != pinnedCircleID {
            throw CDAError.circleIDConflict(pinned: pinnedCircleID, received: status.circleID)
        }
        return CircleStatusResult(status: status, httpStatus: response.status)
    }

    /// Reads the log head. With `pinnedOffer`, the head's retention must equal
    /// the pinned R (CDA-0001 G.3).
    public func head(_ circleID: CircleID, as credential: MemberCredential, pinnedOffer: PinnedOffer? = nil) async throws -> LogHead {
        let op = CDAOperation.getCircleHead(circleID)
        let head = try decode(LogHead.self, try await exchange(op, as: credential), op)
        if let pinnedOffer, head.minimumRetentionSeconds != pinnedOffer.retentionSeconds {
            throw CDAError.inconsistentResponse("retention differs from the pinned offer")
        }
        return head
    }

    /// Conditional Append of one opaque record after `atHead`.
    public func append(
        _ circleID: CircleID, atHead: UInt64, messageID: MessageID, payload: Data, as credential: MemberCredential
    ) async throws -> AppendResult {
        let op = CDAOperation.appendMessage(circleID, atHead: atHead, messageID: messageID, payload: payload)
        let response = try await exchange(op, as: credential)
        let receipt = try decode(AppendReceipt.self, response, op)
        guard receipt.messageID == messageID else { throw CDAError.inconsistentResponse("receipt for another MessageID") }
        guard receipt.payloadDigest.sha256 == Data(SHA256.hash(data: payload)) else {
            throw CDAError.inconsistentResponse("receipt digest does not match the payload")
        }
        guard receipt.sequence == atHead + 1 else { throw CDAError.inconsistentResponse("receipt sequence is not atHead + 1") }
        return AppendResult(receipt: receipt, created: response.status == 201)
    }

    /// Non-destructive Fetch after `after`. The page is checked against the
    /// request (CDA-0001 §6.2, G.2); a cursor behind the floor surfaces as
    /// `CDAError.problem` with `cda.cursor_expired`.
    public func fetch(_ circleID: CircleID, after: UInt64, limit: UInt64? = nil, as credential: MemberCredential) async throws -> MessagePage {
        let op = CDAOperation.fetchMessages(circleID, after: after, limit: limit)
        let page = try decode(MessagePage.self, try await exchange(op, as: credential), op)
        try Self.checkPage(page, after: after, limit: limit)
        return page
    }

    static func checkPage(_ page: MessagePage, after: UInt64, limit: UInt64?) throws {
        func fail(_ reason: String) -> CDAError { .inconsistentResponse("MessagePage: \(reason)") }
        guard after <= page.headAtRead else { throw fail("after beyond headAtRead") }
        guard page.retentionFloorAtRead <= after + 1 else { throw fail("floor beyond cursor") }
        guard page.retentionFloorAtRead <= page.headAtRead + 1 else { throw fail("floor beyond head + 1") }
        let rowLimit = Int(min(limit ?? 100, 100))
        guard page.messages.count <= rowLimit else { throw fail("more rows than requested") }
        if let first = page.messages.first, let last = page.messages.last {
            guard first.sequence == after + 1 else { throw fail("does not start at after + 1") }
            guard last.sequence <= page.headAtRead else { throw fail("row beyond headAtRead") }
        } else {
            guard page.nextCursor == after else { throw fail("empty page cursor") }
            guard after == page.headAtRead else { throw fail("empty page before head") }
        }
        guard page.hasMore == (page.nextCursor < page.headAtRead) else { throw fail("hasMore") }
        guard page.messages.reduce(0, { $0 + $1.payload.count }) <= 524_288 else { throw fail("payload bytes") }
        for (i, m) in page.messages.enumerated() where i > 0 {
            guard m.storedAt >= page.messages[i - 1].storedAt else { throw fail("storedAt decreases") }
        }
    }

    /// Leaves the Circle, closing it for all Members (CDA-CL-001).
    public func leave(_ circleID: CircleID, as credential: MemberCredential) async throws -> LeaveReceipt {
        let op = CDAOperation.leaveCircle(circleID)
        let receipt = try decode(LeaveReceipt.self, try await exchange(op, as: credential), op)
        guard receipt.circleID == circleID, receipt.memberID == credential.memberID else {
            throw CDAError.inconsistentResponse("LeaveReceipt for another Circle or Member")
        }
        return receipt
    }

    /// Registers optional Push. Returns `true` when created (201), `false` on replay (200).
    public func registerPushSubscription(
        _ circleID: CircleID, subscriptionID: Identifier16, body: Data, as credential: MemberCredential
    ) async throws -> Bool {
        let response = try await exchange(.registerPushSubscription(circleID, subscriptionID: subscriptionID, body: body), as: credential)
        return response.status == 201
    }

    public func unregisterPushSubscription(_ circleID: CircleID, subscriptionID: Identifier16, as credential: MemberCredential) async throws {
        _ = try await exchange(.unregisterPushSubscription(circleID, subscriptionID: subscriptionID), as: credential)
    }

    /// Registers a replacement authorization key, signed with the current key.
    public func registerKeyRotation(
        _ circleID: CircleID, newKeyID: KeyID, body: Data, as credential: MemberCredential
    ) async throws -> AuthorizationKeyRotationStatus {
        let op = CDAOperation.registerAuthorizationKeyRotation(circleID, memberID: credential.memberID, newKeyID: newKeyID, body: body)
        let status = try decode(AuthorizationKeyRotationStatus.self, try await exchange(op, as: credential), op)
        guard status.memberID == credential.memberID, status.newKeyID == newKeyID else {
            throw CDAError.inconsistentResponse("rotation status for another Member or key")
        }
        return status
    }

    /// Confirms a rotation. `credential` carries the NEW key: the signed keyid
    /// must equal the path's newKeyID (CDA-AP-001 §13).
    public func confirmKeyRotation(_ circleID: CircleID, as credential: MemberCredential) async throws -> AuthorizationKeyRotationStatus {
        let newKeyID = credential.key.keyID
        let op = CDAOperation.confirmAuthorizationKeyRotation(circleID, memberID: credential.memberID, newKeyID: newKeyID)
        let status = try decode(AuthorizationKeyRotationStatus.self, try await exchange(op, as: credential), op)
        guard status.memberID == credential.memberID, status.newKeyID == newKeyID else {
            throw CDAError.inconsistentResponse("rotation status for another Member or key")
        }
        return status
    }
}
