import Foundation

/// Errors raised when a value violates a CirclePost wire domain.
public enum CirclePostEncodingError: Error, Equatable, Sendable {
    case invalidIdentifier(String)
    case invalidDecimal(String)
    case invalidMessageID(String)
    case invalidTarget(String)
    case invalidOrigin(String)
    case invalidJSON(String)
}

/// A 16-octet random identifier carried as exactly 22 characters of canonical
/// unpadded base64url (CircleID, MemberID, keyID, nonce, formationID).
public struct Identifier16: Hashable, Sendable, CustomStringConvertible {
    public let bytes: Data
    public let text: String

    public init(bytes: Data) throws {
        guard bytes.count == 16 else { throw CirclePostEncodingError.invalidIdentifier("\(bytes.count) octets") }
        self.bytes = bytes
        self.text = Base64URL.encode(bytes)
    }

    public init(_ text: String) throws {
        guard text.utf8.count == 22, let bytes = Base64URL.decodeCanonical(text, length: 16) else {
            throw CirclePostEncodingError.invalidIdentifier(text)
        }
        self.bytes = bytes
        self.text = text
    }

    /// 128 bits from the system CSPRNG.
    public static func random() -> Identifier16 {
        var generator = SystemRandomNumberGenerator()
        let bytes = Data((0..<16).map { _ in UInt8.random(in: .min ... .max, using: &generator) })
        return try! Identifier16(bytes: bytes)
    }

    public var description: String { text }
}

/// Provider-assigned at the first admitted provision (CP-FP-001 §6.1); a
/// client never proposes one.
public typealias CircleID = Identifier16
/// Client-chosen scope of one formation attempt; addresses the three
/// formation routes and is the MLS group_id (CP-FP-001 §1, CP-MLS-001 §2).
public typealias FormationID = Identifier16
public typealias MemberID = Identifier16
public typealias KeyID = Identifier16
public typealias SignatureNonce = Identifier16

/// Canonical unsigned decimal used for CirclePost sequences and cursors at the JSON
/// boundary. Exact UInt64; no leading zeros, sign or whitespace.
public enum CanonicalDecimal {
    public static func parse(_ text: String) throws -> UInt64 {
        let utf8 = Array(text.utf8)
        guard !utf8.isEmpty, utf8.count <= 20, utf8.allSatisfy({ $0 >= 0x30 && $0 <= 0x39 }),
              utf8.count == 1 || utf8[0] != 0x30, let value = UInt64(text)
        else { throw CirclePostEncodingError.invalidDecimal(text) }
        return value
    }

    public static func format(_ value: UInt64) -> String { String(value) }
}

/// Sender-scoped, timestamp-bound message identifier
/// `m1.<UTC Unix second>.<base64url of 16 random octets>` (CP-RT-001).
public struct MessageID: Hashable, Sendable, CustomStringConvertible {
    public let issuedAt: UInt64
    public let random: Identifier16
    public var text: String { "m1.\(issuedAt).\(random.text)" }
    public var description: String { text }

    /// `issuedAt` is a UTC second up to 9999-12-31T23:59:59Z (CP-0001 G.1).
    public init(issuedAt: UInt64, random: Identifier16 = .random()) throws {
        guard issuedAt <= 253_402_300_799 else { throw CirclePostEncodingError.invalidMessageID("issuedAt \(issuedAt)") }
        self.issuedAt = issuedAt
        self.random = random
    }

    public init(_ text: String) throws {
        let parts = text.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3, parts[0] == "m1", parts[1].utf8.count <= 12,
              let seconds = try? CanonicalDecimal.parse(String(parts[1])),
              let random = try? Identifier16(String(parts[2]))
        else { throw CirclePostEncodingError.invalidMessageID(text) }
        try self.init(issuedAt: seconds, random: random)
    }
}
