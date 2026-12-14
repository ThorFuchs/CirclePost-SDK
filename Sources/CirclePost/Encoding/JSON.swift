import Foundation

/// The bounded CirclePost JSON value domain (CP-0001 Appendix G): strict UTF-8,
/// no duplicate member names after unescaping, numbers are canonical
/// nonnegative integers up to 2^53-1, at most 16 nesting levels and at most
/// 128 members or items per container.
public indirect enum JSONValue: Equatable, Sendable {
    case null
    case bool(Bool)
    case integer(UInt64)
    case string(String)
    case array([JSONValue])
    case object([String: JSONValue])

    public static let maxSafeInteger: UInt64 = 9_007_199_254_740_991
    public static let maxDepth = 16
    public static let maxContainerEntries = 128

    public subscript(key: String) -> JSONValue? {
        if case let .object(members) = self { return members[key] } else { return nil }
    }
}

// MARK: - Strict parser

public enum StrictJSON {
    public static func parse(_ data: Data) throws -> JSONValue {
        var parser = Parser(bytes: Array(data))
        return try parser.parseDocument()
    }

    private struct Parser {
        let bytes: [UInt8]
        var index = 0

        init(bytes: [UInt8]) { self.bytes = bytes }

        mutating func parseDocument() throws -> JSONValue {
            if bytes.starts(with: [0xEF, 0xBB, 0xBF]) { throw fail("byte order mark") }
            guard isWellFormedUTF8(bytes) else { throw fail("invalid UTF-8") }
            skipWhitespace()
            let value = try parseValue(depth: 1)
            skipWhitespace()
            guard index == bytes.count else { throw fail("trailing data") }
            return value
        }

        func fail(_ reason: String) -> CirclePostEncodingError { .invalidJSON("\(reason) at \(index)") }

        mutating func skipWhitespace() {
            while index < bytes.count, [0x20, 0x09, 0x0A, 0x0D].contains(bytes[index]) { index += 1 }
        }

        mutating func expect(_ literal: String) throws {
            let lit = Array(literal.utf8)
            guard bytes.count - index >= lit.count, Array(bytes[index..<index + lit.count]) == lit else {
                throw fail("expected \(literal)")
            }
            index += lit.count
        }

        mutating func parseValue(depth: Int) throws -> JSONValue {
            guard index < bytes.count else { throw fail("unexpected end") }
            switch bytes[index] {
            case UInt8(ascii: "{"): return try parseObject(depth: depth)
            case UInt8(ascii: "["): return try parseArray(depth: depth)
            case UInt8(ascii: "\""): return .string(try parseString())
            case UInt8(ascii: "t"): try expect("true"); return .bool(true)
            case UInt8(ascii: "f"): try expect("false"); return .bool(false)
            case UInt8(ascii: "n"): try expect("null"); return .null
            case UInt8(ascii: "0")...UInt8(ascii: "9"): return .integer(try parseInteger())
            default: throw fail("unsupported token")
            }
        }

        mutating func parseObject(depth: Int) throws -> JSONValue {
            guard depth <= JSONValue.maxDepth else { throw fail("nesting too deep") }
            index += 1
            var members: [String: JSONValue] = [:]
            skipWhitespace()
            if index < bytes.count, bytes[index] == UInt8(ascii: "}") { index += 1; return .object(members) }
            while true {
                skipWhitespace()
                guard index < bytes.count, bytes[index] == UInt8(ascii: "\"") else { throw fail("expected name") }
                let name = try parseString()
                guard members[name] == nil else { throw fail("duplicate member name") }
                skipWhitespace()
                try expect(":")
                skipWhitespace()
                members[name] = try parseValue(depth: depth + 1)
                guard members.count <= JSONValue.maxContainerEntries else { throw fail("too many members") }
                skipWhitespace()
                guard index < bytes.count else { throw fail("unterminated object") }
                if bytes[index] == UInt8(ascii: ",") { index += 1; continue }
                if bytes[index] == UInt8(ascii: "}") { index += 1; return .object(members) }
                throw fail("expected , or }")
            }
        }

        mutating func parseArray(depth: Int) throws -> JSONValue {
            guard depth <= JSONValue.maxDepth else { throw fail("nesting too deep") }
            index += 1
            var items: [JSONValue] = []
            skipWhitespace()
            if index < bytes.count, bytes[index] == UInt8(ascii: "]") { index += 1; return .array(items) }
            while true {
                skipWhitespace()
                items.append(try parseValue(depth: depth + 1))
                guard items.count <= JSONValue.maxContainerEntries else { throw fail("too many items") }
                skipWhitespace()
                guard index < bytes.count else { throw fail("unterminated array") }
                if bytes[index] == UInt8(ascii: ",") { index += 1; continue }
                if bytes[index] == UInt8(ascii: "]") { index += 1; return .array(items) }
                throw fail("expected , or ]")
            }
        }

        mutating func parseInteger() throws -> UInt64 {
            let start = index
            while index < bytes.count, bytes[index] >= 0x30, bytes[index] <= 0x39 { index += 1 }
            if index < bytes.count, [UInt8(ascii: "."), UInt8(ascii: "e"), UInt8(ascii: "E")].contains(bytes[index]) {
                throw fail("non-integer number")
            }
            let digits = Array(bytes[start..<index])
            guard digits.count == 1 || digits[0] != 0x30 else { throw fail("leading zero") }
            guard digits.count <= 16, let value = UInt64(String(decoding: digits, as: UTF8.self)),
                  value <= JSONValue.maxSafeInteger else { throw fail("integer out of range") }
            return value
        }

        mutating func parseHex4() throws -> UInt16 {
            guard bytes.count - index >= 4,
                  let v = UInt16(String(decoding: bytes[index..<index + 4], as: UTF8.self), radix: 16)
            else { throw fail("bad unicode escape") }
            index += 4
            return v
        }

        mutating func parseString() throws -> String {
            index += 1
            var scalars = String.UnicodeScalarView()
            var raw: [UInt8] = []
            func flush() { scalars.append(contentsOf: String(decoding: raw, as: UTF8.self).unicodeScalars); raw.removeAll() }
            while true {
                guard index < bytes.count else { throw fail("unterminated string") }
                let c = bytes[index]
                if c == UInt8(ascii: "\"") { index += 1; flush(); return String(scalars) }
                if c < 0x20 { throw fail("control character in string") }
                if c != UInt8(ascii: "\\") { raw.append(c); index += 1; continue }
                flush()
                index += 1
                guard index < bytes.count else { throw fail("bad escape") }
                let e = bytes[index]; index += 1
                switch e {
                case UInt8(ascii: "\""): scalars.append("\"")
                case UInt8(ascii: "\\"): scalars.append("\\")
                case UInt8(ascii: "/"): scalars.append("/")
                case UInt8(ascii: "b"): scalars.append("\u{08}")
                case UInt8(ascii: "f"): scalars.append("\u{0C}")
                case UInt8(ascii: "n"): scalars.append("\n")
                case UInt8(ascii: "r"): scalars.append("\r")
                case UInt8(ascii: "t"): scalars.append("\t")
                case UInt8(ascii: "u"):
                    let unit = try parseHex4()
                    if (0xD800...0xDBFF).contains(unit) {
                        guard bytes.count - index >= 2, bytes[index] == UInt8(ascii: "\\"), bytes[index + 1] == UInt8(ascii: "u")
                        else { throw fail("unpaired surrogate") }
                        index += 2
                        let low = try parseHex4()
                        guard (0xDC00...0xDFFF).contains(low) else { throw fail("unpaired surrogate") }
                        let value = 0x10000 + ((UInt32(unit) - 0xD800) << 10) + (UInt32(low) - 0xDC00)
                        scalars.append(Unicode.Scalar(value)!)
                    } else {
                        guard let scalar = Unicode.Scalar(unit) else { throw fail("unpaired surrogate") }
                        scalars.append(scalar)
                    }
                default: throw fail("bad escape")
                }
            }
        }
    }
}

// MARK: - RFC 8785 JSON Canonicalization Scheme

public enum JCS {
    /// Canonical UTF-8 bytes per RFC 8785 for the CirclePost JSON domain (integers only).
    public static func canonicalize(_ value: JSONValue) -> Data {
        var out = ""
        write(value, into: &out)
        return Data(out.utf8)
    }

    public static func canonicalize(_ data: Data) throws -> Data {
        canonicalize(try StrictJSON.parse(data))
    }

    private static func write(_ value: JSONValue, into out: inout String) {
        switch value {
        case .null: out += "null"
        case let .bool(b): out += b ? "true" : "false"
        case let .integer(i): out += String(i)
        case let .string(s): writeString(s, into: &out)
        case let .array(items):
            out += "["
            for (i, item) in items.enumerated() {
                if i > 0 { out += "," }
                write(item, into: &out)
            }
            out += "]"
        case let .object(members):
            out += "{"
            // RFC 8785 §3.2.3: sort by UTF-16 code units.
            let keys = members.keys.sorted { Array($0.utf16).lexicographicallyPrecedes(Array($1.utf16)) }
            for (i, key) in keys.enumerated() {
                if i > 0 { out += "," }
                writeString(key, into: &out)
                out += ":"
                write(members[key]!, into: &out)
            }
            out += "}"
        }
    }

    private static func writeString(_ s: String, into out: inout String) {
        out += "\""
        for scalar in s.unicodeScalars {
            switch scalar {
            case "\"": out += "\\\""
            case "\\": out += "\\\\"
            case "\u{08}": out += "\\b"
            case "\u{0C}": out += "\\f"
            case "\n": out += "\\n"
            case "\r": out += "\\r"
            case "\t": out += "\\t"
            default:
                if scalar.value < 0x20 {
                    let hex = String(scalar.value, radix: 16)
                    out += "\\u" + String(repeating: "0", count: 4 - hex.count) + hex
                } else {
                    out.unicodeScalars.append(scalar)
                }
            }
        }
        out += "\""
    }
}

/// RFC 3629 well-formedness: shortest form only, no surrogates, at most
/// U+10FFFF. Implemented here because `String(validating:as:)` needs
/// iOS 18 / macOS 15 and Foundation's decoders differ across platforms.
func isWellFormedUTF8(_ bytes: [UInt8]) -> Bool {
    var i = 0
    let n = bytes.count
    while i < n {
        let b0 = bytes[i]
        if b0 < 0x80 { i += 1; continue }
        let count: Int
        var lower: UInt8 = 0x80
        var upper: UInt8 = 0xBF
        switch b0 {
        case 0xC2...0xDF: count = 1
        case 0xE0: count = 2; lower = 0xA0
        case 0xE1...0xEC, 0xEE...0xEF: count = 2
        case 0xED: count = 2; upper = 0x9F
        case 0xF0: count = 3; lower = 0x90
        case 0xF1...0xF3: count = 3
        case 0xF4: count = 3; upper = 0x8F
        default: return false
        }
        guard n - i > count else { return false }
        guard (lower...upper).contains(bytes[i + 1]) else { return false }
        for k in stride(from: 2, through: count, by: 1) {
            guard (0x80...0xBF).contains(bytes[i + k]) else { return false }
        }
        i += count + 1
    }
    return true
}
