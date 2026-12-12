import Crypto
import Foundation

/// The CirclePost edition this SDK implements (F1 plus errata E01–E04: provider-assigned
/// CircleIDs, formation routes under `/v1/formations/{formationID}`).
public enum CirclePostEdition {
    public static let current = "0.1.0-draft.23"
    public static let formationProfile = "circlepost-formation-async-v1"
}

/// The eleven fixed bounds and six configured values of a provider offer
/// (CP-RL-001 §1).
public struct CapabilityLimits: Sendable, Equatable {
    public let maxRetainedMessages: UInt64
    public let maxRetainedPayloadBytes: UInt64
    public let dataRequestsPerMemberPerMinute: UInt64
    public let controlRequestsPerMemberPerMinute: UInt64
    public let newAppendsPerMemberPerDay: UInt64
    /// Configured logical retention R in seconds.
    public let minimumRetentionSeconds: UInt64

    /// Fixed protocol values; any other advertised value is incompatible.
    public static let fixed: [String: UInt64] = [
        "maxMembers": 8,
        "maxMessageBytes": 65_536,
        "maxControlBodyBytes": 16_384,
        "maxRequestTargetBytes": 4_096,
        "maxRequestHeaderBytes": 16_384,
        "maxPageSize": 100,
        "maxPagePayloadBytes": 524_288,
        "maxLifetimeKeysPerMember": 64,
        "maxPushSubscriptionsPerMember": 1,
        "maxPushTokenBytes": 4_096,
        "pendingFormationSeconds": 86_400,
    ]

    init(json: JSONValue) throws {
        let configured = [
            "maxRetainedMessages", "maxRetainedPayloadBytes", "dataRequestsPerMemberPerMinute",
            "controlRequestsPerMemberPerMinute", "newAppendsPerMemberPerDay", "minimumRetentionSeconds",
        ]
        let r = try WireReader(json, "Capabilities.limits", allowed: Set(Self.fixed.keys).union(configured))
        for (name, value) in Self.fixed {
            guard try r.integer(name) == value else { throw r.fail(name) }
        }
        maxRetainedMessages = try r.integer("maxRetainedMessages")
        guard maxRetainedMessages >= 1 else { throw r.fail("maxRetainedMessages") }
        maxRetainedPayloadBytes = try r.integer("maxRetainedPayloadBytes")
        guard maxRetainedPayloadBytes >= 65_536 else { throw r.fail("maxRetainedPayloadBytes") }
        dataRequestsPerMemberPerMinute = try r.integer("dataRequestsPerMemberPerMinute", max: 187_649_984_473_769)
        controlRequestsPerMemberPerMinute = try r.integer("controlRequestsPerMemberPerMinute", max: 187_649_984_473_769)
        newAppendsPerMemberPerDay = try r.integer("newAppendsPerMemberPerDay", max: 1_125_899_906_842_623)
        guard dataRequestsPerMemberPerMinute >= 1, controlRequestsPerMemberPerMinute >= 1, newAppendsPerMemberPerDay >= 1
        else { throw r.fail("rates") }
        // 8*6*(D+C) and 8*A must stay safe integers (checked arithmetic).
        let (sum, o1) = dataRequestsPerMemberPerMinute.addingReportingOverflow(controlRequestsPerMemberPerMinute)
        let (nonces, o2) = sum.multipliedReportingOverflow(by: 48)
        let (appends, o3) = newAppendsPerMemberPerDay.multipliedReportingOverflow(by: 8)
        guard !o1, !o2, !o3, nonces <= JSONValue.maxSafeInteger, appends <= JSONValue.maxSafeInteger else {
            throw r.fail("rate envelope")
        }
        minimumRetentionSeconds = try r.integer("minimumRetentionSeconds", max: 7_776_000)
        guard minimumRetentionSeconds >= 86_461 else { throw r.fail("minimumRetentionSeconds") }
    }
}

/// Optional Push advertisement (CP-PM-001, CP-PT-001).
public struct PushCapability: Sendable, Equatable {
    public let platforms: Set<String>
    public let modes: Set<String>
}

/// Optional client-admission advertisement (CP-CA-001 §2). Parsed and
/// validated only: this SDK does not implement client admission, never sends
/// `CirclePost-Admission-Token` and never calls `POST /v1/admission/tokens`. A
/// provider that requires admission rejects this SDK's provision (and, with
/// `required == ["provision","activation"]`, its activation) with
/// `403 circlepost.admission_required`.
public struct ClientAdmissionCapability: Sendable, Equatable {
    public struct IssuerKey: Sendable, Equatable {
        /// Raw 32-octet SHA-256 of the DER SubjectPublicKeyInfo.
        public let tokenKeyID: Data
        /// DER SubjectPublicKeyInfo (RSASSA-PSS 2048), not interpreted here.
        public let publicKey: Data
        public let notAfter: UInt64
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

    /// Whether the provider requires an admission token for activation too.
    public var requiredForActivation: Bool { required.contains("activation") }

    init(json: JSONValue) throws {
        let r = try WireReader(json, "Capabilities.clientAdmission", allowed: [
            "profile", "required", "attesters", "tokenType", "issuerKeys", "issuance", "newCirclesPerHour",
        ])
        guard try r.string("profile") == Self.profile else { throw r.fail("profile") }
        func strings(_ v: JSONValue?, _ key: String) throws -> [String] {
            guard case let .array(items)? = v else { throw r.fail(key) }
            return try items.map { item in
                guard case let .string(s) = item else { throw r.fail(key) }
                return s
            }
        }
        required = try strings(r.members["required"], "required")
        guard required == ["provision"] || required == ["provision", "activation"] else { throw r.fail("required") }
        let attesters = try strings(r.members["attesters"], "attesters")
        guard (1...3).contains(attesters.count), Set(attesters).count == attesters.count,
              Set(attesters).isSubset(of: ["apple-app-attest", "android-key-attestation", "enrollment-token"])
        else { throw r.fail("attesters") }
        self.attesters = Set(attesters)
        guard try r.integer("tokenType") == 2 else { throw r.fail("tokenType") }
        guard case let .array(keys)? = r.members["issuerKeys"], (1...2).contains(keys.count) else { throw r.fail("issuerKeys") }
        issuerKeys = try keys.map { key in
            let k = try WireReader(key, "Capabilities.clientAdmission.issuerKeys", allowed: ["tokenKeyID", "publicKey", "notAfter"])
            guard let id = Base64URL.decodeCanonical(try k.string("tokenKeyID"), length: 32) else { throw k.fail("tokenKeyID") }
            let pkText = try k.string("publicKey")
            guard (1...1024).contains(pkText.utf8.count), let pk = Base64URL.decodeCanonical(pkText), !pk.isEmpty else {
                throw k.fail("publicKey")
            }
            // tokenKeyID = SHA-256(DER SPKI) (CP-CA-001 §2, RFC 9578 §6.5).
            guard Data(SHA256.hash(data: pk)) == id else { throw k.fail("tokenKeyID") }
            return IssuerKey(tokenKeyID: id, publicKey: pk, notAfter: try k.integer("notAfter", max: maxUnixSecond))
        }
        // Ordered by notAfter.
        guard zip(issuerKeys, issuerKeys.dropFirst()).allSatisfy({ $0.notAfter <= $1.notAfter }) else {
            throw r.fail("issuerKeys")
        }
        let issuance = try WireReader(r.members["issuance"] ?? .null, "Capabilities.clientAdmission.issuance", allowed: [
            "maxTokensPerRequest", "tokensPerCredentialPerDay", "requestsPerMinute",
        ])
        maxTokensPerRequest = try issuance.integer("maxTokensPerRequest")
        tokensPerCredentialPerDay = try issuance.integer("tokensPerCredentialPerDay")
        requestsPerMinute = try issuance.integer("requestsPerMinute")
        guard maxTokensPerRequest >= 1, tokensPerCredentialPerDay >= 1, requestsPerMinute >= 1 else {
            throw issuance.fail("positive")
        }
        newCirclesPerHour = try r.integer("newCirclesPerHour")
        guard newCirclesPerHour >= 1 else { throw r.fail("newCirclesPerHour") }
    }
}

/// Strictly validated discovery document (OpenAPI `Capabilities`, CP-0001 G.3).
/// Decoding succeeds only for a provider compatible with this SDK's edition.
public struct Capabilities: CirclePostWireObject, Sendable, Equatable {
    public let limits: CapabilityLimits
    public let supportedOptionalFeatures: Set<String>
    /// `nil` when Push is absent or advertised as unsupported.
    public let push: PushCapability?
    public let maxLiveCircles: UInt64
    /// Optional CP-CA-001 advertisement; `nil` when absent. Present exactly
    /// when `supportedOptionalFeatures` contains `client-admission`.
    public let clientAdmission: ClientAdmissionCapability?

    static let prohibitedFeatureNames: Set<String> = [
        "welcome-delivery", "delivery-receipts", "delivery-receipt", "read-receipts", "read-receipt",
        "endpoint-receipts", "acknowledgements", "cursors",
    ]

    public init(json: JSONValue) throws {
        let r = try WireReader(json, "Capabilities", allowed: [
            "protocol", "version", "limits", "retention", "welcomeDelivery", "push", "supportedCoreFeatures",
            "supportedOptionalFeatures", "formationProfiles", "namespaceCapacity", "clientAdmission",
        ])
        guard try r.string("protocol") == "CirclePost" else { throw r.fail("protocol") }
        guard try r.string("version") == CirclePostEdition.current else { throw r.fail("version") }
        limits = try CapabilityLimits(json: r.members["limits"] ?? .null)

        let retention = try WireReader(r.members["retention"] ?? .null, "Capabilities.retention", allowed: [
            "policy", "minimumSeconds", "maximumSeconds", "firstAdmissionSeconds", "maximumFutureIssuedSeconds",
        ])
        guard try retention.string("policy") == "time-based" else { throw retention.fail("policy") }
        guard try retention.integer("minimumSeconds") == limits.minimumRetentionSeconds,
              try retention.integer("maximumSeconds") == limits.minimumRetentionSeconds
        else { throw retention.fail("minimumSeconds") }
        guard try retention.integer("firstAdmissionSeconds") == 86_400 else { throw retention.fail("firstAdmissionSeconds") }
        guard try retention.integer("maximumFutureIssuedSeconds") == 60 else { throw retention.fail("maximumFutureIssuedSeconds") }

        let welcome = try WireReader(r.members["welcomeDelivery"] ?? .null, "Capabilities.welcomeDelivery", allowed: ["supported"])
        guard try welcome.bool("supported") == false else { throw welcome.fail("supported") }

        func featureList(_ key: String, max: Int) throws -> [String] {
            guard case let .array(items)? = r.members[key], items.count <= max else { throw r.fail(key) }
            let names = try items.map { item -> String in
                guard case let .string(s) = item, s.wholeMatch(of: /[a-z][a-z0-9-]{0,63}/) != nil else { throw r.fail(key) }
                return s
            }
            guard Set(names).count == names.count, Self.prohibitedFeatureNames.isDisjoint(with: names) else {
                throw r.fail(key)
            }
            return names
        }
        let core = try featureList("supportedCoreFeatures", max: 10)
        guard Set(core) == Set(WireContract.requiredCoreFeatures) else { throw r.fail("supportedCoreFeatures") }
        let optional = try featureList("supportedOptionalFeatures", max: 32)
        guard Set(optional).isDisjoint(with: core) else { throw r.fail("supportedOptionalFeatures") }
        supportedOptionalFeatures = Set(optional)
        guard try featureList("formationProfiles", max: 1) == [CirclePostEdition.formationProfile] else {
            throw r.fail("formationProfiles")
        }

        var push: PushCapability?
        if let pushJSON = r.members["push"] {
            let p = try WireReader(pushJSON, "Capabilities.push", allowed: [
                "supported", "platforms", "modes", "tokenProtectionProfile", "targetProfile",
            ])
            if try p.bool("supported") {
                func set(_ key: String, _ allowed: Set<String>) throws -> Set<String> {
                    guard case let .array(items)? = p.members[key], (1...2).contains(items.count) else { throw p.fail(key) }
                    let values = try items.map { item -> String in
                        guard case let .string(s) = item, allowed.contains(s) else { throw p.fail(key) }
                        return s
                    }
                    guard Set(values).count == values.count else { throw p.fail(key) }
                    return Set(values)
                }
                let platforms = try set("platforms", ["apns", "fcm"])
                let modes = try set("modes", ["generic-alert", "background-wakeup"])
                guard try p.string("tokenProtectionProfile") == "circlepost-push-token-v1" else { throw p.fail("tokenProtectionProfile") }
                guard try p.string("targetProfile") == "circlepost-native-target-v1" else { throw p.fail("targetProfile") }
                push = PushCapability(platforms: platforms, modes: modes)
            } else {
                guard p.members.count == 1 else { throw p.fail("supported") }
            }
        }
        // Positive Push requires the optional `push` name; negative/absent forbids it.
        guard (push != nil) == supportedOptionalFeatures.contains("push") else { throw r.fail("push") }
        self.push = push

        let ns = try WireReader(r.members["namespaceCapacity"] ?? .null, "Capabilities.namespaceCapacity", allowed: [
            "maxLiveCircles",
        ])
        maxLiveCircles = try ns.integer("maxLiveCircles")
        guard maxLiveCircles >= 1 else { throw ns.fail("maxLiveCircles") }

        // `clientAdmission` is present exactly when `client-admission` is advertised.
        if let admission = r.members["clientAdmission"] {
            clientAdmission = try ClientAdmissionCapability(json: admission)
        } else {
            clientAdmission = nil
        }
        guard (clientAdmission != nil) == supportedOptionalFeatures.contains("client-admission") else {
            throw r.fail("clientAdmission")
        }
    }

    /// The part of the offer that is durably pinned per Circle before first
    /// provision (CP-0001 G.3). Namespace ceilings and optional features may
    /// change compatibly and are not part of the pin.
    public var pinnedOffer: PinnedOffer { PinnedOffer(limits: limits) }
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

    init(limits: CapabilityLimits) {
        maxRetainedMessages = limits.maxRetainedMessages
        maxRetainedPayloadBytes = limits.maxRetainedPayloadBytes
        dataRequestsPerMemberPerMinute = limits.dataRequestsPerMemberPerMinute
        controlRequestsPerMemberPerMinute = limits.controlRequestsPerMemberPerMinute
        newAppendsPerMemberPerDay = limits.newAppendsPerMemberPerDay
        retentionSeconds = limits.minimumRetentionSeconds
    }
}
