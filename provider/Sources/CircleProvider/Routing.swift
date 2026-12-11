/// The CDA operations, as the request target names them.
enum RouteKind: String, Sendable {
    case discovery, provision, activate, abort, head, append, fetch, leave
    case rotationRegister = "rotation-register"
    case rotationConfirm = "rotation-confirm"
    case pushRegister = "push-register"
    case pushUnregister = "push-unregister"

    /// Operations whose request carries content (and so a signed digest).
    var hasContent: Bool {
        switch self {
        case .provision, .activate, .abort, .append, .rotationRegister, .pushRegister: true
        default: false
        }
    }

    var isFormation: Bool { self == .activate || self == .abort || self == .provision }

    /// The control lane of the per-member request budget.
    var isControl: Bool { self == .leave || self == .rotationRegister || self == .rotationConfirm || isFormation }
}

struct Route: Sendable {
    var kind: RouteKind
    var method: String
    var target: String
    /// The Provider-assigned CircleID: from the path on the /v1/circles
    /// routes; for the formation routes the provider fills it in once the
    /// FormationID resolves to a current record.
    var circleID: String = ""
    /// The client FormationID of the three formation routes
    /// (/v1/formations/{formationID}); empty on every other route.
    var formationID: String = ""
    var memberID: String?
    var keyID: String?
    var after: UInt64 = 0
    var afterText: String = ""
    var limit: Substring?
    var atHead: UInt64 = 0
}

/// Classifies the raw request target exactly as `classifyRawTarget` of the
/// Node provider (src/http-auth.mjs).
enum Routing {
    private static let table: [(String, [String], RouteKind)] = [
        ("GET", ["v1", "capabilities"], .discovery),
        // Formation operations are scoped by the client FormationID
        // (CDA-E04); every other operation by the Provider-assigned CircleID.
        ("PUT", ["v1", "formations", ":formationID"], .provision),
        ("POST", ["v1", "formations", ":formationID", "activation"], .activate),
        ("POST", ["v1", "formations", ":formationID", "formation-abort"], .abort),
        ("GET", ["v1", "circles", ":circleID", "head"], .head),
        ("POST", ["v1", "circles", ":circleID", "messages"], .append),
        ("GET", ["v1", "circles", ":circleID", "messages"], .fetch),
        ("POST", ["v1", "circles", ":circleID", "leave"], .leave),
        ("PUT", ["v1", "circles", ":circleID", "members", ":memberID", "authorization-key-rotations", ":keyID"], .rotationRegister),
        ("POST", ["v1", "circles", ":circleID", "members", ":memberID", "authorization-key-rotations", ":keyID", "confirm"], .rotationConfirm),
        ("PUT", ["v1", "circles", ":circleID", "push-subscriptions", ":subscriptionID"], .pushRegister),
        ("DELETE", ["v1", "circles", ":circleID", "push-subscriptions", ":subscriptionID"], .pushUnregister),
    ]

    private static let receipts: Set<String> = [
        "receipts", "delivery-receipts", "read-receipts", "endpoint-receipts",
        "acknowledgements", "acks", "cursors", "read-markers",
    ]

    static func classify(method: String, target: String) throws(Denial) -> Route {
        if target.utf8.count > 4096 { throw Denial(414, "invalid_request") }
        guard Syntax.isToken(method) else { throw .invalid }
        let pieces = target.split(separator: "?", omittingEmptySubsequences: false)
        let path = pieces[0]
        let query: Substring? = pieces.count > 1 ? pieces[1] : nil
        let pathOK = path.utf8.allSatisfy { Syntax.isAlnum($0) || $0 == UInt8(ascii: "_") || $0 == UInt8(ascii: "/") || $0 == UInt8(ascii: "-") }
        let queryOK = query.map { q in
            !q.isEmpty && q.utf8.allSatisfy { Syntax.isAlnum($0) || "_=&-".utf8.contains($0) }
        } ?? true
        guard pieces.count <= 2, path.hasPrefix("/"), !path.contains("//"), pathOK, queryOK else { throw .invalid }
        let seg = path.dropFirst().split(separator: "/", omittingEmptySubsequences: false).map(String.init)
        if seg.count > 2, seg[0] == "v1", seg[1] == "circles", !seg[2].isEmpty {
            let welcomes = seg.count > 3 && seg[3] == "welcomes" && (seg.count == 4 || (seg.count == 5 && seg[4].isEmpty))
            if welcomes || seg.dropFirst(3).contains(where: receipts.contains) { throw .notFound }
        }
        for (m, pattern, kind) in table {
            guard method == m, pattern.count == seg.count,
                  zip(pattern, seg).allSatisfy({ $0.hasPrefix(":") || $0 == $1 }) else { continue }
            var route = Route(kind: kind, method: method, target: target)
            for (p, s) in zip(pattern, seg) where p.hasPrefix(":") {
                guard Syntax.isID(s) else { throw .invalid }
                switch p {
                case ":circleID": route.circleID = s
                case ":formationID": route.formationID = s
                case ":memberID": route.memberID = s
                case ":keyID": route.keyID = s
                default: break
                }
            }
            switch kind {
            case .fetch:
                guard let q = query, q.hasPrefix("after=") else { throw .invalid }
                let parts = q.dropFirst("after=".count).split(separator: "&", omittingEmptySubsequences: false)
                guard parts.count <= 2, Syntax.isDecimal(parts[0]), let after = Syntax.uint(parts[0]) else { throw .invalid }
                if parts.count == 2 {
                    let limit = parts[1]
                    let digits = limit.dropFirst("limit=".count)
                    guard limit.hasPrefix("limit="), Syntax.isDecimal(digits), digits.first != "0" else { throw .invalid }
                    route.limit = digits
                }
                route.after = after
                route.afterText = String(parts[0])
            case .append:
                guard let q = query, q.hasPrefix("atHead="),
                      let atHead = Syntax.uint(q.dropFirst("atHead=".count), max: UInt64.max - 1) else { throw .invalid }
                route.atHead = atHead
            default:
                if query != nil { throw .invalid }
            }
            return route
        }
        throw .notFound
    }
}
