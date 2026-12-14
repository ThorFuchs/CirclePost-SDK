import Foundation

/// Canonical unpadded base64url (RFC 4648 §5) as required throughout CirclePost.
public enum Base64URL {
    public static func encode<D: DataProtocol>(_ bytes: D) -> String {
        Data(bytes).base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    /// Decodes only the canonical encoding: no padding, only the URL-safe
    /// alphabet, and unused trailing bits zero (decode then re-encode must
    /// reproduce the input exactly).
    public static func decodeCanonical(_ text: String) -> Data? {
        guard text.utf8.allSatisfy(isAlphabet), text.utf8.count % 4 != 1 else { return nil }
        var standard = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        standard += String(repeating: "=", count: (4 - standard.utf8.count % 4) % 4)
        guard let data = Data(base64Encoded: standard), encode(data) == text else { return nil }
        return data
    }

    /// Decodes a canonical value of an exact octet length.
    public static func decodeCanonical(_ text: String, length: Int) -> Data? {
        guard let data = decodeCanonical(text), data.count == length else { return nil }
        return data
    }

    private static func isAlphabet(_ c: UInt8) -> Bool {
        (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A) || (c >= 0x30 && c <= 0x39) || c == 0x2D || c == 0x5F
    }
}
