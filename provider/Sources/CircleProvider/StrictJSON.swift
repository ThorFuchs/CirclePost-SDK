import Foundation
import JSON

/// The bounded strict JSON profile of CDA request bodies (`strictJSON` of
/// the Node provider): Swift-JSON parses strictly (UTF-8, no duplicate member
/// names); this adds the CDA profile on top: no byte order mark, depth 16,
/// at most 128 members or items per container, and numbers only as
/// canonical nonnegative safe integers of at most 16 digits.
enum StrictJSON {
    struct Invalid: Error {}

    static func parse(_ bytes: [UInt8], maxBytes: Int = 16384) throws(Invalid) -> JSON {
        guard !bytes.isEmpty, bytes.count <= maxBytes, !bytes.starts(with: [0xEF, 0xBB, 0xBF]) else { throw Invalid() }
        let value: JSON
        do { value = try JSON.parse(bytes) } catch { throw Invalid() }
        try check(value, depth: 1)
        return value
    }

    private static func check(_ value: JSON, depth: Int) throws(Invalid) {
        guard depth <= 16 else { throw Invalid() }
        switch value {
        case .object(let object):
            guard object.members.count <= 128 else { throw Invalid() }
            for member in object.members { try check(member.value, depth: depth + 1) }
        case .array(let items):
            guard items.count <= 128 else { throw Invalid() }
            for item in items { try check(item, depth: depth + 1) }
        case .number(let number):
            guard let text = try? number.numericText(style: .preserved), text.utf8.count <= 16,
                  Syntax.isDecimal(Substring(text)), let n = Int64(text), n <= 9_007_199_254_740_991 else { throw Invalid() }
        case .string, .boolean, .null:
            // Swift-JSON already refuses raw control characters and escaped
            // unpaired surrogates in strings.
            break
        }
    }

    /// RFC 8785 bytes of a value in this profile (sorted keys, short escapes,
    /// plain integers), the `canonical` function of the Node provider.
    static func canonical(_ value: JSON) throws -> [UInt8] {
        [UInt8](try JSONCanonicalWriter().write(value))
    }

    static func object(_ members: [(String, JSON)]) throws -> JSON {
        .object(try JSONObject(members: members.map { JSONMember($0.0, value: $0.1) }))
    }
}

extension JSON {
    /// The value when it is an object with exactly these member names.
    func exactObject(_ names: [String]) -> JSONObject? {
        guard case .object(let object) = self, object.members.count == names.count,
              names.allSatisfy({ object[$0] != nil }) else { return nil }
        return object
    }

    /// A safe nonnegative integer (the profile admits no other numbers).
    var safeInteger: Int64? {
        guard case .number(let number) = self else { return nil }
        return try? number.integer(as: Int64.self)
    }
}
