import Foundation
import JSON

/// The provider's service offer, derived from the discovery fixture
/// (protocol/fixtures/capabilities-core.json), never defaulted. Namespace
/// capacity is `maxLiveCircles` only (CDA-RL-001 §6, CDA-E04): there is no
/// lifetime ceiling, because the provider generates every CircleID.
public struct ServiceOffer: Sendable, Equatable {
    public var origin: String
    public var retentionSeconds: Int64
    public var maxRetainedMessages: Int64
    public var maxRetainedPayloadBytes: Int64
    public var dataRequestsPerMemberPerMinute: Int64
    public var controlRequestsPerMemberPerMinute: Int64
    public var newAppendsPerMemberPerDay: Int64
    public var maxLiveCircles: Int64

    /// The authority (`host[:port]`) of the https origin the clients pin.
    public var authority: String

    public struct Invalid: Error, CustomStringConvertible {
        public var description: String
    }
}

/// The discovery document and the offer derived from it.
public struct Capabilities: Sendable {
    /// The CDA edition this provider implements; the fixture must name it
    /// exactly (CDA-0001 §3.3: exact edition equality, no fallback).
    public static let edition = "0.1.0-draft.22"

    public var offer: ServiceOffer
    /// The compact discovery answer (`JSON.stringify` of the fixture).
    var discoveryBody: WireJSON

    public init(fixture bytes: [UInt8], origin: String) throws {
        let json = try JSON.parse(bytes)
        guard case .object(let root) = json, root["protocol"]?.stringValue == "CDA",
              root["push"]?.objectValue?["supported"]?.booleanValue == false,
              let limits = root["limits"]?.objectValue, let capacity = root["namespaceCapacity"]?.objectValue
        else { throw ServiceOffer.Invalid(description: "unexpected capabilities fixture") }
        guard root["version"]?.stringValue == Capabilities.edition else {
            throw ServiceOffer.Invalid(description: "the capabilities fixture is not edition \(Capabilities.edition)")
        }
        // Exactly maxLiveCircles, as validateServiceOffer of the Node provider
        // takes the namespaceCapacity fields as offer fields.
        guard capacity.members.map(\.key.string) == ["maxLiveCircles"] else {
            throw ServiceOffer.Invalid(description: "namespaceCapacity must hold exactly maxLiveCircles")
        }
        func integer(_ object: JSONObject, _ name: String, _ low: Int64, _ high: Int64 = 9_007_199_254_740_991) throws -> Int64 {
            guard let n = object[name]?.safeInteger, n >= low, n <= high else {
                throw ServiceOffer.Invalid(description: "invalid offer integer \(name)")
            }
            return n
        }
        guard let authority = Capabilities.canonicalOriginAuthority(origin) else {
            throw ServiceOffer.Invalid(description: "the origin must be a canonical https origin")
        }
        offer = ServiceOffer(
            origin: origin,
            retentionSeconds: try integer(limits, "minimumRetentionSeconds", 86461, 7_776_000),
            maxRetainedMessages: try integer(limits, "maxRetainedMessages", 1),
            maxRetainedPayloadBytes: try integer(limits, "maxRetainedPayloadBytes", 65536),
            dataRequestsPerMemberPerMinute: try integer(limits, "dataRequestsPerMemberPerMinute", 1),
            controlRequestsPerMemberPerMinute: try integer(limits, "controlRequestsPerMemberPerMinute", 1),
            newAppendsPerMemberPerDay: try integer(limits, "newAppendsPerMemberPerDay", 1),
            maxLiveCircles: try integer(capacity, "maxLiveCircles", 1),
            authority: authority)
        // validateServiceOffer: the derived per-Circle bounds stay safe integers.
        guard 48 * (offer.dataRequestsPerMemberPerMinute + offer.controlRequestsPerMemberPerMinute) <= 9_007_199_254_740_991,
              8 * offer.newAppendsPerMemberPerDay <= 9_007_199_254_740_991 else {
            throw ServiceOffer.Invalid(description: "invalid derived offer bound")
        }
        discoveryBody = try Capabilities.wire(json)
    }

    /// `https://host[:port]` exactly as `new URL(v).origin` spells it
    /// (lowercase host, no default port, no path), at most 512 characters.
    static func canonicalOriginAuthority(_ origin: String) -> String? {
        guard origin.utf8.count <= 512, origin.hasPrefix("https://"),
              let url = URL(string: origin), url.scheme == "https", let host = url.host, !host.isEmpty,
              url.path.isEmpty, url.query == nil, url.fragment == nil, url.user == nil, url.password == nil
        else { return nil }
        let authority = url.port.map { $0 == 443 ? host : "\(host):\($0)" } ?? host
        guard "https://" + authority == origin, host == host.lowercased() else { return nil }
        return authority
    }

    private static func wire(_ json: JSON) throws -> WireJSON {
        switch json {
        case .object(let object): return .object(try object.members.map { ($0.key.string, try wire($0.value)) })
        case .array(let items): return .array(try items.map(wire))
        case .string(let s): return .string(s)
        case .boolean(let b): return .bool(b)
        case .null: return .null
        case .number(let n): return .int(try n.integer(as: Int64.self))
        }
    }
}
