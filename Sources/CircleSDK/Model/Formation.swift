import Foundation

/// Provider view of a Circle's formation state (OpenAPI `CircleStatus`,
/// CP-FP-001). Returned by provision, activation and formation abort.
public struct CircleStatus: CirclePostWireObject, Sendable, Equatable {
    public enum State: String, Sendable { case pending, active, closed }
    public enum FormationOutcome: String, Sendable { case pending, activated, aborted, expired }

    public let circleID: CircleID
    public let state: State
    /// Raw 32-octet roster commitment.
    public let rosterCommitment: Data
    public let rosterSize: Int
    public let confirmationsReceived: Int
    public let formationID: Identifier16
    /// Immutable original finalization deadline E (UTC Unix seconds).
    public let expiresAt: UInt64
    public let formationOutcome: FormationOutcome

    public init(json: JSONValue) throws {
        let r = try WireReader(json, "CircleStatus", allowed: [
            "circleID", "state", "rosterCommitment", "rosterSize", "confirmationsReceived",
            "formationID", "expiresAt", "formationOutcome",
        ])
        circleID = try CircleID(r.string("circleID"))
        guard let state = State(rawValue: try r.string("state")) else { throw r.fail("state") }
        self.state = state
        guard let commitment = Base64URL.decodeCanonical(try r.string("rosterCommitment"), length: 32) else {
            throw r.fail("rosterCommitment")
        }
        rosterCommitment = commitment
        rosterSize = Int(try r.integer("rosterSize", max: 8))
        guard rosterSize >= 2 else { throw r.fail("rosterSize") }
        confirmationsReceived = Int(try r.integer("confirmationsReceived", max: 8))
        guard confirmationsReceived <= rosterSize else { throw r.fail("confirmationsReceived") }
        formationID = try Identifier16(r.string("formationID"))
        expiresAt = try r.integer("expiresAt", max: maxUnixSecond)
        guard let outcome = FormationOutcome(rawValue: try r.string("formationOutcome")) else {
            throw r.fail("formationOutcome")
        }
        formationOutcome = outcome
        switch state {
        case .pending: guard outcome == .pending else { throw r.fail("formationOutcome") }
        case .active: guard outcome == .activated else { throw r.fail("formationOutcome") }
        case .closed: guard outcome != .pending else { throw r.fail("formationOutcome") }
        }
    }
}

/// OpenAPI `AuthorizationKeyRotationStatus` (CP-KL-001).
public struct AuthorizationKeyRotationStatus: CirclePostWireObject, Sendable, Equatable {
    public enum State: String, Sendable { case pending, confirmed, expired }

    public let memberID: MemberID
    public let oldKeyID: KeyID
    public let newKeyID: KeyID
    public let state: State
    public let createdAt: String
    public let expiresAt: String
    public let confirmedAt: String?

    public init(json: JSONValue) throws {
        let r = try WireReader(json, "AuthorizationKeyRotationStatus", allowed: [
            "memberID", "oldKeyID", "newKeyID", "state", "createdAt", "expiresAt", "confirmedAt",
        ])
        memberID = try MemberID(r.string("memberID"))
        oldKeyID = try KeyID(r.string("oldKeyID"))
        newKeyID = try KeyID(r.string("newKeyID"))
        guard oldKeyID != newKeyID else { throw r.fail("newKeyID") }
        guard let state = State(rawValue: try r.string("state")) else { throw r.fail("state") }
        self.state = state
        createdAt = try r.timestamp("createdAt")
        expiresAt = try r.timestamp("expiresAt")
        if r.members["confirmedAt"] != nil {
            confirmedAt = try r.timestamp("confirmedAt")
        } else {
            confirmedAt = nil
        }
        guard (state == .confirmed) == (confirmedAt != nil) else { throw r.fail("confirmedAt") }
    }
}
