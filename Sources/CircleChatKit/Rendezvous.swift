// Which nearby devices a carrier connects for a formation. Devices of the
// same attempt find each other by a short tag derived from the FormationID,
// which every member learns from Q1 (CP-FP-001 §3.4). The tag is announced
// in the open, so an observer can tell that two devices take part in the same
// attempt (like the recipient key digest in each envelope); it carries no
// label, key or Circle content. Envelopes themselves are HPKE-protected.
import Crypto
import Foundation

public enum Rendezvous {
    /// Characters of a tag.
    public static let tagLength = 12

    /// The tag of one formation attempt.
    public static func tag(formationID: String) -> String {
        tag(domain: "circle-chat/rendezvous/1", formationID)
    }

    /// The tag of a code (CP-PC-001): before the code run the invitee knows
    /// no FormationID, only the code's nameplate, so both devices announce
    /// this tag while the code is live. The nameplate is public anyway (it
    /// travels in the announce); the password part never goes into a tag.
    public static func tag(nameplate: String) -> String {
        tag(domain: "circle-chat/rendezvous/code/1", nameplate)
    }

    private static func tag(domain: String, _ value: String) -> String {
        var input = Data(domain.utf8)
        input.append(0)
        input.append(Data(value.utf8))
        let digest = Data(SHA256.hash(data: input))
        let text = digest.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
        return String(text.prefix(tagLength))
    }

    /// The discovery value for a set of tags (sorted, comma separated).
    public static func announce(_ tags: Set<String>) -> String {
        tags.sorted().joined(separator: ",")
    }

    /// Whether an announced value shares a tag with `tags`.
    public static func matches(_ announced: String, _ tags: Set<String>) -> Bool {
        !tags.isDisjoint(with: announced.split(separator: ",").map(String.init))
    }
}

/// Bounded memory of envelopes a carrier has already forwarded, so a mesh
/// never loops. It only decides forwarding: every arriving envelope still
/// goes to the core, which answers an exact repeat with its cached response.
public struct EnvelopeMemory: Sendable {
    public let capacity: Int
    private var order: [Data] = []
    private var seen: Set<Data> = []

    public init(capacity: Int = 512) { self.capacity = capacity }

    /// Records the envelope; false when it was already recorded.
    public mutating func insert(_ envelope: Data) -> Bool {
        let digest = Data(SHA256.hash(data: envelope))
        guard seen.insert(digest).inserted else { return false }
        order.append(digest)
        if order.count > capacity { seen.remove(order.removeFirst()) }
        return true
    }
}
