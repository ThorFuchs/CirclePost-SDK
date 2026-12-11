import SQLiteSwift

/// What a monitor may show about the namespace: Circles, their members and
/// counters. Metadata only: no payload, no message ID, no public key, no
/// commitment, no descriptor, no nonce.
public struct ProviderOverview: Sendable, Equatable {
    public var time: Int64
    public var circles: [CircleOverview]
}

public struct CircleOverview: Sendable, Equatable, Identifiable {
    public var id: String { circleID }
    /// The Provider-assigned CircleID.
    public var circleID: String
    /// The client FormationID the Circle was provisioned under.
    public var formationID: String
    /// `pending`, `active` or `closed`.
    public var state: String
    /// `pending`, `activated`, `aborted` or `expired`.
    public var formationOutcome: String
    public var creatorMemberID: String
    public var createdAt: Int64
    public var formationExpiresAt: Int64
    public var headSequence: Int64
    public var retentionFloor: Int64
    public var retainedMessages: Int64
    public var retainedPayloadBytes: Int64
    public var closedAt: Int64?
    public var finalHead: Int64?
    public var members: [MemberOverview]
}

public struct MemberOverview: Sendable, Equatable, Identifiable {
    public var id: String { memberID }
    public var memberID: String
    /// `pending`, `active` or `departed`.
    public var state: String
    public var isCreator: Bool
    /// Whether the member confirmed the formation (activation).
    public var confirmedFormation: Bool
    /// The key ID of the active authorization key, if any. A key ID is a
    /// public, Circle-scoped identifier; the key itself is never shown.
    public var activeKeyID: String?
    /// Authorization keys registered for the member, in any state.
    public var keyCount: Int64
    /// The expiry of a pending key rotation, if one is pending.
    public var pendingRotationExpiresAt: Int64?
    /// Retained messages this member appended.
    public var retainedMessages: Int64
}

extension CircleProvider {
    /// A read-only view of every Circle in the store, newest first.
    public func overview() async throws -> ProviderOverview {
        guard let database else { throw ProviderFault("the provider is closed") }
        let rows = try await database.read { (t: SQLiteTransaction) throws(SQLiteError) -> OverviewRows in
            OverviewRows(
                circles: try t.query("""
                    SELECT circle_id, formation_id, circle_state, formation_outcome, creator_member_id, created_at,
                           formation_expires_at, head_sequence, retention_floor, retained_message_count,
                           retained_payload_bytes, closed_at, final_head
                    FROM circles ORDER BY created_at DESC, circle_id
                    """),
                members: try t.query("""
                    SELECT m.circle_id, m.member_id, m.member_state,
                           (SELECT key_id FROM member_keys k WHERE k.circle_id = m.circle_id
                              AND k.member_id = m.member_id AND k.key_state = 'active') AS active_key_id,
                           (SELECT count(*) FROM member_keys k WHERE k.circle_id = m.circle_id
                              AND k.member_id = m.member_id) AS key_count,
                           (SELECT expires_at FROM rotations r WHERE r.circle_id = m.circle_id
                              AND r.member_id = m.member_id AND r.rotation_state = 'pending') AS rotation_expires_at,
                           EXISTS(SELECT 1 FROM formation_confirmations f WHERE f.circle_id = m.circle_id
                              AND f.member_id = m.member_id) AS confirmed,
                           (SELECT count(*) FROM messages x WHERE x.circle_id = m.circle_id
                              AND x.sender_member_id = m.member_id) AS retained
                    FROM members m ORDER BY m.circle_id, m.member_id
                    """))
        }
        var members: [String: [MemberOverview]] = [:]
        var creators: [String: String] = [:]
        var circles: [CircleOverview] = []
        for r in rows.circles {
            let id = try r.text("circle_id")
            creators[id] = try r.text("creator_member_id")
            circles.append(CircleOverview(
                circleID: id, formationID: try r.text("formation_id"), state: try r.text("circle_state"), formationOutcome: try r.text("formation_outcome"),
                creatorMemberID: try r.text("creator_member_id"), createdAt: try r.int("created_at"),
                formationExpiresAt: try r.int("formation_expires_at"), headSequence: try r.int("head_sequence"),
                retentionFloor: try r.int("retention_floor"), retainedMessages: try r.int("retained_message_count"),
                retainedPayloadBytes: try r.int("retained_payload_bytes"), closedAt: try r.optionalInt("closed_at"),
                finalHead: try r.optionalInt("final_head"), members: []))
        }
        for r in rows.members {
            let circleID = try r.text("circle_id"), memberID = try r.text("member_id")
            members[circleID, default: []].append(MemberOverview(
                memberID: memberID, state: try r.text("member_state"), isCreator: creators[circleID] == memberID,
                confirmedFormation: try r.int("confirmed") != 0, activeKeyID: try r.optionalText("active_key_id"),
                keyCount: try r.int("key_count"), pendingRotationExpiresAt: try r.optionalInt("rotation_expires_at"),
                retainedMessages: try r.int("retained")))
        }
        for i in circles.indices {
            // The creator first, then the roster order of the store.
            circles[i].members = (members[circles[i].circleID] ?? []).sorted { $0.isCreator && !$1.isCreator }
        }
        return ProviderOverview(time: now, circles: circles)
    }
}

struct OverviewRows: Sendable {
    var circles: [SQLiteRow]
    var members: [SQLiteRow]
}
