import Foundation

/// A Member's Circle-scoped authorization credential.
public struct MemberCredential: Sendable {
    public let memberID: MemberID
    public let key: AuthorizationKey

    public init(memberID: MemberID, key: AuthorizationKey) {
        self.memberID = memberID
        self.key = key
    }

    var signer: AuthorizationKeySigner { AuthorizationKeySigner(key) }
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

/// Typed CirclePost V1 client for one pinned delivery origin, over the Rust
/// core (SDK-D21 §3.7).
///
/// The core prepares each call: the exact request, signed with a fresh nonce
/// through the member's `AuthorizationKey` (the key stays in Swift), and the
/// checks its answer must pass. This client sends the request once over its
/// transport and returns what the core validated. It never retries: after
/// `CirclePostError.outcomeUnknown` the caller retries explicitly, and an
/// Append retry MUST reuse the same MessageID, payload and atHead
/// (CP-AP-001 §9). A `Retry-After` hint is surfaced on
/// `CirclePostError.problem` for the caller's backoff policy.
public struct CirclePostClient: Sendable {
    public let origin: DeliveryOrigin
    public let transport: any CirclePostTransport
    let core: CoreClient
    let clock: @Sendable () -> Int64

    public init(
        origin: DeliveryOrigin,
        transport: any CirclePostTransport = URLSessionTransport(),
        clock: @escaping @Sendable () -> Int64 = { Int64(Date().timeIntervalSince1970) }
    ) {
        self.origin = origin
        self.transport = transport
        // DeliveryOrigin already holds the core's origin grammar.
        self.core = try! CoreClient(deliveryOrigin: origin.text)
        self.clock = clock
    }

    private var now: UInt64 { UInt64(max(0, clock())) }

    /// Prepares a call in the core, sends it once and returns the core's reply.
    private func run(_ prepare: (CoreClient, UInt64) throws -> CoreCall) async throws -> CoreReply {
        let call: CoreCall
        do {
            call = try prepare(core, now)
        } catch let error as CoreClientError {
            throw CirclePostError.from(error)
        }
        let request = SignedRequest(call.request(), signatureBase: call.signatureBase())
        let result: CoreHttpResult
        do {
            let response = try await transport.send(request, responseLimit: Int(clamping: call.request().responseLimit))
            let headers = response.headers.sorted { $0.key < $1.key }.map { CoreHttpHeader(name: $0.key, value: $0.value) }
            result = .response(response: CoreHttpResponse(status: UInt16(clamping: response.status), headers: headers, body: response.body))
        } catch let error as TransportError {
            throw CirclePostError.transport(error)
        } catch {
            throw CirclePostError.transport(.network("\(error)"))
        }
        do {
            return try call.complete(result: result)
        } catch let error as CoreClientError {
            throw CirclePostError.from(error)
        }
    }

    private func reply(_ r: CoreReply) -> CirclePostError {
        .inconsistentResponse("the core answered with \(r)")
    }

    // MARK: - Operations

    /// Public discovery. Fails unless the provider is compatible with this
    /// SDK's edition (CP-0001 G.3).
    public func capabilities() async throws -> Capabilities {
        let r = try await run { try $0.capabilities(now: $1) }
        guard case let .capabilities(c) = r else { throw reply(r) }
        return Capabilities(c)
    }

    /// `PUT /v1/formations/{formationID}` (CP-FP-001 §6.1). The returned
    /// status carries the Provider-assigned CircleID. With `pinnedCircleID`
    /// (once the caller has pinned one for this formation), a different
    /// CircleID is a sticky conflict (`CirclePostError.circleIDConflict`).
    public func provisionCircle(
        _ formationID: FormationID, body: Data, as credential: MemberCredential, pinnedCircleID: CircleID? = nil,
        admissionToken: String? = nil
    ) async throws -> CircleStatusResult {
        try circleStatus(try await run {
            try $0.provisionCircle(
                formationId: formationID.text, body: body, memberId: credential.memberID.text, signer: credential.signer,
                pinnedCircleId: pinnedCircleID?.text, admissionToken: admissionToken, now: $1)
        })
    }

    /// `POST /v1/formations/{formationID}/activation`. Every activation
    /// response carries the Provider-assigned CircleID (CP-0001 §4.3).
    public func confirmActivation(
        _ formationID: FormationID, body: Data, as credential: MemberCredential, pinnedCircleID: CircleID? = nil,
        admissionToken: String? = nil
    ) async throws -> CircleStatusResult {
        try circleStatus(try await run {
            try $0.confirmActivation(
                formationId: formationID.text, body: body, memberId: credential.memberID.text, signer: credential.signer,
                pinnedCircleId: pinnedCircleID?.text, admissionToken: admissionToken, now: $1)
        })
    }

    /// `POST /v1/formations/{formationID}/formation-abort`.
    public func abortFormation(
        _ formationID: FormationID, body: Data, as credential: MemberCredential, pinnedCircleID: CircleID? = nil
    ) async throws -> CircleStatusResult {
        try circleStatus(try await run {
            try $0.abortFormation(
                formationId: formationID.text, body: body, memberId: credential.memberID.text, signer: credential.signer,
                pinnedCircleId: pinnedCircleID?.text, now: $1)
        })
    }

    private func circleStatus(_ r: CoreReply) throws -> CircleStatusResult {
        guard case let .circleStatus(status, httpStatus) = r else { throw reply(r) }
        return CircleStatusResult(status: try CircleStatus(status), httpStatus: Int(httpStatus))
    }

    /// `POST /v1/admission/tokens` (CP-CA-001 §4): `body` is the canonical
    /// issuance request. The response is checked against the request's key
    /// ID and message count by the caller's token core.
    public func issueAdmissionTokens(body: Data) async throws -> AdmissionTokenResponse {
        let r = try await run { try $0.issueAdmissionTokens(body: body, now: $1) }
        guard case let .admissionTokens(keyID, signatures) = r else { throw reply(r) }
        return AdmissionTokenResponse(tokenKeyID: keyID, blindSignatures: signatures)
    }

    /// Reads the log head. With `pinnedOffer`, the head's retention must equal
    /// the pinned R (CP-0001 G.3).
    public func head(_ circleID: CircleID, as credential: MemberCredential, pinnedOffer: PinnedOffer? = nil) async throws -> LogHead {
        let r = try await run {
            try $0.head(circleId: circleID.text, memberId: credential.memberID.text, signer: credential.signer,
                        pinnedOffer: pinnedOffer?.core, now: $1)
        }
        guard case let .head(head) = r else { throw reply(r) }
        return LogHead(head)
    }

    /// Conditional Append of one opaque record after `atHead`.
    public func append(
        _ circleID: CircleID, atHead: UInt64, messageID: MessageID, payload: Data, as credential: MemberCredential
    ) async throws -> AppendResult {
        let r = try await run {
            try $0.append(circleId: circleID.text, atHead: atHead, messageId: messageID.text, payload: payload,
                          memberId: credential.memberID.text, signer: credential.signer, now: $1)
        }
        guard case let .appended(receipt, created) = r else { throw reply(r) }
        return AppendResult(receipt: try AppendReceipt(receipt), created: created)
    }

    /// Non-destructive Fetch after `after`. The page is checked against the
    /// request (CP-0001 §6.2, G.2); a cursor behind the floor surfaces as
    /// `CirclePostError.problem` with `circlepost.cursor_expired`.
    public func fetch(_ circleID: CircleID, after: UInt64, limit: UInt64? = nil, as credential: MemberCredential) async throws -> MessagePage {
        let r = try await run {
            try $0.fetch(circleId: circleID.text, after: after, limit: limit, memberId: credential.memberID.text,
                         signer: credential.signer, now: $1)
        }
        guard case let .page(page) = r else { throw reply(r) }
        return try MessagePage(page)
    }

    /// Leaves the Circle, closing it for all Members (CP-CL-001).
    public func leave(_ circleID: CircleID, as credential: MemberCredential) async throws -> LeaveReceipt {
        let r = try await run {
            try $0.leave(circleId: circleID.text, memberId: credential.memberID.text, signer: credential.signer, now: $1)
        }
        guard case let .left(receipt) = r else { throw reply(r) }
        return try LeaveReceipt(receipt)
    }

    /// Registers optional Push. Returns `true` when created (201), `false` on replay (200).
    public func registerPushSubscription(
        _ circleID: CircleID, subscriptionID: Identifier16, body: Data, as credential: MemberCredential
    ) async throws -> Bool {
        let r = try await run {
            try $0.registerPushSubscription(circleId: circleID.text, subscriptionId: subscriptionID.text, body: body,
                                            memberId: credential.memberID.text, signer: credential.signer, now: $1)
        }
        guard case let .pushRegistered(created) = r else { throw reply(r) }
        return created
    }

    public func unregisterPushSubscription(_ circleID: CircleID, subscriptionID: Identifier16, as credential: MemberCredential) async throws {
        let r = try await run {
            try $0.unregisterPushSubscription(circleId: circleID.text, subscriptionId: subscriptionID.text,
                                              memberId: credential.memberID.text, signer: credential.signer, now: $1)
        }
        guard case .pushUnregistered = r else { throw reply(r) }
    }

    /// Registers a replacement authorization key, signed with the current key.
    public func registerKeyRotation(
        _ circleID: CircleID, newKeyID: KeyID, body: Data, as credential: MemberCredential
    ) async throws -> AuthorizationKeyRotationStatus {
        let r = try await run {
            try $0.registerKeyRotation(circleId: circleID.text, newKeyId: newKeyID.text, body: body,
                                       memberId: credential.memberID.text, signer: credential.signer, now: $1)
        }
        guard case let .rotation(status) = r else { throw reply(r) }
        return try AuthorizationKeyRotationStatus(status)
    }

    /// Confirms a rotation. `credential` carries the NEW key: the signed keyid
    /// must equal the path's newKeyID (CP-AP-001 §13).
    public func confirmKeyRotation(_ circleID: CircleID, as credential: MemberCredential) async throws -> AuthorizationKeyRotationStatus {
        let r = try await run {
            try $0.confirmKeyRotation(circleId: circleID.text, memberId: credential.memberID.text, signer: credential.signer, now: $1)
        }
        guard case let .rotation(status) = r else { throw reply(r) }
        return try AuthorizationKeyRotationStatus(status)
    }
}
