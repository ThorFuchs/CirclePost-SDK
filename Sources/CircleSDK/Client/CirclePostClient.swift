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

/// Typed CirclePost V1 client for one pinned provider origin.
///
/// Each call signs a fresh request (new nonce), sends it once and validates the
/// response against the operation's wire contract and the request it answers.
/// The client never retries: after `CirclePostError.outcomeUnknown` the caller retries
/// explicitly, and an Append retry MUST reuse the same MessageID, payload and
/// atHead (CP-AP-001 §9). A `Retry-After` hint is surfaced on
/// `CirclePostError.problem` for the caller's backoff policy.
public struct CirclePostClient: Sendable {
    public let origin: DeliveryOrigin
    public let transport: any CirclePostTransport
    let signer: RequestSigner
    let clock: @Sendable () -> Int64
    let signatureLifetime: Int64

    public init(
        origin: DeliveryOrigin,
        transport: any CirclePostTransport = URLSessionTransport(),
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
    public func prepare(_ operation: CirclePostOperation, as credential: MemberCredential?) throws -> SignedRequest {
        try Self.checkRequestBounds(operation)
        if !operation.isProtected {
            var headers: [(name: String, value: String)] = [("Cache-Control", "no-store, no-cache")]
            var body: Data?
            if case let .json(json) = operation.content {
                headers.append(("Content-Type", "application/json"))
                body = json
            }
            return SignedRequest(
                method: operation.method,
                targetURI: try operation.target().uri(at: origin),
                headers: headers,
                body: body,
                signatureBase: ""
            )
        }
        guard let credential else { throw CirclePostError.invalidRequest("\(operation.operationID) requires a credential") }
        return try signer.sign(
            operation, origin: origin, memberID: credential.memberID, key: credential.key,
            now: clock(), lifetime: signatureLifetime
        )
    }

    /// Sends one operation and returns the contract-validated response.
    /// `admissionToken` is a CP-CA-001 token for a provision or activation:
    /// sent as `CirclePost-Admission-Token`, outside the signature (CP-CA-001 §3).
    public func exchange(
        _ operation: CirclePostOperation, as credential: MemberCredential?, admissionToken: String? = nil
    ) async throws -> ValidatedResponse {
        var request: SignedRequest
        do {
            request = try prepare(operation, as: credential)
            if let admissionToken {
                switch operation {
                case .provisionCircle, .confirmCircleActivation: break
                default: throw CirclePostError.invalidRequest("\(operation.operationID) carries no admission token")
                }
                guard admissionToken.utf8.count == 472, Base64URL.decodeCanonical(admissionToken, length: 354)?.prefix(2) == Data([0, 2]) else {
                    throw CirclePostError.invalidRequest("not a type 2 admission token")
                }
                request = SignedRequest(
                    method: request.method, targetURI: request.targetURI,
                    headers: request.headers + [("CirclePost-Admission-Token", admissionToken)],
                    body: request.body, signatureBase: request.signatureBase)
            }
        } catch let error as CirclePostError {
            throw error
        } catch {
            throw CirclePostError.invalidRequest(String(describing: error))
        }
        let response: HTTPResponse
        do {
            response = try await transport.send(request, responseLimit: ResponseValidator.responseLimit(for: operation))
        } catch let error as TransportError {
            throw CirclePostError.transport(error)
        } catch {
            throw CirclePostError.transport(.network(String(describing: error)))
        }
        return try ResponseValidator.validate(response, for: operation)
    }

    static func checkRequestBounds(_ operation: CirclePostOperation) throws {
        switch operation.content {
        case .none:
            break
        case let .json(body):
            guard body.count <= 16_384 else { throw CirclePostError.invalidRequest("control body exceeds 16384 octets") }
        case let .octetStream(payload):
            guard (1...65_536).contains(payload.count) else { throw CirclePostError.invalidRequest("Append payload must be 1..65536 octets") }
        }
        if case let .appendMessage(_, atHead, _, _) = operation, atHead >= 18_446_744_073_709_551_614 {
            throw CirclePostError.invalidRequest("atHead leaves no assignable sequence")
        }
    }

    private func decode<T: CirclePostWireObject>(_ type: T.Type, _ response: ValidatedResponse, _ op: CirclePostOperation) throws -> T {
        guard let body = response.body else { throw CirclePostError.untrustedResponse("\(op.operationID): missing body") }
        do {
            return try T(json: body)
        } catch {
            throw CirclePostError.untrustedResponse("\(op.operationID) \(response.status): \(error)")
        }
    }

    // MARK: - Operations

    /// Public discovery. Decoding fails unless the provider is compatible with
    /// this SDK's edition (CP-0001 G.3).
    public func capabilities() async throws -> Capabilities {
        let op = CirclePostOperation.getCapabilities
        return try decode(Capabilities.self, try await exchange(op, as: nil), op)
    }

    /// `PUT /v1/formations/{formationID}` (CP-FP-001 §6.1). The returned
    /// status carries the Provider-assigned CircleID. With `pinnedCircleID`
    /// (once the caller has pinned one for this formation), a different
    /// CircleID is a sticky conflict (`CirclePostError.circleIDConflict`).
    public func provisionCircle(
        _ formationID: FormationID, body: Data, as credential: MemberCredential, pinnedCircleID: CircleID? = nil,
        admissionToken: String? = nil
    ) async throws -> CircleStatusResult {
        try await circleStatus(.provisionCircle(formationID, body: body), formationID, pinnedCircleID, credential, admissionToken)
    }

    /// `POST /v1/formations/{formationID}/activation`. Every activation
    /// response carries the Provider-assigned CircleID (CP-0001 §4.3).
    public func confirmActivation(
        _ formationID: FormationID, body: Data, as credential: MemberCredential, pinnedCircleID: CircleID? = nil,
        admissionToken: String? = nil
    ) async throws -> CircleStatusResult {
        let result = try await circleStatus(
            .confirmCircleActivation(formationID, body: body), formationID, pinnedCircleID, credential, admissionToken)
        if result.httpStatus == 202, result.status.state != .pending {
            throw CirclePostError.inconsistentResponse("202 for a Circle that is not pending")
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
        _ op: CirclePostOperation, _ formationID: FormationID, _ pinnedCircleID: CircleID?, _ credential: MemberCredential,
        _ admissionToken: String? = nil
    ) async throws -> CircleStatusResult {
        let response = try await exchange(op, as: credential, admissionToken: admissionToken)
        let status = try decode(CircleStatus.self, response, op)
        guard status.formationID == formationID else { throw CirclePostError.inconsistentResponse("CircleStatus for another formation") }
        if let pinnedCircleID, status.circleID != pinnedCircleID {
            throw CirclePostError.circleIDConflict(pinned: pinnedCircleID, received: status.circleID)
        }
        return CircleStatusResult(status: status, httpStatus: response.status)
    }

    /// `POST /v1/admission/tokens` (CP-CA-001 §4): `body` is the canonical
    /// issuance request. The response is checked against the request's key
    /// ID and message count by the caller's token core.
    public func issueAdmissionTokens(body: Data) async throws -> AdmissionTokenResponse {
        let op = CirclePostOperation.issueAdmissionTokens(body: body)
        return try decode(AdmissionTokenResponse.self, try await exchange(op, as: nil), op)
    }

    /// Reads the log head. With `pinnedOffer`, the head's retention must equal
    /// the pinned R (CP-0001 G.3).
    public func head(_ circleID: CircleID, as credential: MemberCredential, pinnedOffer: PinnedOffer? = nil) async throws -> LogHead {
        let op = CirclePostOperation.getCircleHead(circleID)
        let head = try decode(LogHead.self, try await exchange(op, as: credential), op)
        if let pinnedOffer, head.minimumRetentionSeconds != pinnedOffer.retentionSeconds {
            throw CirclePostError.inconsistentResponse("retention differs from the pinned offer")
        }
        return head
    }

    /// Conditional Append of one opaque record after `atHead`.
    public func append(
        _ circleID: CircleID, atHead: UInt64, messageID: MessageID, payload: Data, as credential: MemberCredential
    ) async throws -> AppendResult {
        let op = CirclePostOperation.appendMessage(circleID, atHead: atHead, messageID: messageID, payload: payload)
        let response = try await exchange(op, as: credential)
        let receipt = try decode(AppendReceipt.self, response, op)
        guard receipt.messageID == messageID else { throw CirclePostError.inconsistentResponse("receipt for another MessageID") }
        guard receipt.payloadDigest.sha256 == Data(SHA256.hash(data: payload)) else {
            throw CirclePostError.inconsistentResponse("receipt digest does not match the payload")
        }
        guard receipt.sequence == atHead + 1 else { throw CirclePostError.inconsistentResponse("receipt sequence is not atHead + 1") }
        return AppendResult(receipt: receipt, created: response.status == 201)
    }

    /// Non-destructive Fetch after `after`. The page is checked against the
    /// request (CP-0001 §6.2, G.2); a cursor behind the floor surfaces as
    /// `CirclePostError.problem` with `circlepost.cursor_expired`.
    public func fetch(_ circleID: CircleID, after: UInt64, limit: UInt64? = nil, as credential: MemberCredential) async throws -> MessagePage {
        let op = CirclePostOperation.fetchMessages(circleID, after: after, limit: limit)
        let page = try decode(MessagePage.self, try await exchange(op, as: credential), op)
        try Self.checkPage(page, after: after, limit: limit)
        return page
    }

    static func checkPage(_ page: MessagePage, after: UInt64, limit: UInt64?) throws {
        func fail(_ reason: String) -> CirclePostError { .inconsistentResponse("MessagePage: \(reason)") }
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

    /// Leaves the Circle, closing it for all Members (CP-CL-001).
    public func leave(_ circleID: CircleID, as credential: MemberCredential) async throws -> LeaveReceipt {
        let op = CirclePostOperation.leaveCircle(circleID)
        let receipt = try decode(LeaveReceipt.self, try await exchange(op, as: credential), op)
        guard receipt.circleID == circleID, receipt.memberID == credential.memberID else {
            throw CirclePostError.inconsistentResponse("LeaveReceipt for another Circle or Member")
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
        let op = CirclePostOperation.registerAuthorizationKeyRotation(circleID, memberID: credential.memberID, newKeyID: newKeyID, body: body)
        let status = try decode(AuthorizationKeyRotationStatus.self, try await exchange(op, as: credential), op)
        guard status.memberID == credential.memberID, status.newKeyID == newKeyID else {
            throw CirclePostError.inconsistentResponse("rotation status for another Member or key")
        }
        return status
    }

    /// Confirms a rotation. `credential` carries the NEW key: the signed keyid
    /// must equal the path's newKeyID (CP-AP-001 §13).
    public func confirmKeyRotation(_ circleID: CircleID, as credential: MemberCredential) async throws -> AuthorizationKeyRotationStatus {
        let newKeyID = credential.key.keyID
        let op = CirclePostOperation.confirmAuthorizationKeyRotation(circleID, memberID: credential.memberID, newKeyID: newKeyID)
        let status = try decode(AuthorizationKeyRotationStatus.self, try await exchange(op, as: credential), op)
        guard status.memberID == credential.memberID, status.newKeyID == newKeyID else {
            throw CirclePostError.inconsistentResponse("rotation status for another Member or key")
        }
        return status
    }
}
