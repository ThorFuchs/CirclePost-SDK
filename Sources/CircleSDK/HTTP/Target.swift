import Foundation

/// The pinned canonical HTTPS provider origin (CDA-FP-001 `providerOrigin`),
/// e.g. `https://provider.example` or `https://provider.example:8443`.
public struct ProviderOrigin: Hashable, Sendable, CustomStringConvertible {
    public let text: String

    public init(_ text: String) throws {
        guard text.hasPrefix("https://") else { throw CDAEncodingError.invalidOrigin(text) }
        let authority = text.dropFirst("https://".count)
        let parts = authority.split(separator: ":", omittingEmptySubsequences: false)
        guard (1...2).contains(parts.count), let host = parts.first, !host.isEmpty,
              host.utf8.allSatisfy({ ($0 >= 0x61 && $0 <= 0x7A) || ($0 >= 0x30 && $0 <= 0x39) || $0 == 0x2D || $0 == 0x2E }),
              !host.hasPrefix("."), !host.hasSuffix("."), !host.contains("..")
        else { throw CDAEncodingError.invalidOrigin(text) }
        if parts.count == 2 {
            guard let port = UInt16(parts[1]), port > 0, String(port) == parts[1], port != 443 else {
                throw CDAEncodingError.invalidOrigin(text)
            }
        }
        self.text = text
    }

    public var description: String { text }
}

/// An origin-form request target in the canonical CDA grammar (CDA-AP-001 §13):
/// path of ASCII letters, digits, `-`, `_` and `/` with no empty segments,
/// no trailing slash; optional nonempty query of letters, digits, `-`, `_`,
/// `=` and `&`. Clients always send exactly this form.
public struct CanonicalTarget: Hashable, Sendable {
    public let path: String
    public let query: String?

    public init(path: String, query: String? = nil) throws {
        let p = Array(path.utf8)
        guard p.first == UInt8(ascii: "/"), p.count > 1, p.last != UInt8(ascii: "/"),
              p.allSatisfy({ Self.isPathByte($0) }), !path.contains("//")
        else { throw CDAEncodingError.invalidTarget(path) }
        if let query {
            guard !query.isEmpty, query.utf8.allSatisfy({ Self.isQueryByte($0) }) else {
                throw CDAEncodingError.invalidTarget("\(path)?\(query)")
            }
        }
        self.path = path
        self.query = query
    }

    public var originForm: String { query.map { "\(path)?\($0)" } ?? path }

    public func uri(at origin: ProviderOrigin) -> String { origin.text + originForm }

    private static func isUnreserved(_ c: UInt8) -> Bool {
        (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A) || (c >= 0x30 && c <= 0x39) || c == 0x2D || c == 0x5F
    }
    private static func isPathByte(_ c: UInt8) -> Bool { isUnreserved(c) || c == 0x2F }
    private static func isQueryByte(_ c: UInt8) -> Bool { isUnreserved(c) || c == 0x3D || c == 0x26 }
}
