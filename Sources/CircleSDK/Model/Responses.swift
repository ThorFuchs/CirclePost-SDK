import Foundation

/// Strict response decoding: bounded duplicate-free JSON first (Appendix G),
/// then exact schema mapping with unknown members rejected.
public enum CirclePostResponse {
    public static func decode<T: CirclePostWireObject>(_ type: T.Type, from data: Data) throws -> T {
        try T(json: StrictJSON.parse(data))
    }
}

public protocol CirclePostWireObject {
    init(json: JSONValue) throws
}

public enum CircleState: String, Sendable, Equatable {
    case active, closed
}

/// Field-level reader that enforces required/optional/unknown members.
struct WireReader {
    let members: [String: JSONValue]
    let type: String

    init(_ json: JSONValue, _ type: String, allowed: Set<String>) throws {
        guard case let .object(members) = json else { throw CirclePostEncodingError.invalidJSON("\(type): not an object") }
        let unknown = Set(members.keys).subtracting(allowed)
        guard unknown.isEmpty else { throw CirclePostEncodingError.invalidJSON("\(type): unknown members \(unknown.sorted())") }
        self.members = members
        self.type = type
    }

    func fail(_ key: String) -> CirclePostEncodingError { .invalidJSON("\(type).\(key)") }

    func string(_ key: String) throws -> String {
        guard case let .string(s)? = members[key] else { throw fail(key) }
        return s
    }
    func optionalString(_ key: String) throws -> String? {
        guard let v = members[key] else { return nil }
        guard case let .string(s) = v else { throw fail(key) }
        return s
    }
    func integer(_ key: String, max: UInt64 = JSONValue.maxSafeInteger) throws -> UInt64 {
        guard case let .integer(i)? = members[key], i <= max else { throw fail(key) }
        return i
    }
    func optionalInteger(_ key: String, max: UInt64 = JSONValue.maxSafeInteger) throws -> UInt64? {
        guard members[key] != nil else { return nil }
        return try integer(key, max: max)
    }
    func bool(_ key: String) throws -> Bool {
        guard case let .bool(b)? = members[key] else { throw fail(key) }
        return b
    }
    func decimal(_ key: String, positive: Bool = false) throws -> UInt64 {
        let v = try CanonicalDecimal.parse(string(key))
        guard !positive || v > 0 else { throw fail(key) }
        return v
    }
    func optionalDecimal(_ key: String, positive: Bool = false) throws -> UInt64? {
        guard members[key] != nil else { return nil }
        return try decimal(key, positive: positive)
    }
    func state(_ key: String) throws -> CircleState {
        guard let s = CircleState(rawValue: try string(key)) else { throw fail(key) }
        return s
    }
    func timestamp(_ key: String) throws -> String {
        let s = try string(key)
        guard UTCTimestamp.unixSeconds(s) != nil else { throw fail(key) }
        return s
    }
}

/// RFC 3339 UTC timestamps in the exact 20-character CirclePost form
/// `YYYY-MM-DDTHH:MM:SSZ` (CP-0001 G.1): proleptic Gregorian calendar, no
/// leap second, offsets, fractions or lowercase designators.
public enum UTCTimestamp {
    /// Unix seconds for a valid timestamp, or `nil`.
    public static func unixSeconds(_ text: String) -> UInt64? {
        guard let m = text.wholeMatch(of: /([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):([0-9]{2})Z/),
              let y = Int(m.1), let mo = Int(m.2), let d = Int(m.3),
              let h = Int(m.4), let mi = Int(m.5), let s = Int(m.6),
              y >= 1970, (1...12).contains(mo), h < 24, mi < 60, s < 60
        else { return nil }
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
        let monthDays = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
        guard (1...monthDays[mo - 1]).contains(d) else { return nil }
        // Days from civil (Howard Hinnant), exact for the proleptic Gregorian calendar.
        let yy = mo <= 2 ? y - 1 : y
        let era = yy / 400
        let yoe = yy - era * 400
        let doy = (153 * (mo + (mo > 2 ? -3 : 9)) + 2) / 5 + d - 1
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy
        let days = era * 146_097 + doe - 719_468
        return UInt64(days * 86_400 + h * 3_600 + mi * 60 + s)
    }
}

/// Maximum exact UTC Unix second representable in CirclePost (Appendix G).
let maxUnixSecond: UInt64 = 253_402_300_799

public struct LogHead: CirclePostWireObject, Sendable, Equatable {
    public let state: CircleState
    public let head: UInt64
    public let retentionFloor: UInt64
    public let minimumRetentionSeconds: UInt64
    public let closedAt: UInt64?

    public init(json: JSONValue) throws {
        let r = try WireReader(json, "LogHead", allowed: ["state", "head", "retentionFloor", "minimumRetentionSeconds", "closedAt"])
        state = try r.state("state")
        head = try r.decimal("head")
        retentionFloor = try r.decimal("retentionFloor", positive: true)
        minimumRetentionSeconds = try r.integer("minimumRetentionSeconds", max: 7_776_000)
        guard minimumRetentionSeconds >= 86_461 else { throw r.fail("minimumRetentionSeconds") }
        closedAt = try r.optionalInteger("closedAt", max: maxUnixSecond)
        guard (state == .closed) == (closedAt != nil) else { throw r.fail("closedAt") }
    }
}

public struct PayloadDigest: Sendable, Equatable {
    public let sha256: Data
}

public struct AppendReceipt: CirclePostWireObject, Sendable, Equatable {
    public let messageID: MessageID
    public let sequence: UInt64
    public let payloadDigest: PayloadDigest
    public let storedAt: String

    public init(json: JSONValue) throws {
        let r = try WireReader(json, "AppendReceipt", allowed: ["messageID", "sequence", "payloadDigest", "storedAt"])
        messageID = try MessageID(r.string("messageID"))
        sequence = try r.decimal("sequence", positive: true)
        let d = try WireReader(r.members["payloadDigest"] ?? .null, "AppendReceipt.payloadDigest", allowed: ["algorithm", "value"])
        guard try d.string("algorithm") == "sha-256",
              let digest = Base64URL.decodeCanonical(try d.string("value"), length: 32)
        else { throw r.fail("payloadDigest") }
        payloadDigest = PayloadDigest(sha256: digest)
        storedAt = try r.timestamp("storedAt")
    }
}

public struct LogMessage: CirclePostWireObject, Sendable, Equatable {
    public let messageID: MessageID
    public let senderMemberID: MemberID
    public let sequence: UInt64
    public let storedAt: String
    /// Exact opaque payload bytes (one TLS-serialized MLS PrivateMessage for conforming clients).
    public let payload: Data

    public init(json: JSONValue) throws {
        let r = try WireReader(json, "LogMessage", allowed: ["messageID", "senderMemberID", "sequence", "storedAt", "payload"])
        messageID = try MessageID(r.string("messageID"))
        senderMemberID = try MemberID(r.string("senderMemberID"))
        sequence = try r.decimal("sequence", positive: true)
        storedAt = try r.timestamp("storedAt")
        guard let bytes = Base64URL.decodeCanonical(try r.string("payload")), (1...65_536).contains(bytes.count) else {
            throw r.fail("payload")
        }
        payload = bytes
    }
}

public struct MessagePage: CirclePostWireObject, Sendable, Equatable {
    public let messages: [LogMessage]
    public let nextCursor: UInt64
    public let headAtRead: UInt64
    public let retentionFloorAtRead: UInt64
    public let hasMore: Bool
    public let stateAtRead: CircleState
    public let closedAt: UInt64?

    public init(json: JSONValue) throws {
        let r = try WireReader(json, "MessagePage", allowed: ["messages", "nextCursor", "headAtRead", "retentionFloorAtRead", "hasMore", "stateAtRead", "closedAt"])
        guard case let .array(items)? = r.members["messages"], items.count <= 100 else { throw r.fail("messages") }
        messages = try items.map(LogMessage.init(json:))
        nextCursor = try r.decimal("nextCursor")
        headAtRead = try r.decimal("headAtRead")
        retentionFloorAtRead = try r.decimal("retentionFloorAtRead", positive: true)
        hasMore = try r.bool("hasMore")
        stateAtRead = try r.state("stateAtRead")
        closedAt = try r.optionalInteger("closedAt", max: maxUnixSecond)
        guard (stateAtRead == .closed) == (closedAt != nil) else { throw r.fail("closedAt") }
        // Returned entries must be one contiguous run ending at nextCursor.
        for (i, m) in messages.enumerated() where i > 0 {
            guard m.sequence == messages[i - 1].sequence &+ 1 else { throw r.fail("messages.sequence") }
        }
        if let last = messages.last, last.sequence != nextCursor { throw r.fail("nextCursor") }
    }
}

public struct LeaveReceipt: CirclePostWireObject, Sendable, Equatable {
    public let circleID: CircleID
    public let memberID: MemberID
    public let closedAt: UInt64
    public let finalHead: UInt64
    public let departedAt: UInt64
    public let receiptExpiresAt: UInt64

    public init(json: JSONValue) throws {
        let r = try WireReader(json, "LeaveReceipt", allowed: ["circleID", "memberID", "state", "closedAt", "finalHead", "departedAt", "receiptExpiresAt"])
        circleID = try CircleID(r.string("circleID"))
        memberID = try MemberID(r.string("memberID"))
        guard try r.string("state") == "closed" else { throw r.fail("state") }
        closedAt = try r.integer("closedAt", max: maxUnixSecond)
        finalHead = try r.decimal("finalHead")
        departedAt = try r.integer("departedAt", max: maxUnixSecond)
        receiptExpiresAt = try r.integer("receiptExpiresAt", max: maxUnixSecond)
        guard departedAt >= closedAt, receiptExpiresAt == departedAt + 86_400 else { throw r.fail("departedAt") }
    }
}

/// RFC 9457 problem details with CirclePost extension members.
public struct Problem: CirclePostWireObject, Sendable, Equatable, Error {
    public let type: String
    public let title: String
    public let status: Int
    public let code: String
    public let detail: String?
    public let requestID: String?
    public let requestedCursor: UInt64?
    public let retentionFloor: UInt64?
    public let head: UInt64?

    public init(json: JSONValue) throws {
        let r = try WireReader(json, "Problem", allowed: ["type", "title", "status", "detail", "instance", "code", "requestID", "requestedCursor", "retentionFloor", "head"])
        func length(_ s: String) -> Int { s.unicodeScalars.count }
        type = try r.string("type")
        guard (1...256).contains(length(type)) else { throw r.fail("type") }
        title = try r.string("title")
        guard (1...256).contains(length(title)) else { throw r.fail("title") }
        let s = try r.integer("status", max: 599)
        guard s >= 400 else { throw r.fail("status") }
        status = Int(s)
        code = try r.string("code")
        guard code.wholeMatch(of: /circlepost\.[a-z][a-z0-9_]*/) != nil, code.count <= 64 else { throw r.fail("code") }
        detail = try r.optionalString("detail")
        if let detail, length(detail) > 1024 { throw r.fail("detail") }
        if let instance = try r.optionalString("instance"), length(instance) > 256 { throw r.fail("instance") }
        requestID = try r.optionalString("requestID")
        if let requestID, requestID.wholeMatch(of: /[A-Za-z0-9_-]{1,64}/) == nil { throw r.fail("requestID") }
        requestedCursor = try r.optionalDecimal("requestedCursor")
        retentionFloor = try r.optionalDecimal("retentionFloor", positive: true)
        head = try r.optionalDecimal("head")
        // Only cursor_expired carries the cursor fields, and then all three.
        let cursorFields = [requestedCursor, retentionFloor, head].filter { $0 != nil }.count
        if code == "circlepost.cursor_expired" {
            guard cursorFields == 3 else { throw r.fail("cursor fields") }
        } else {
            guard cursorFields == 0 else { throw r.fail("cursor fields") }
        }
    }

    public var isCursorExpired: Bool { code == "circlepost.cursor_expired" }
}

/// CP-CA-001 §4.2 issuance response: one blind signature (256 octets) per
/// blinded message, in request order.
public struct AdmissionTokenResponse: CirclePostWireObject, Sendable, Equatable {
    public let tokenKeyID: Data
    public let blindSignatures: [Data]

    public init(json: JSONValue) throws {
        let r = try WireReader(json, "AdmissionTokenResponse", allowed: ["tokenKeyID", "blindSignatures"])
        guard let id = Base64URL.decodeCanonical(try r.string("tokenKeyID"), length: 32) else { throw r.fail("tokenKeyID") }
        tokenKeyID = id
        guard case let .array(items)? = r.members["blindSignatures"], (1...64).contains(items.count) else {
            throw r.fail("blindSignatures")
        }
        blindSignatures = try items.map { item in
            guard case let .string(s) = item, let b = Base64URL.decodeCanonical(s, length: 256) else { throw r.fail("blindSignatures") }
            return b
        }
    }
}
