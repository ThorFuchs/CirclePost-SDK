// One Member of one Circle as an app sees it: the engine, the CirclePost client and
// the authorization keys in an AuthorizationKeyStore, tied together so that
// the key lifecycle cannot be gotten wrong:
// - the session always signs with the stored active key;
// - a rotation's new key is stored in the pending slot before Phase 1, and
//   promoted to active only once confirmed (CP-KL-001);
// - after a crash, `recover()` finishes a rotation from the pending slot;
// - an expired rotation drops its spent key;
// - erasing the Circle also deletes its keys.
//
// Two identifiers (CirclePost edition 0.1.0-draft.23, erratum E04): the keys are
// stored under the membership's FormationID, chosen before formation, while
// every provider operation addresses the Circle by the CircleID the Provider
// assigned and the core pinned. A CircleMember exists only for a pinned
// membership.
import Foundation

public enum CircleMemberError: Error, Equatable {
    /// No active authorization key is stored for this Circle.
    case noAuthorizationKey
}

/// One member of one Circle with its keys in an ``AuthorizationKeyStore``.
///
/// - Sessions sign with the stored active key.
/// - A key change stores the new key first and uses it only once the server
///   has confirmed it. ``recover()`` finishes one that was interrupted.
/// - Erasing the Circle deletes its keys.
public struct CircleMember: Sendable {
    public let engine: CircleMls
    public let client: CirclePostClient
    public let memberID: MemberID
    /// The client-chosen formation scope; the key store's key.
    public let formationID: FormationID
    /// The Provider-assigned CircleID the core pinned for this membership.
    public let circleID: CircleID
    public let keys: any AuthorizationKeyStore
    let clock: @Sendable () -> UInt64

    public init(
        engine: CircleMls,
        client: CirclePostClient,
        memberID: MemberID,
        formationID: FormationID,
        circleID: CircleID,
        keys: any AuthorizationKeyStore,
        clock: @escaping @Sendable () -> UInt64 = { UInt64(Date().timeIntervalSince1970) }
    ) {
        self.engine = engine
        self.client = client
        self.memberID = memberID
        self.formationID = formationID
        self.circleID = circleID
        self.keys = keys
        self.clock = clock
    }

    /// Stores the authorization key chosen at formation as the active key.
    /// Usually done before the CircleID is known, directly on the key store
    /// under the FormationID; this is the same step for a pinned membership.
    public func adopt(formationKey key: AuthorizationKey) throws {
        try keys.save(key, formationID: formationID, slot: .active)
    }

    /// The credential of the stored active key.
    public func credential() throws -> MemberCredential {
        guard let key = try keys.load(formationID: formationID, slot: .active) else { throw CircleMemberError.noAuthorizationKey }
        return MemberCredential(memberID: memberID, key: key)
    }

    /// A Core/Pull session signing with the stored active key.
    public func session() throws -> CircleSession {
        CircleSession(engine: engine, client: client, credential: try credential(), circleID: circleID, clock: clock)
    }

    /// Finishes an interrupted rotation, if the pending slot holds a key.
    /// Call once at startup before using `session()`. Returns whether a
    /// rotation was pending.
    @discardableResult
    public func recover() async throws -> Bool {
        guard let pending = try keys.load(formationID: formationID, slot: .pending) else { return false }
        if try keys.load(formationID: formationID, slot: .active)?.keyID == pending.keyID {
            // Crashed after promotion, before the pending slot was cleared.
            try keys.delete(formationID: formationID, slot: .pending)
            return true
        }
        _ = try await rotate(to: pending)
        return true
    }

    /// Rotates to a fresh key (or finishes a pending rotation) and returns
    /// the session that signs with the new active key.
    public func rotateKey() async throws -> CircleSession {
        let next = try keys.load(formationID: formationID, slot: .pending) ?? .generate()
        return try await rotate(to: next)
    }

    private func rotate(to next: AuthorizationKey) async throws -> CircleSession {
        let current = try session()
        do {
            let credential = try await current.rotateAuthorizationKey(to: next) { key in
                try keys.save(key, formationID: formationID, slot: .pending)
            }
            try promote(credential.key)
            return current.with(credential: credential)
        } catch CircleSessionError.rotationExpired {
            // The old key is still active; the expired key is spent.
            try keys.delete(formationID: formationID, slot: .pending)
            throw CircleSessionError.rotationExpired(newKeyID: next.keyID.text)
        }
    }

    /// Confirmed: the new key becomes active, then the pending slot is
    /// cleared. A crash between the two leaves both slots holding the new
    /// key, which `recover()` settles (confirmed retry).
    private func promote(_ key: AuthorizationKey) throws {
        try keys.save(key, formationID: formationID, slot: .active)
        try keys.delete(formationID: formationID, slot: .pending)
    }

    /// Leaves the Circle (CP-CL-001); see `CircleSession.leave()`.
    public func leave() async throws -> LeaveOutcome {
        try await session().leave()
    }

    /// Erases the engine state (drained, or with `abandon`) and then deletes
    /// this Circle's authorization keys. A departed Member keeps no key: the
    /// receipt replay window is over once the app erases.
    public func erase(abandon: Bool = false) throws {
        try engine.erase(circleId: circleID.text, abandon: abandon)
        for slot in AuthorizationKeySlot.allCases {
            try keys.delete(formationID: formationID, slot: slot)
        }
    }
}
