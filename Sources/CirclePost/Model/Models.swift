// CirclePost response values as the Rust core validated them (SDK-D21 §3.7).
// The core checks every answer against the wire contract and the request;
// these are plain Swift views of its records, built only from them.
import Foundation

/// The CirclePost edition this SDK implements (F2 plus errata E03–E04).
public enum CirclePostEdition {
    public static var current: String { circlepostEdition() }
    public static let formationProfile = "circlepost-formation-async-v1"
}

public enum CircleState: String, Sendable, Equatable {
    case active, closed

    init(_ s: CoreCircleState) {
        self = switch s {
        case .active: .active
        case .closed: .closed
        }
    }
}

/// Delivery Service view of a Circle's formation state (OpenAPI
/// `CircleStatus`, CP-FP-001). Returned by provision, activation and
/// formation abort.
public struct CircleStatus: Sendable, Equatable {
    public enum State: String, Sendable { case pending, active, closed }
    public enum FormationOutcome: String, Sendable { case pending, activated, aborted, expired }

    public let circleID: CircleID
    public let state: State
    /// Raw 32-octet roster commitment.
    public let rosterCommitment: Data
    public let rosterSize: Int
    public let confirmationsReceived: Int
    public let formationID: Identifier16
    /// Immutable original finalization deadline E (UTC Unix seconds).
    public let expiresAt: UInt64
    public let formationOutcome: FormationOutcome

    init(_ s: CoreCircleStatus) throws {
        circleID = try CircleID(s.circleId)
        state = switch s.state {
        case .pending: .pending
        case .active: .active
        case .closed: .closed
        }
        rosterCommitment = s.rosterCommitment
        rosterSize = Int(s.rosterSize)
        confirmationsReceived = Int(s.confirmationsReceived)
        formationID = try Identifier16(s.formationId)
        expiresAt = s.expiresAt
        formationOutcome = switch s.formationOutcome {
        case .pending: .pending
        case .activated: .activated
        case .aborted: .aborted
        case .expired: .expired
        }
    }
}

/// OpenAPI `AuthorizationKeyRotationStatus` (CP-KL-001).
public struct AuthorizationKeyRotationStatus: Sendable, Equatable {
    public enum State: String, Sendable { case pending, confirmed, expired }

    public let memberID: MemberID
    public let oldKeyID: KeyID
    public let newKeyID: KeyID
    public let state: State
    public let createdAt: String
    public let expiresAt: String
    public let confirmedAt: String?

    init(_ s: CoreRotationStatus) throws {
        memberID = try MemberID(s.memberId)
        oldKeyID = try KeyID(s.oldKeyId)
        newKeyID = try KeyID(s.newKeyId)
        state = switch s.state {
        case .pending: .pending
        case .confirmed: .confirmed
        case .expired: .expired
        }
        createdAt = s.createdAt
        expiresAt = s.expiresAt
        confirmedAt = s.confirmedAt
    }
}

public struct LogHead: Sendable, Equatable {
    public let state: CircleState
    public let head: UInt64
    public let retentionFloor: UInt64
    public let minimumRetentionSeconds: UInt64
    public let closedAt: UInt64?

    init(_ h: CoreLogHead) {
        state = CircleState(h.state)
        head = h.head
        retentionFloor = h.retentionFloor
        minimumRetentionSeconds = h.minimumRetentionSeconds
        closedAt = h.closedAt
    }
}

public struct PayloadDigest: Sendable, Equatable {
    public let sha256: Data
}

public struct AppendReceipt: Sendable, Equatable {
    public let messageID: MessageID
    public let sequence: UInt64
    public let payloadDigest: PayloadDigest
    public let storedAt: String

    init(_ r: CoreAppendReceipt) throws {
        messageID = try MessageID(r.messageId)
        sequence = r.sequence
        payloadDigest = PayloadDigest(sha256: r.payloadSha256)
        storedAt = r.storedAt
    }
}

public struct LogMessage: Sendable, Equatable {
    public let messageID: MessageID
    public let senderMemberID: MemberID
    public let sequence: UInt64
    public let storedAt: String
    /// The opaque record (decoded from base64url).
    public let payload: Data

    init(_ m: CoreLogMessage) throws {
        messageID = try MessageID(m.messageId)
        senderMemberID = try MemberID(m.senderMemberId)
        sequence = m.sequence
        storedAt = m.storedAt
        payload = m.payload
    }
}

public struct MessagePage: Sendable, Equatable {
    public let messages: [LogMessage]
    public let nextCursor: UInt64
    public let headAtRead: UInt64
    public let retentionFloorAtRead: UInt64
    public let hasMore: Bool
    public let stateAtRead: CircleState
    public let closedAt: UInt64?

    init(_ p: CoreMessagePage) throws {
        messages = try p.messages.map(LogMessage.init)
        nextCursor = p.nextCursor
        headAtRead = p.headAtRead
        retentionFloorAtRead = p.retentionFloorAtRead
        hasMore = p.hasMore
        stateAtRead = CircleState(p.stateAtRead)
        closedAt = p.closedAt
    }
}

public struct LeaveReceipt: Sendable, Equatable {
    public let circleID: CircleID
    public let memberID: MemberID
    public let closedAt: UInt64
    public let finalHead: UInt64
    public let departedAt: UInt64
    public let receiptExpiresAt: UInt64

    init(_ r: CoreLeaveReceipt) throws {
        circleID = try CircleID(r.circleId)
        memberID = try MemberID(r.memberId)
        closedAt = r.closedAt
        finalHead = r.finalHead
        departedAt = r.departedAt
        receiptExpiresAt = r.receiptExpiresAt
    }

    init(circleID: CircleID, memberID: MemberID, closedAt: UInt64, finalHead: UInt64, departedAt: UInt64, receiptExpiresAt: UInt64) {
        self.circleID = circleID
        self.memberID = memberID
        self.closedAt = closedAt
        self.finalHead = finalHead
        self.departedAt = departedAt
        self.receiptExpiresAt = receiptExpiresAt
    }
}

/// RFC 9457 problem details with CirclePost extension members.
public struct Problem: Sendable, Equatable, Error {
    public let type: String
    public let title: String
    public let status: Int
    public let code: String
    public let detail: String?
    public let requestID: String?
    public let requestedCursor: UInt64?
    public let retentionFloor: UInt64?
    public let head: UInt64?

    init(_ p: CoreProblem) {
        type = p.problemType
        title = p.title
        status = Int(p.status)
        code = p.code
        detail = p.detail
        requestID = p.requestId
        requestedCursor = p.requestedCursor
        retentionFloor = p.retentionFloor
        head = p.head
    }

    public var isCursorExpired: Bool { code == "circlepost.cursor_expired" }
}

/// CP-CA-001 §4.2 issuance response: one blind signature (256 octets) per
/// blinded message, in request order.
public struct AdmissionTokenResponse: Sendable, Equatable {
    public let tokenKeyID: Data
    public let blindSignatures: [Data]
}

/// The six configured values of an offer (CP-RL-001 §1); the fixed bounds
/// are checked by the core.
public struct CapabilityLimits: Sendable, Equatable {
    public let maxRetainedMessages: UInt64
    public let maxRetainedPayloadBytes: UInt64
    public let dataRequestsPerMemberPerMinute: UInt64
    public let controlRequestsPerMemberPerMinute: UInt64
    public let newAppendsPerMemberPerDay: UInt64
    /// Configured logical retention R in seconds.
    public let minimumRetentionSeconds: UInt64
}

/// Optional Push advertisement (CP-PM-001, CP-PT-001).
public struct PushCapability: Sendable, Equatable {
    public let platforms: Set<String>
    public let modes: Set<String>
}

/// Optional client-admission advertisement (CP-CA-001 §2).
public struct ClientAdmissionCapability: Sendable, Equatable {
    public struct IssuerKey: Sendable, Equatable {
        /// Raw 32-octet SHA-256 of the DER SubjectPublicKeyInfo.
        public let tokenKeyID: Data
        /// DER SubjectPublicKeyInfo (RSASSA-PSS 2048), not interpreted here.
        public let publicKey: Data
        public let notAfter: UInt64

        public init(tokenKeyID: Data, publicKey: Data, notAfter: UInt64) {
            self.tokenKeyID = tokenKeyID
            self.publicKey = publicKey
            self.notAfter = notAfter
        }
    }

    public static let profile = "circlepost-client-admission-v1"

    /// Exactly `["provision"]` or `["provision", "activation"]`.
    public let required: [String]
    public let attesters: Set<String>
    public let issuerKeys: [IssuerKey]
    public let maxTokensPerRequest: UInt64
    public let tokensPerCredentialPerDay: UInt64
    public let requestsPerMinute: UInt64
    public let newCirclesPerHour: UInt64

    public var requiredForActivation: Bool { required.contains("activation") }

    /// An advertisement as the core read it (or a test builds it).
    public init(
        required: [String], attesters: Set<String>, issuerKeys: [IssuerKey], maxTokensPerRequest: UInt64,
        tokensPerCredentialPerDay: UInt64, requestsPerMinute: UInt64, newCirclesPerHour: UInt64
    ) {
        self.required = required
        self.attesters = attesters
        self.issuerKeys = issuerKeys
        self.maxTokensPerRequest = maxTokensPerRequest
        self.tokensPerCredentialPerDay = tokensPerCredentialPerDay
        self.requestsPerMinute = requestsPerMinute
        self.newCirclesPerHour = newCirclesPerHour
    }
}

/// A Delivery Service's advertisement, compatible with this SDK's edition
/// (the core refuses an incompatible one).
public struct Capabilities: Sendable, Equatable {
    public let limits: CapabilityLimits
    public let supportedOptionalFeatures: Set<String>
    /// `nil` when Push is absent or advertised as unsupported.
    public let push: PushCapability?
    public let maxLiveCircles: UInt64
    /// Present exactly when `supportedOptionalFeatures` contains `client-admission`.
    public let clientAdmission: ClientAdmissionCapability?
    /// The values a Circle pins at first provision.
    public let pinnedOffer: PinnedOffer

    init(_ c: CoreCapabilities) {
        let l = c.limits
        limits = CapabilityLimits(
            maxRetainedMessages: l.maxRetainedMessages, maxRetainedPayloadBytes: l.maxRetainedPayloadBytes,
            dataRequestsPerMemberPerMinute: l.dataRequestsPerMemberPerMinute,
            controlRequestsPerMemberPerMinute: l.controlRequestsPerMemberPerMinute,
            newAppendsPerMemberPerDay: l.newAppendsPerMemberPerDay, minimumRetentionSeconds: l.minimumRetentionSeconds)
        supportedOptionalFeatures = Set(c.supportedOptionalFeatures)
        push = c.push.map { PushCapability(platforms: Set($0.platforms), modes: Set($0.modes)) }
        maxLiveCircles = c.maxLiveCircles
        clientAdmission = c.clientAdmission.map { a in
            ClientAdmissionCapability(
                required: a.required, attesters: Set(a.attesters),
                issuerKeys: a.issuerKeys.map { .init(tokenKeyID: $0.tokenKeyId, publicKey: $0.publicKey, notAfter: $0.notAfter) },
                maxTokensPerRequest: a.maxTokensPerRequest, tokensPerCredentialPerDay: a.tokensPerCredentialPerDay,
                requestsPerMinute: a.requestsPerMinute, newCirclesPerHour: a.newCirclesPerHour)
        }
        pinnedOffer = PinnedOffer(c.pinnedOffer)
    }
}

/// Offer pinned for a Circle at first provision. Every later discovery for
/// that Circle must match exactly; a mismatch is incompatible.
public struct PinnedOffer: Sendable, Equatable, Hashable {
    public let maxRetainedMessages: UInt64
    public let maxRetainedPayloadBytes: UInt64
    public let dataRequestsPerMemberPerMinute: UInt64
    public let controlRequestsPerMemberPerMinute: UInt64
    public let newAppendsPerMemberPerDay: UInt64
    public let retentionSeconds: UInt64

    /// Restores a pin from the app's durable store.
    public init(
        maxRetainedMessages: UInt64, maxRetainedPayloadBytes: UInt64, dataRequestsPerMemberPerMinute: UInt64,
        controlRequestsPerMemberPerMinute: UInt64, newAppendsPerMemberPerDay: UInt64, retentionSeconds: UInt64
    ) {
        self.maxRetainedMessages = maxRetainedMessages
        self.maxRetainedPayloadBytes = maxRetainedPayloadBytes
        self.dataRequestsPerMemberPerMinute = dataRequestsPerMemberPerMinute
        self.controlRequestsPerMemberPerMinute = controlRequestsPerMemberPerMinute
        self.newAppendsPerMemberPerDay = newAppendsPerMemberPerDay
        self.retentionSeconds = retentionSeconds
    }

    init(_ o: CorePinnedOffer) {
        self.init(
            maxRetainedMessages: o.maxRetainedMessages, maxRetainedPayloadBytes: o.maxRetainedPayloadBytes,
            dataRequestsPerMemberPerMinute: o.dataRequestsPerMemberPerMinute,
            controlRequestsPerMemberPerMinute: o.controlRequestsPerMemberPerMinute,
            newAppendsPerMemberPerDay: o.newAppendsPerMemberPerDay, retentionSeconds: o.retentionSeconds)
    }

    var core: CorePinnedOffer {
        CorePinnedOffer(
            maxRetainedMessages: maxRetainedMessages, maxRetainedPayloadBytes: maxRetainedPayloadBytes,
            dataRequestsPerMemberPerMinute: dataRequestsPerMemberPerMinute,
            controlRequestsPerMemberPerMinute: controlRequestsPerMemberPerMinute,
            newAppendsPerMemberPerDay: newAppendsPerMemberPerDay, retentionSeconds: retentionSeconds)
    }
}
