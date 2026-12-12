import Foundation

/// HTTP request content kinds used by CirclePost V1.
public enum RequestContent: Sendable, Equatable {
    case none
    case json(Data)
    case octetStream(Data)

    var mediaType: String? {
        switch self {
        case .none: nil
        case .json: "application/json"
        case .octetStream: "application/octet-stream"
        }
    }

    var bytes: Data? {
        switch self {
        case .none: nil
        case let .json(d), let .octetStream(d): d
        }
    }
}

/// The 12 core CirclePost V1 operations (CP-0001 Appendix A, OpenAPI circlepost-v1.json).
/// The three formation operations are addressed by the client-chosen
/// FormationID (`/v1/formations/{formationID}`); every other protected
/// operation by the Provider-assigned CircleID (`/v1/circles/{circleID}`).
/// `issueAdmissionTokens` is the optional CP-CA-001 token issuance: public
/// (no CirclePost proof), with a JSON body.
public enum CirclePostOperation: Sendable, Equatable {
    case getCapabilities
    case provisionCircle(FormationID, body: Data)
    case confirmCircleActivation(FormationID, body: Data)
    case getCircleHead(CircleID)
    case appendMessage(CircleID, atHead: UInt64, messageID: MessageID, payload: Data)
    case fetchMessages(CircleID, after: UInt64, limit: UInt64?)
    case leaveCircle(CircleID)
    case registerPushSubscription(CircleID, subscriptionID: Identifier16, body: Data)
    case unregisterPushSubscription(CircleID, subscriptionID: Identifier16)
    case registerAuthorizationKeyRotation(CircleID, memberID: MemberID, newKeyID: KeyID, body: Data)
    case confirmAuthorizationKeyRotation(CircleID, memberID: MemberID, newKeyID: KeyID)
    case abortCircleFormation(FormationID, body: Data)
    case issueAdmissionTokens(body: Data)

    public var method: String {
        switch self {
        case .getCapabilities, .getCircleHead, .fetchMessages: "GET"
        case .provisionCircle, .registerPushSubscription, .registerAuthorizationKeyRotation: "PUT"
        case .unregisterPushSubscription: "DELETE"
        case .confirmCircleActivation, .appendMessage, .leaveCircle, .confirmAuthorizationKeyRotation,
             .abortCircleFormation, .issueAdmissionTokens: "POST"
        }
    }

    /// OpenAPI operationId, the key into `WireContract.operations`.
    public var operationID: String {
        switch self {
        case .getCapabilities: "getCapabilities"
        case .provisionCircle: "provisionCircle"
        case .confirmCircleActivation: "confirmCircleActivation"
        case .getCircleHead: "getCircleHead"
        case .appendMessage: "appendMessage"
        case .fetchMessages: "fetchMessages"
        case .leaveCircle: "leaveCircle"
        case .registerPushSubscription: "registerPushSubscription"
        case .unregisterPushSubscription: "unregisterPushSubscription"
        case .registerAuthorizationKeyRotation: "registerAuthorizationKeyRotation"
        case .confirmAuthorizationKeyRotation: "confirmAuthorizationKeyRotation"
        case .abortCircleFormation: "abortCircleFormation"
        case .issueAdmissionTokens: "issueAdmissionTokens"
        }
    }

    /// The operation's entry in the generated wire contract.
    public var contract: OperationContract { WireContract.operations[operationID]! }

    /// Whether a lost response leaves the server-side effect unknown. Every
    /// operation except the three reads can change provider state.
    public var isMutating: Bool {
        switch self {
        case .getCapabilities, .getCircleHead, .fetchMessages: false
        default: true
        }
    }

    /// Public discovery and CP-CA-001 issuance carry no CirclePost proof.
    public var isProtected: Bool {
        switch self {
        case .getCapabilities, .issueAdmissionTokens: false
        default: true
        }
    }

    public func target() throws -> CanonicalTarget {
        func circle(_ id: CircleID, _ rest: String = "") -> String { "/v1/circles/\(id.text)\(rest)" }
        func formation(_ id: FormationID, _ rest: String = "") -> String { "/v1/formations/\(id.text)\(rest)" }
        switch self {
        case .getCapabilities:
            return try CanonicalTarget(path: "/v1/capabilities")
        case let .provisionCircle(id, _):
            return try CanonicalTarget(path: formation(id))
        case let .confirmCircleActivation(id, _):
            return try CanonicalTarget(path: formation(id, "/activation"))
        case let .getCircleHead(id):
            return try CanonicalTarget(path: circle(id, "/head"))
        case let .appendMessage(id, atHead, _, _):
            return try CanonicalTarget(path: circle(id, "/messages"), query: "atHead=\(CanonicalDecimal.format(atHead))")
        case let .fetchMessages(id, after, limit):
            var query = "after=\(CanonicalDecimal.format(after))"
            if let limit {
                guard limit > 0 else { throw CirclePostEncodingError.invalidDecimal("limit 0") }
                query += "&limit=\(CanonicalDecimal.format(limit))"
            }
            return try CanonicalTarget(path: circle(id, "/messages"), query: query)
        case let .leaveCircle(id):
            return try CanonicalTarget(path: circle(id, "/leave"))
        case let .registerPushSubscription(id, sub, _), let .unregisterPushSubscription(id, sub):
            return try CanonicalTarget(path: circle(id, "/push-subscriptions/\(sub.text)"))
        case let .registerAuthorizationKeyRotation(id, member, key, _):
            return try CanonicalTarget(path: circle(id, "/members/\(member.text)/authorization-key-rotations/\(key.text)"))
        case let .confirmAuthorizationKeyRotation(id, member, key):
            return try CanonicalTarget(path: circle(id, "/members/\(member.text)/authorization-key-rotations/\(key.text)/confirm"))
        case let .abortCircleFormation(id, _):
            return try CanonicalTarget(path: formation(id, "/formation-abort"))
        case .issueAdmissionTokens:
            return try CanonicalTarget(path: "/v1/admission/tokens")
        }
    }

    public var content: RequestContent {
        switch self {
        case let .provisionCircle(_, b), let .confirmCircleActivation(_, b), let .registerPushSubscription(_, _, b),
             let .registerAuthorizationKeyRotation(_, _, _, b), let .abortCircleFormation(_, b), let .issueAdmissionTokens(b):
            .json(b)
        case let .appendMessage(_, _, _, payload):
            .octetStream(payload)
        default:
            .none
        }
    }

    public var messageID: MessageID? {
        if case let .appendMessage(_, _, id, _) = self { id } else { nil }
    }
}
