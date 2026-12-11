// The plaintext of one chat message inside an MLS application record.
//
// Demo format "circle-chat/1", shared with the Android demo (S14): the UTF-8
// bytes of the JSON object {"v":1,"type":"text","text":<string>} with exactly
// these keys in this order and no whitespace (the JCS form). A receiver
// accepts only that form; anything else is shown as an unsupported message,
// never guessed at. The text is at most `maxTextBytes` UTF-8 octets.
import Foundation

public enum ChatPayload {
    /// Largest message text in UTF-8 octets.
    public static let maxTextBytes = 4096

    public enum Error: Swift.Error, Equatable {
        case empty
        case tooLong(Int)
    }

    /// The exact record plaintext for `text`.
    public static func encode(_ text: String) throws -> Data {
        guard !text.isEmpty else { throw Error.empty }
        let count = text.utf8.count
        guard count <= maxTextBytes else { throw Error.tooLong(count) }
        return Data("{\"v\":1,\"type\":\"text\",\"text\":\(jsonString(text))}".utf8)
    }

    /// The text of a record plaintext, or nil when it is not exactly the
    /// format this demo writes.
    public static func decode(_ data: Data) -> String? {
        guard data.count <= maxTextBytes * 6 + 64,
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              object.count == 3,
              (object["v"] as? NSNumber)?.intValue == 1,
              object["type"] as? String == "text",
              let text = object["text"] as? String,
              let again = try? encode(text), again == data
        else { return nil }
        return text
    }

    /// RFC 8785 string serialization: escapes only `"`, `\` and control
    /// characters, the short forms where JSON has them.
    static func jsonString(_ s: String) -> String {
        var out = "\""
        for scalar in s.unicodeScalars {
            switch scalar {
            case "\"": out += "\\\""
            case "\\": out += "\\\\"
            case "\u{08}": out += "\\b"
            case "\u{0C}": out += "\\f"
            case "\n": out += "\\n"
            case "\r": out += "\\r"
            case "\t": out += "\\t"
            case let c where c.value < 0x20: out += String(format: "\\u%04x", c.value)
            default: out.unicodeScalars.append(scalar)
            }
        }
        return out + "\""
    }
}
