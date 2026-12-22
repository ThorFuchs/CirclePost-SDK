// The format of the local-network carrier, shared with the Kotlin
// `LanCarrier` (org.circlepost.chat). On the TCP connection both sides send
// frames: a length (4 octets, big endian, of what follows), a type octet and
// the content.
//   0  hello, first and once: name, LF, announced tags (UTF-8)
//   1  one envelope or code message
// Anything else ends the connection.
import Foundation

public enum LanFrame: Equatable, Sendable {
    case hello(name: String, announced: String)
    case envelope(Data)

    public struct FormatError: Error, Equatable {
        public init() {}
    }

    /// The DNS-SD service type. Not `_circle-chat._tcp`: MultipeerConnectivity registers that one.
    public static let serviceType = "_circle-lan._tcp"
    /// Largest envelope a peer may send: the core's limit (MAX_ENVELOPE_BYTES).
    public static let maxEnvelope = 360_448
    static let maxHello = 4096
    static let headerLength = 4
    private static let nameLength = 11

    /// Random: never the person's label.
    public static func randomName() -> String {
        let digits = Array("0123456789abcdef")
        return "cc-" + String((0 ..< 8).map { _ in digits.randomElement()! })
    }

    /// The device name in a DNS-SD instance name. The platform may append
    /// something to it (Android: " (2)").
    public static func deviceName(instance: String) -> String? {
        let name = String(instance.prefix(nameLength))
        return isName(name) ? name : nil
    }

    static func isName(_ name: String) -> Bool {
        name.utf8.count == nameLength && name.hasPrefix("cc-")
            && name.utf8.dropFirst(3).allSatisfy { (48 ... 57).contains($0) || (97 ... 102).contains($0) }
    }

    public func encoded() -> Data {
        let (type, body): (UInt8, Data) = switch self {
        case let .hello(name, announced): (0, Data("\(name)\n\(announced)".utf8))
        case let .envelope(envelope): (1, envelope)
        }
        var frame = Data()
        let length = UInt32(body.count + 1)
        for shift in [24, 16, 8, 0] { frame.append(UInt8(truncatingIfNeeded: length >> UInt32(shift))) }
        frame.append(type)
        frame.append(body)
        return frame
    }

    /// How many octets follow the 4-octet header. Only the first frame is a hello.
    static func length(header: Data, first: Bool) throws -> Int {
        guard header.count == headerLength else { throw FormatError() }
        let length = header.reduce(0) { $0 << 8 | Int($1) }
        guard length >= 2, length - 1 <= (first ? maxHello : maxEnvelope) else { throw FormatError() }
        return length
    }

    /// What follows the header: the type octet and the content.
    static func decode(_ payload: Data, first: Bool) throws -> LanFrame {
        let body = Data(payload.dropFirst())
        switch (payload.first, first) {
        case (0, true):
            guard let text = String(data: body, encoding: .utf8) else { throw FormatError() }
            let parts = text.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
            guard parts.count == 2, isName(parts[0]) else { throw FormatError() }
            return .hello(name: parts[0], announced: parts[1])
        case (1, false):
            return .envelope(body)
        default:
            throw FormatError()
        }
    }
}
