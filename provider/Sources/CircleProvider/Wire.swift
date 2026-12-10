import Foundation

/// One HTTP request as the edge received it: the raw request target, every
/// header occurrence in order and the exact body bytes. `body` is nil when
/// the request had no body framing at all.
public struct ProviderRequest: Sendable {
    public var method: String
    public var target: String
    public var headers: [ProviderHeader]
    public var body: [UInt8]?

    public init(method: String, target: String, headers: [ProviderHeader], body: [UInt8]?) {
        self.method = method
        self.target = target
        self.headers = headers
        self.body = body
    }
}

public struct ProviderHeader: Sendable, Hashable {
    public var name: String
    public var value: String

    public init(_ name: String, _ value: String) {
        self.name = name
        self.value = value
    }
}

/// The answer to one request. `problemCode` repeats the code of a problem
/// body for the request log; it is not sent separately.
public struct ProviderResponse: Sendable {
    public var status: Int
    public var headers: [ProviderHeader]
    public var body: [UInt8]
    public var problemCode: String?

    init(status: Int, headers: [ProviderHeader], body: [UInt8], problemCode: String? = nil) {
        self.status = status
        self.headers = headers
        self.body = body
        self.problemCode = problemCode
    }

    static func json(_ status: Int, _ value: WireJSON) -> ProviderResponse {
        ProviderResponse(
            status: status,
            headers: [ProviderHeader("Cache-Control", "no-store"), ProviderHeader("Content-Type", "application/json")],
            body: value.bytes)
    }

    static func problem(_ denial: Denial) -> ProviderResponse {
        let title: String
        switch (denial.status, denial.code) {
        case (_, "cda.authentication_required"): title = "Authentication required."
        case (_, "cda.resource_not_found"): title = "Resource not found."
        case (401, _): title = "Authentication failed."
        case (503, _): title = "Provider unavailable."
        default: title = "Request denied."
        }
        var members: [(String, WireJSON)] = [
            ("type", .string("about:blank")), ("title", .string(title)),
            ("status", .int(Int64(denial.status))), ("code", .string(denial.code)),
        ]
        members += denial.extra
        var headers = [ProviderHeader("Cache-Control", "no-store")]
        if denial.status == 401 { headers.append(ProviderHeader("WWW-Authenticate", "CDA-Signature realm=\"cda-v1\"")) }
        if denial.status == 429, let retryAfter = denial.retryAfter {
            headers.append(ProviderHeader("Retry-After", String(retryAfter)))
        }
        headers.append(ProviderHeader("Content-Type", "application/problem+json"))
        return ProviderResponse(status: denial.status, headers: headers, body: WireJSON.object(members).bytes,
                                problemCode: denial.code)
    }
}

/// A CDA problem answer. Thrown inside the provider so that each check reads
/// like the protocol text; it never escapes `CircleProvider.handle`.
struct Denial: Error, Sendable {
    var status: Int
    var code: String
    var extra: [(String, WireJSON)] = []
    var retryAfter: Int64? = nil

    init(_ status: Int, _ code: String, extra: [(String, WireJSON)] = [], retryAfter: Int64? = nil) {
        self.status = status
        self.code = "cda." + code
        self.extra = extra
        self.retryAfter = retryAfter
    }

    static var invalid: Denial { Denial(400, "invalid_request") }
    static var failed: Denial { Denial(401, "authentication_failed") }
    static var notFound: Denial { Denial(404, "resource_not_found") }
    static var unavailable: Denial { Denial(503, "provider_unavailable") }
    static var semantic: Denial { Denial(422, "semantic_error") }
    static var signatureExpired: Denial { Denial(401, "signature_expired") }
}

/// An internal inconsistency: the request is answered 503 and the
/// transaction rolls back (the Node provider revokes its execution).
struct ProviderFault: Error, CustomStringConvertible {
    var description: String
    init(_ description: String) { self.description = description }
}

/// Compact JSON output with JavaScript `JSON.stringify` spelling, so the
/// answers are byte-for-byte those of the Node provider.
indirect enum WireJSON: Sendable {
    case string(String)
    case int(Int64)
    case bool(Bool)
    case null
    case array([WireJSON])
    case object([(String, WireJSON)])

    var bytes: [UInt8] {
        var out: [UInt8] = []
        write(into: &out)
        return out
    }

    func write(into out: inout [UInt8]) {
        switch self {
        case .string(let s): WireJSON.writeString(s, into: &out)
        case .int(let n): out += Array(String(n).utf8)
        case .bool(let b): out += Array((b ? "true" : "false").utf8)
        case .null: out += Array("null".utf8)
        case .array(let items):
            out.append(UInt8(ascii: "["))
            for (i, item) in items.enumerated() {
                if i > 0 { out.append(UInt8(ascii: ",")) }
                item.write(into: &out)
            }
            out.append(UInt8(ascii: "]"))
        case .object(let members):
            out.append(UInt8(ascii: "{"))
            for (i, (key, value)) in members.enumerated() {
                if i > 0 { out.append(UInt8(ascii: ",")) }
                WireJSON.writeString(key, into: &out)
                out.append(UInt8(ascii: ":"))
                value.write(into: &out)
            }
            out.append(UInt8(ascii: "}"))
        }
    }

    static func writeString(_ s: String, into out: inout [UInt8]) {
        out.append(UInt8(ascii: "\""))
        for byte in s.utf8 {
            switch byte {
            case UInt8(ascii: "\""): out += [92, 34]
            case UInt8(ascii: "\\"): out += [92, 92]
            case 0x08: out += [92, UInt8(ascii: "b")]
            case 0x09: out += [92, UInt8(ascii: "t")]
            case 0x0A: out += [92, UInt8(ascii: "n")]
            case 0x0C: out += [92, UInt8(ascii: "f")]
            case 0x0D: out += [92, UInt8(ascii: "r")]
            case 0x00..<0x20:
                let hex = Array("0123456789abcdef".utf8)
                out += Array("\\u00".utf8) + [hex[Int(byte >> 4)], hex[Int(byte & 0xF)]]
            default: out.append(byte)
            }
        }
        out.append(UInt8(ascii: "\""))
    }
}

// MARK: - Shared syntax

enum Syntax {
    static let maxTime: Int64 = 253_402_300_799

    /// `^[A-Za-z0-9_-]{21}[AQgw]$`: a canonical base64url 16-byte identifier.
    static func isID(_ s: String) -> Bool {
        let u = Array(s.utf8)
        guard u.count == 22 else { return false }
        for b in u.prefix(21) where !isBase64URL(b) { return false }
        return "AQgw".utf8.contains(u[21])
    }

    /// 43 characters with a canonical last character: a 32-byte commitment.
    static func isCommitment(_ s: String) -> Bool {
        let u = Array(s.utf8)
        guard u.count == 43 else { return false }
        for b in u.prefix(42) where !isBase64URL(b) { return false }
        return "AEIMQUYcgkosw048".utf8.contains(u[42])
    }

    static func isBase64URL(_ b: UInt8) -> Bool {
        isAlnum(b) || b == UInt8(ascii: "_") || b == UInt8(ascii: "-")
    }

    static func isAlnum(_ b: UInt8) -> Bool {
        (b >= 0x30 && b <= 0x39) || (b >= 0x41 && b <= 0x5A) || (b >= 0x61 && b <= 0x7A)
    }

    static func isDigit(_ b: UInt8) -> Bool { b >= 0x30 && b <= 0x39 }

    /// HTTP token characters (`!#$%&'*+.^_|~`, digits, letters, backtick, `-`).
    static func isToken(_ s: String) -> Bool {
        guard !s.isEmpty else { return false }
        return s.utf8.allSatisfy { b in isAlnum(b) || "!#$%&'*+.^_|~`-".utf8.contains(b) }
    }

    /// `^(0|[1-9][0-9]*)$`.
    static func isDecimal(_ s: Substring) -> Bool {
        let u = Array(s.utf8)
        guard let first = u.first, u.allSatisfy(isDigit) else { return false }
        return first != UInt8(ascii: "0") || u.count == 1
    }

    /// A canonical decimal of at most 20 digits that is at most `max`.
    static func uint(_ s: Substring, max: UInt64 = .max) -> UInt64? {
        guard s.utf8.count <= 20, isDecimal(s), let n = UInt64(s), n <= max else { return nil }
        return n
    }

    /// `m1.<issued>.<ID>`, issued at most `maxTime - 86400`.
    static func messageIDIssued(_ s: String) -> Int64? {
        let parts = s.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3, parts[0] == "m1", parts[1].utf8.count <= 12, isDecimal(parts[1]),
              isID(String(parts[2])), let issued = Int64(parts[1]), issued <= maxTime - 86400 else { return nil }
        return issued
    }

    /// RFC 3339 seconds, as JavaScript's `toISOString` without milliseconds.
    static func isoSecond(_ seconds: Int64) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(seconds))
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        let c = calendar.dateComponents([.year, .month, .day, .hour, .minute, .second], from: date)
        func pad(_ n: Int?, _ width: Int) -> String {
            let s = String(n ?? 0)
            return String(repeating: "0", count: max(0, width - s.count)) + s
        }
        return "\(pad(c.year, 4))-\(pad(c.month, 2))-\(pad(c.day, 2))T\(pad(c.hour, 2)):\(pad(c.minute, 2)):\(pad(c.second, 2))Z"
    }
}

// MARK: - Base64

enum Base64 {
    static func url(_ bytes: [UInt8]) -> String {
        Data(bytes).base64EncodedString()
            .replacingOccurrences(of: "=", with: "")
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
    }

    static func standard(_ bytes: [UInt8]) -> String { Data(bytes).base64EncodedString() }

    /// Decodes canonical unpadded base64url of exactly `count` bytes.
    static func canonicalURL(_ s: String, count: Int) -> [UInt8]? {
        guard s.utf8.count == (count * 4 + 2) / 3, s.utf8.allSatisfy(Syntax.isBase64URL) else { return nil }
        var standard = s.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        standard += String(repeating: "=", count: (4 - standard.utf8.count % 4) % 4)
        guard let data = Data(base64Encoded: standard), data.count == count else { return nil }
        let bytes = [UInt8](data)
        return url(bytes) == s ? bytes : nil
    }

    /// An RFC 8941 byte sequence `:base64:` of exactly `count` bytes; padding
    /// may be omitted, but if present it must be complete.
    static func byteSequence(_ s: Substring, count: Int) -> [UInt8]? {
        let u = Array(s.utf8)
        guard u.count >= 3, u.first == UInt8(ascii: ":"), u.last == UInt8(ascii: ":") else { return nil }
        let raw = String(decoding: u[1..<(u.count - 1)], as: UTF8.self)
        var bare = Substring(raw)
        var padding = 0
        while bare.hasSuffix("=") { bare = bare.dropLast(); padding += 1 }
        guard padding <= 2, !bare.isEmpty,
              bare.utf8.allSatisfy({ Syntax.isAlnum($0) || $0 == UInt8(ascii: "+") || $0 == UInt8(ascii: "/") })
        else { return nil }
        let padded = String(bare) + String(repeating: "=", count: (4 - bare.utf8.count % 4) % 4)
        guard let data = Data(base64Encoded: padded), data.count == count else { return nil }
        let bytes = [UInt8](data)
        let encoded = standard(bytes)
        guard encoded.replacingOccurrences(of: "=", with: "") == String(bare) else { return nil }
        if padding > 0 && raw != encoded { return nil }
        return bytes
    }
}
