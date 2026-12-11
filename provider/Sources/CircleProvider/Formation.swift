import Crypto
import Foundation
import JSON

/// A formation descriptor D with its commitments C and R, validated as
/// `validateProvisionBody` of the Node provider (src/formation-descriptor.mjs,
/// CDA-FP-001 section 4.2). D is the seven-field routing descriptor: no
/// CircleID, which the provider generates (CDA-E04).
struct ValidatedDescriptor: Sendable {
    struct RosterMember: Sendable {
        var memberID: String
        var keyID: String
        var publicKey: [UInt8]
    }

    var creatorMemberID: String
    var formationID: String
    var formationProfile: String
    var providerOrigin: String
    var issuedAt: Int64
    var expiresAt: Int64
    var roster: [RosterMember]
    var formationContextCommitment: String
    var rosterCommitment: String
    /// RFC 8785 bytes of D alone and of the flattened provision body.
    var descriptorJCS: [UInt8]
    var fullJCS: [UInt8]
}

enum Formation {
    static let profile = "cda-formation-async-v1"
    static let seconds: Int64 = 86400
    static let terminalGrace: Int64 = 300
    private static let descriptorFields = ["creatorMemberID", "expiresAt", "formationID", "formationProfile",
                                           "issuedAt", "providerOrigin", "roster"]
    private static let fullFields = descriptorFields + ["formationContextCommitment", "rosterCommitment"]

    /// The closed wire shape in canonical form, independent of the semantic
    /// checks (a different canonical body is a conflict, not a new provision).
    private static func shape(_ bytes: [UInt8], checkRosterSize: Bool) -> JSONObject? {
        guard let value = try? StrictJSON.parse(bytes), let v = value.exactObject(fullFields),
              v["creatorMemberID"]?.stringValue != nil,
              v["formationID"]?.stringValue != nil, v["providerOrigin"]?.stringValue != nil,
              v["formationProfile"]?.stringValue == profile,
              let issuedAt = v["issuedAt"]?.safeInteger, issuedAt <= Syntax.maxTime,
              let expiresAt = v["expiresAt"]?.safeInteger, expiresAt <= Syntax.maxTime,
              let roster = v["roster"]?.arrayValue, !checkRosterSize || (2...8).contains(roster.count),
              v["formationContextCommitment"]?.stringValue != nil, v["rosterCommitment"]?.stringValue != nil
        else { return nil }
        for member in roster {
            guard let m = member.exactObject(["memberID", "authorizationKey"]), m["memberID"]?.stringValue != nil,
                  let k = m["authorizationKey"]?.exactObject(["algorithm", "keyID", "publicKey"]),
                  k["algorithm"]?.stringValue == "ed25519", k["keyID"]?.stringValue != nil,
                  k["publicKey"]?.stringValue != nil
            else { return nil }
        }
        guard (try? StrictJSON.canonical(value)) == bytes else { return nil }
        return v
    }

    static func canonicalProvisionShape(_ bytes: [UInt8]) -> Bool { shape(bytes, checkRosterSize: true) != nil }

    static func validateProvisionBody(_ bytes: [UInt8]) throws(Denial) -> ValidatedDescriptor {
        guard let full = shape(bytes, checkRosterSize: false) else { throw .invalid }
        let rosterValues = full["roster"]!.arrayValue!
        // A validly signed descriptor with an out-of-range roster is 422.
        guard (2...8).contains(rosterValues.count) else { throw .semantic }
        let s = { (name: String) in full[name]!.stringValue! }
        let issuedAt = full["issuedAt"]!.safeInteger!, expiresAt = full["expiresAt"]!.safeInteger!
        guard Base64.canonicalURL(s("formationID"), count: 16) != nil,
              Base64.canonicalURL(s("creatorMemberID"), count: 16) != nil,
              originValid(s("providerOrigin")),
              Base64.canonicalURL(s("formationContextCommitment"), count: 32) != nil,
              Base64.canonicalURL(s("rosterCommitment"), count: 32) != nil,
              expiresAt - issuedAt == seconds
        else { throw .semantic }
        var previous = ""
        var creators = 0
        var keys = Set<String>()
        var roster: [ValidatedDescriptor.RosterMember] = []
        for value in rosterValues {
            let m = value.objectValue!, k = m["authorizationKey"]!.objectValue!
            let memberID = m["memberID"]!.stringValue!, keyID = k["keyID"]!.stringValue!
            let publicKeyText = k["publicKey"]!.stringValue!
            guard Base64.canonicalURL(memberID, count: 16) != nil, memberID > previous,
                  Base64.canonicalURL(keyID, count: 16) != nil,
                  let publicKey = Base64.canonicalURL(publicKeyText, count: 32),
                  Ed25519Strict.isValidPublicKey(publicKey), !keys.contains(publicKeyText)
            else { throw .semantic }
            if memberID == s("creatorMemberID") { creators += 1 }
            previous = memberID
            keys.insert(publicKeyText)
            roster.append(.init(memberID: memberID, keyID: keyID, publicKey: publicKey))
        }
        guard creators == 1 else { throw .semantic }
        let descriptor: JSON
        let descriptorJCS: [UInt8]
        let preimage: [UInt8]
        do {
            descriptor = try StrictJSON.object(descriptorFields.map { ($0, full[$0]!) })
            descriptorJCS = try StrictJSON.canonical(descriptor)
            preimage = Array("CDA/1/roster-commitment\0".utf8) + (try StrictJSON.canonical(StrictJSON.object([
                ("descriptor", descriptor), ("formationContextCommitment", full["formationContextCommitment"]!),
            ])))
        } catch { throw .unavailable }
        let r = Base64.url([UInt8](SHA256.hash(data: preimage)))
        guard r == s("rosterCommitment") else { throw .semantic }
        return ValidatedDescriptor(
            creatorMemberID: s("creatorMemberID"), formationID: s("formationID"),
            formationProfile: s("formationProfile"), providerOrigin: s("providerOrigin"),
            issuedAt: issuedAt, expiresAt: expiresAt, roster: roster,
            formationContextCommitment: s("formationContextCommitment"), rosterCommitment: r,
            descriptorJCS: descriptorJCS, fullJCS: bytes)
    }

    private static func originValid(_ s: String) -> Bool {
        !s.isEmpty && s.utf8.allSatisfy { $0 >= 0x21 && $0 <= 0x7E } && Capabilities.canonicalOriginAuthority(s) != nil
    }

    /// `firstProvisionFacts`: the verified formation route scope
    /// {origin, formationID, memberID, keyID} must be the creator's initial
    /// key at this provider, inside the formation window.
    static func checkFirstProvision(_ d: ValidatedDescriptor, origin: String, formationID: String, memberID: String,
                                    keyID: String, now: Int64) throws(Denial) {
        let creator = d.roster.first { $0.memberID == d.creatorMemberID }!
        guard origin == d.providerOrigin, formationID == d.formationID, memberID == d.creatorMemberID,
              keyID == creator.keyID else { throw .failed }
        if d.issuedAt > now { throw .semantic }
        if now >= d.expiresAt { throw Denial(410, "formation_expired") }
        if d.expiresAt > Syntax.maxTime - 601 { throw .unavailable }
    }

    /// `submittedCreatorCandidate`: the creator's key as the submitted body
    /// names it, only for a FormationID without a current record. A body
    /// that carries a circleID never yields a key: a client never proposes one.
    static func submittedCreatorKey(_ bytes: [UInt8], origin: String, formationID: String, memberID: String,
                                    keyID: String) -> [UInt8]? {
        guard let value = try? StrictJSON.parse(bytes), case .object(let v) = value,
              let roster = v["roster"]?.arrayValue, v["circleID"] == nil, v["formationID"]?.stringValue == formationID,
              v["providerOrigin"]?.stringValue == origin, v["creatorMemberID"]?.stringValue == memberID
        else { return nil }
        let matches = roster.filter { $0.objectValue?["memberID"]?.stringValue == memberID }
        guard matches.count == 1, let k = matches[0].objectValue?["authorizationKey"]?.objectValue,
              k["algorithm"]?.stringValue == "ed25519", k["keyID"]?.stringValue == keyID,
              let text = k["publicKey"]?.stringValue
        else { return nil }
        return Base64.canonicalURL(text, count: 32)
    }

    /// The two-member activation/abort body, exactly
    /// `{"formationID":"…","rosterCommitment":"…"}`.
    static func confirmationBinding(_ bytes: [UInt8]) -> (formationID: String, rosterCommitment: String)? {
        guard let value = try? StrictJSON.parse(bytes), let v = value.exactObject(["formationID", "rosterCommitment"]),
              let formationID = v["formationID"]?.stringValue, Syntax.isID(formationID),
              let commitment = v["rosterCommitment"]?.stringValue, Syntax.isCommitment(commitment)
        else { return nil }
        let exact = WireJSON.object([("formationID", .string(formationID)), ("rosterCommitment", .string(commitment))])
        return exact.bytes == bytes ? (formationID, commitment) : nil
    }
}
