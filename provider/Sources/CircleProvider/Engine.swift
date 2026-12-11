import Crypto
import Foundation
import SQLiteSwift
import Synchronization

/// What a request did, for the provider's metadata event stream: never a
/// payload, a key or a body.
struct EventNote: Sendable {
    /// The Provider-assigned CircleID the request resolved to, if any.
    var circleID: String?
    var memberID: String?
    var sequence: Int64?
    var payloadBytes: Int?
    var circleState: String?
}

/// One request against the store, inside one write transaction. A port of
/// the request paths of NamespaceAdmission, first-provision.mjs and
/// DeliveryStore of the Node provider. Its integrity self-checks (catalog,
/// bounded audits, execution revocation) are left out: this provider is the
/// only writer of its own database.
struct Engine {
    let tx: Tx
    let offer: ServiceOffer
    let now: Int64
    let keys: ValidatedKeys
    let generateCircleID: @Sendable () -> String
    var note = EventNote()

    static let maxSequence = Int64.max - 1
    static let leaveReceiptSeconds: Int64 = 86400
    static let rotationSeconds: Int64 = 3600
    static let maxLifetimeKeys: Int64 = 64
    static let maxPageRows = 100
    static let maxPageBytes = 524_288
    /// A CSPRNG collision with a current record is drawn again; repeated
    /// collisions mean a broken generator, never permission to reuse an ID.
    static let circleIDAttempts = 4

    init(tx: Tx, offer: ServiceOffer, now: Int64, keys: ValidatedKeys,
         generateCircleID: @escaping @Sendable () -> String = Engine.randomCircleID) {
        self.tx = tx
        self.offer = offer
        self.now = now
        self.keys = keys
        self.generateCircleID = generateCircleID
    }

    /// A Provider-assigned CircleID (CDA-FP-001 §6.1): 16 octets from a
    /// CSPRNG, canonical unpadded base64url, not derived from any request field.
    static func randomCircleID() -> String {
        SymmetricKey(size: .bits128).withUnsafeBytes { Base64.url(Array($0)) }
    }

    // MARK: - Namespace

    /// A current namespace record: FormationID -> CircleID and its phase.
    struct Record {
        var formationID: String
        var circleID: String
        var phase: String

        init(_ r: SQLiteRow) throws {
            formationID = try r.text("formation_id")
            circleID = try r.text("circle_id")
            phase = try r.text("phase")
            guard Syntax.isID(formationID), Syntax.isID(circleID), phase == "reserved" || phase == "committed" else {
                throw ProviderFault("invalid namespace record")
            }
        }
    }

    private func record(formationID: String) throws -> Record? {
        try tx.row("SELECT * FROM circle_records WHERE formation_id=?", [.text(formationID)]).map(Record.init)
    }

    private func record(circleID: String) throws -> Record? {
        try tx.row("SELECT * FROM circle_records WHERE circle_id=?", [.text(circleID)]).map(Record.init)
    }

    /// The namespace lookup of the Node provider: formation routes resolve
    /// their FormationID, every other route its CircleID, to a current record.
    mutating func run(_ request: ProviderRequest, route: Route) throws -> ProviderResponse {
        let found = route.kind.isFormation ? try record(formationID: route.formationID)
                                           : try record(circleID: route.circleID)
        switch found?.phase {
        case "committed":
            // From here on the route carries the Provider-assigned CircleID,
            // which scopes keys, nonces and every Circle row.
            var resolved = route
            resolved.circleID = found!.circleID
            note.circleID = found!.circleID
            return try existing(request, route: resolved)
        case nil where route.kind == .provision: return try firstProvision(request, route: route)
        // No key can be resolved for a formation or Circle without a current record.
        case nil: throw Denial.failed
        default: throw Denial.unavailable
        }
    }

    /// A first PUT for a FormationID without a current record: verified
    /// with the creator key the body names, validated, admitted within the
    /// live ceiling, and created in full with a fresh Provider-generated
    /// CircleID. The record is reserved and committed in this one
    /// transaction, so no uncertain reservation can survive a fault.
    private mutating func firstProvision(_ request: ProviderRequest, route: Route) throws -> ProviderResponse {
        let signed = try Authentication.inspect(request, route: route, offer: offer)
        guard let key = Formation.submittedCreatorKey(signed.body, origin: offer.origin, formationID: route.formationID,
                                                      memberID: signed.memberID, keyID: signed.keyID),
              keys.isValid(key), signed.verify(publicKey: key) else { throw Denial.failed }
        note.memberID = signed.memberID
        guard signed.validTime(now) else { throw Denial.signatureExpired }
        let d = try Formation.validateProvisionBody(signed.body)
        try Formation.checkFirstProvision(d, origin: offer.origin, formationID: route.formationID,
                                          memberID: signed.memberID, keyID: signed.keyID, now: now)
        let live = try tx.count("SELECT count(*) AS n FROM circle_records")
        guard live < offer.maxLiveCircles else { throw Denial.unavailable }
        var circleID: String?
        for _ in 0..<Engine.circleIDAttempts where circleID == nil {
            let candidate = generateCircleID()
            guard Syntax.isID(candidate) else { throw ProviderFault("invalid generated CircleID") }
            if try candidate == d.formationID || record(circleID: candidate) != nil { continue }
            circleID = candidate
        }
        guard let circleID else { throw ProviderFault("the CircleID generator keeps colliding with current records") }
        note.circleID = circleID
        let c = SQLiteValue.text(circleID)
        try tx.exec("INSERT INTO circle_records(formation_id,circle_id,phase) VALUES (?,?,'reserved')",
                    [.text(d.formationID), c])
        try tx.exec("""
            INSERT INTO circles(circle_id,circle_state,formation_id,formation_profile,creator_member_id,
              formation_issued_at,formation_expires_at,formation_outcome,formation_context_commitment,
              roster_commitment,formation_descriptor_jcs,provision_jcs,created_at)
            VALUES (?,'pending',?,?,?,?,?,'pending',?,?,?,?,?)
            """, [c, .text(d.formationID), .text(d.formationProfile), .text(d.creatorMemberID),
                  .integer(d.issuedAt), .integer(d.expiresAt), .text(d.formationContextCommitment),
                  .text(d.rosterCommitment), .blob(d.descriptorJCS), .blob(d.fullJCS), .integer(now)])
        for member in d.roster {
            let m = SQLiteValue.text(member.memberID)
            try tx.exec("INSERT INTO members(circle_id,member_id,initial_key_id,member_state) VALUES (?,?,?,'pending')",
                        [c, m, .text(member.keyID)])
            try tx.exec("""
                INSERT INTO member_keys(circle_id,member_id,key_id,public_key,key_state,registered_at)
                VALUES (?,?,?,?,'pending',?)
                """, [c, m, .text(member.keyID), .blob(member.publicKey), .integer(now)])
            try tx.exec("""
                INSERT INTO resource_windows(circle_id,member_id,minute_bucket,data_count,control_count,day_bucket,new_appends)
                VALUES (?,?,?,0,?,?,0)
                """, [c, m, .integer(now / 60), .integer(member.memberID == d.creatorMemberID ? 1 : 0), .integer(now / 86400)])
        }
        try tx.exec("""
            INSERT INTO request_nonces(circle_id,member_id,key_id,nonce,expires_at,consumed_at) VALUES (?,?,?,?,?,?)
            """, [c, .text(signed.memberID), .text(signed.keyID), .text(signed.nonce), .integer(signed.expiresAt), .integer(now)])
        try tx.exec("UPDATE circle_records SET phase='committed' WHERE formation_id=? AND circle_id=? AND phase='reserved'",
                    [.text(d.formationID), c])
        return try formationResponse(try meta(circleID), status: 201)
    }

    // MARK: - Existing Circle

    private mutating func existing(_ request: ProviderRequest, route: Route) throws -> ProviderResponse {
        let signed = try Authentication.inspect(request, route: route, offer: offer)
        guard let stored = try tx.row("""
            SELECT k.public_key FROM members m JOIN member_keys k
              ON k.circle_id=m.circle_id AND k.member_id=m.member_id AND k.key_id=?
            WHERE m.circle_id=? AND m.member_id=?
            """, [.text(signed.keyID), .text(route.circleID), .text(signed.memberID)]),
              case let key = try stored.blob("public_key"), keys.isValid(key), signed.verify(publicKey: key)
        else { throw Denial.failed }
        note.memberID = signed.memberID
        let op = try Operation(route: route, signed: signed)
        var m = try meta(route.circleID)
        let eligible = try classify(&m, signed, op)
        try admit(signed, op)
        if !op.kind.isControl { m = try refreshRetention(m) }
        defer { note.circleState = (try? meta(route.circleID))?.state }
        switch op.kind {
        case .head: return head(m)
        case .fetch: return try fetch(m, op)
        case .append: return try append(m, signed, op)
        case .leave: return try leave(m, signed, eligible)
        case .rotationRegister: return try registerRotation(signed, op)
        case .rotationConfirm: return try confirmRotation(signed, eligible)
        case .activate, .abort, .provision: return try formationCommand(m, signed, op)
        default: throw ProviderFault("unadmitted operation")
        }
    }

    /// The operation's own representation, parsed after the signature.
    struct Operation {
        var kind: RouteKind
        var newKeyID = ""
        var body: [UInt8] = []
        var canonicalShape = false
        var binding: (formationID: String, rosterCommitment: String)?
        var after: UInt64 = 0
        var afterText = ""
        var pageLimit = Engine.maxPageRows
        var atHead: UInt64 = 0
        var messageID = ""

        init(route: Route, signed: SignedRequest) throws {
            kind = route.kind
            body = signed.body
            switch route.kind {
            case .provision: canonicalShape = Formation.canonicalProvisionShape(body)
            case .activate, .abort: binding = Formation.confirmationBinding(body)
            case .rotationRegister, .rotationConfirm: newKeyID = route.keyID ?? ""
            case .fetch:
                after = route.after
                afterText = route.afterText
                if let limit = route.limit {
                    pageLimit = limit.count > 3 ? Engine.maxPageRows : min(Int(limit) ?? Engine.maxPageRows, Engine.maxPageRows)
                }
            case .append:
                atHead = route.atHead
                messageID = signed.messageID ?? ""
            default: break
            }
        }
    }

    struct Meta {
        var circleID: String
        var state: String
        var outcome: String
        var formationID: String
        var creatorMemberID: String
        var formationExpiresAt: Int64
        var abortMemberID: String?
        var rosterCommitment: String
        var provisionJCS: [UInt8]
        var head: Int64
        var floor: Int64
        var closedAt: Int64?
        var finalHead: Int64?
        var count: Int64
        var bytes: Int64
    }

    private func meta(_ circleID: String) throws -> Meta {
        let r = try tx.one("SELECT * FROM circles WHERE circle_id=?", [.text(circleID)])
        return Meta(
            circleID: circleID, state: try r.text("circle_state"), outcome: try r.text("formation_outcome"),
            formationID: try r.text("formation_id"), creatorMemberID: try r.text("creator_member_id"),
            formationExpiresAt: try r.int("formation_expires_at"), abortMemberID: try r.optionalText("formation_abort_member_id"),
            rosterCommitment: try r.text("roster_commitment"), provisionJCS: try r.blob("provision_jcs"),
            head: try r.int("head_sequence"), floor: try r.int("retention_floor"), closedAt: try r.optionalInt("closed_at"),
            finalHead: try r.optionalInt("final_head"), count: try r.int("retained_message_count"),
            bytes: try r.int("retained_payload_bytes"))
    }

    struct Member {
        var state: String
        var initialKeyID: String
        var keyState: String
    }

    private func member(_ m: Meta, _ s: SignedRequest) throws -> Member {
        let r = try tx.one("""
            SELECT m.member_state, m.initial_key_id, k.key_state FROM members m JOIN member_keys k
              ON k.circle_id=m.circle_id AND k.member_id=m.member_id AND k.key_id=?
            WHERE m.circle_id=? AND m.member_id=?
            """, [.text(s.keyID), .text(m.circleID), .text(s.memberID)])
        return Member(state: try r.text("member_state"), initialKeyID: try r.text("initial_key_id"),
                      keyState: try r.text("key_state"))
    }

    // MARK: - Authorization class

    enum Eligible {
        case ordinary
        case leaveReceipt(Receipt)
        case rotation(Rotation, RotationClass)
    }

    enum RotationClass { case pending, expired, retry }

    /// `#classify`: proof time, lifecycle state and key state decide whether
    /// the operation may proceed, and as which class.
    private func classify(_ m: inout Meta, _ s: SignedRequest, _ op: Operation) throws -> Eligible {
        guard s.validTime(now) else { throw Denial.signatureExpired }
        var member = try self.member(m, s)
        if m.state == "pending" {
            if now >= m.formationExpiresAt {
                m = try terminatePending(m, outcome: "expired", aborter: nil)
                member = try self.member(m, s)
            } else {
                guard op.kind.isFormation, member.state == "pending", member.keyState == "pending",
                      member.initialKeyID == s.keyID else { throw Denial(403, "authorization_key_inactive") }
                if op.kind == .provision && s.memberID != m.creatorMemberID { throw Denial(403, "member_not_authorized") }
                return .ordinary
            }
        }
        if m.state == "active" {
            try expireDueRotations(m.circleID)
            member = try self.member(m, s)
        }
        if m.state == "closed" {
            if m.outcome != "activated" {
                if op.kind.isFormation, member.initialKeyID == s.keyID, member.keyState == "revoked",
                   now <= m.formationExpiresAt + Formation.terminalGrace,
                   op.kind != .provision || s.memberID == m.creatorMemberID, formationMatches(m, op) {
                    return .ordinary
                }
                throw Denial.notFound
            }
            if member.state == "departed" {
                if op.kind == .leave, let r = try receipt(m.circleID, s.memberID), member.keyState == "revoked",
                   r.keyID == s.keyID, now < r.expiresAt {
                    return .leaveReceipt(r)
                }
                throw Denial.notFound
            }
            if now >= (m.closedAt ?? 0) + offer.retentionSeconds { throw Denial.notFound }
        }
        if m.state == "active" && op.kind == .rotationConfirm && member.state == "active" {
            guard s.keyID == op.newKeyID else { throw Denial.failed }
            if let r = try rotation(m.circleID, s.memberID, op.newKeyID) {
                if r.state == "pending", member.keyState == "pending", r.newState == "pending", r.oldState == "active",
                   now < r.expiresAt { return .rotation(r, .pending) }
                if r.state == "expired", member.keyState == "expired", r.newState == "expired", now >= r.expiresAt {
                    return .rotation(r, .expired)
                }
                if r.state == "confirmed", member.keyState == "active", r.newState == "active", r.oldState == "retired",
                   (r.confirmedAt ?? .max) <= now { return .rotation(r, .retry) }
            }
            throw Denial(403, member.keyState == "active" ? "member_not_authorized" : "authorization_key_inactive")
        }
        guard member.state == "active", member.keyState == "active" else { throw Denial(403, "authorization_key_inactive") }
        if m.state == "closed" && ![.head, .fetch, .leave].contains(op.kind) { throw Denial(410, "circle_closed") }
        if m.state == "active" && op.kind.isFormation {
            if op.kind == .activate && member.initialKeyID != s.keyID { throw Denial(403, "member_not_authorized") }
            if op.kind == .provision && (member.initialKeyID != s.keyID || s.memberID != m.creatorMemberID) {
                throw Denial(403, "member_not_authorized")
            }
        }
        return .ordinary
    }

    private func formationMatches(_ m: Meta, _ op: Operation) -> Bool {
        if op.kind == .provision { return op.canonicalShape && op.body == m.provisionJCS }
        guard let binding = op.binding else { return false }
        return binding.formationID == m.formationID && binding.rosterCommitment == m.rosterCommitment
    }

    private func terminatePending(_ m: Meta, outcome: String, aborter: String?) throws -> Meta {
        let c = SQLiteValue.text(m.circleID)
        try tx.exec("UPDATE member_keys SET key_state='revoked' WHERE circle_id=? AND key_state='pending'", [c])
        try tx.exec("""
            UPDATE circles SET circle_state='closed',formation_outcome=?,formation_abort_member_id=?
            WHERE circle_id=? AND circle_state='pending'
            """, [.text(outcome), aborter.map(SQLiteValue.text) ?? .null, c])
        return try meta(m.circleID)
    }

    // MARK: - Admission

    /// Nonce replay and the per-member control/data request budget; the
    /// nonce and the counter are recorded even if the operation is denied.
    private func admit(_ s: SignedRequest, _ op: Operation) throws {
        let c = SQLiteValue.text(s.route.circleID), member = SQLiteValue.text(s.memberID)
        let w = try tx.one("SELECT * FROM resource_windows WHERE circle_id=? AND member_id=?", [c, member])
        let minute = now / 60
        try tx.exec("DELETE FROM request_nonces WHERE circle_id=? AND expires_at<?", [c, .integer(now)])
        if try tx.exists("SELECT 1 FROM request_nonces WHERE circle_id=? AND member_id=? AND key_id=? AND nonce=?",
                         [c, member, .text(s.keyID), .text(s.nonce)]) {
            throw Denial(401, "nonce_replayed")
        }
        let sameMinute = try w.int("minute_bucket") == minute
        let data = sameMinute ? try w.int("data_count") : 0
        let control = sameMinute ? try w.int("control_count") : 0
        let isControl = op.kind.isControl
        if isControl ? control >= offer.controlRequestsPerMemberPerMinute : data >= offer.dataRequestsPerMemberPerMinute {
            throw Denial(429, "rate_limited", retryAfter: 60 - now % 60)
        }
        try tx.exec("""
            INSERT INTO request_nonces(circle_id,member_id,key_id,nonce,expires_at,consumed_at) VALUES (?,?,?,?,?,?)
            """, [c, member, .text(s.keyID), .text(s.nonce), .integer(s.expiresAt), .integer(now)])
        try tx.exec("UPDATE resource_windows SET minute_bucket=?,data_count=?,control_count=? WHERE circle_id=? AND member_id=?",
                    [.integer(minute), .integer(data + (isControl ? 0 : 1)), .integer(control + (isControl ? 1 : 0)), c, member])
    }

    /// Expires every retained message stored at or before now - R and moves
    /// the retention floor past them.
    private func refreshRetention(_ m: Meta) throws -> Meta {
        let cutoff = now - offer.retentionSeconds
        guard cutoff >= 0 else { return m }
        let c = SQLiteValue.text(m.circleID)
        let expired = try tx.rows("""
            SELECT sequence, length(payload) AS bytes FROM messages WHERE circle_id=? AND stored_at<=? ORDER BY sequence
            """, [c, .integer(cutoff)])
        guard let last = expired.last else { return m }
        var expected = m.floor, bytes: Int64 = 0
        for row in expired {
            guard try row.int("sequence") == expected else { throw ProviderFault("expired rows are not a prefix") }
            expected += 1
            bytes += try row.int("bytes")
        }
        try tx.exec("DELETE FROM messages WHERE circle_id=? AND sequence<=?", [c, .integer(try last.int("sequence"))])
        try tx.exec("""
            UPDATE circles SET retention_floor=?,retained_message_count=retained_message_count-?,
              retained_payload_bytes=retained_payload_bytes-? WHERE circle_id=?
            """, [.integer(expected), .integer(Int64(expired.count)), .integer(bytes), c])
        return try meta(m.circleID)
    }

    // MARK: - Head and Fetch

    private func head(_ m: Meta) -> ProviderResponse {
        var body: [(String, WireJSON)] = [
            ("state", .string(m.state)), ("head", .string(String(m.head))), ("retentionFloor", .string(String(m.floor))),
            ("minimumRetentionSeconds", .int(offer.retentionSeconds)),
        ]
        if m.state == "closed" { body.append(("closedAt", .int(m.closedAt ?? 0))) }
        return .json(200, .object(body))
    }

    private func fetch(_ m: Meta, _ op: Operation) throws -> ProviderResponse {
        let h = UInt64(m.head), f = UInt64(m.floor)
        if op.after > h { throw Denial(400, "cursor_ahead") }
        if op.after + 1 < f {
            throw Denial(410, "cursor_expired", extra: [
                ("requestedCursor", .string(op.afterText)), ("retentionFloor", .string(String(f))), ("head", .string(String(h))),
            ])
        }
        let c = SQLiteValue.text(m.circleID)
        let rows = try tx.rows("""
            SELECT sequence, stored_at, length(payload) AS bytes FROM messages
            WHERE circle_id=? AND sequence>? ORDER BY sequence LIMIT ?
            """, [c, .integer(Int64(op.after)), .integer(Int64(op.pageLimit))])
        var messages: [WireJSON] = []
        var total = 0
        var expected = Int64(op.after) + 1
        for row in rows {
            let sequence = try row.int("sequence"), size = Int(try row.int("bytes")), stored = try row.int("stored_at")
            guard sequence == expected, stored + offer.retentionSeconds > now else { throw ProviderFault("invalid snapshot") }
            if total + size > Engine.maxPageBytes { break }
            let record = try tx.one("SELECT sender_member_id, message_id, payload FROM messages WHERE circle_id=? AND sequence=?",
                                    [c, .integer(sequence)])
            messages.append(.object([
                ("messageID", .string(try record.text("message_id"))),
                ("senderMemberID", .string(try record.text("sender_member_id"))),
                ("sequence", .string(String(sequence))),
                ("storedAt", .string(Syntax.isoSecond(stored))),
                ("payload", .string(Base64.url(try record.blob("payload")))),
            ]))
            expected += 1
            total += size
        }
        if UInt64(op.after) < h && messages.isEmpty { throw ProviderFault("missing snapshot row") }
        var body: [(String, WireJSON)] = [
            ("messages", .array(messages)), ("nextCursor", .string(String(expected - 1))),
            ("headAtRead", .string(String(m.head))), ("retentionFloorAtRead", .string(String(m.floor))),
            ("hasMore", .bool(expected - 1 < m.head)), ("stateAtRead", .string(m.state)),
        ]
        if m.state == "closed" { body.append(("closedAt", .int(m.closedAt ?? 0))) }
        return .json(200, .object(body))
    }

    // MARK: - Append

    private mutating func append(_ m: Meta, _ s: SignedRequest, _ op: Operation) throws -> ProviderResponse {
        let payload = op.body
        let digest = Base64.url([UInt8](SHA256.hash(data: payload)))
        let c = SQLiteValue.text(m.circleID)
        note.payloadBytes = payload.count
        if let existing = try tx.row("""
            SELECT sequence, payload, payload_sha256, stored_at FROM messages
            WHERE circle_id=? AND sender_member_id=? AND message_id=?
            """, [c, .text(s.memberID), .text(op.messageID)]) {
            let sequence = try existing.int("sequence")
            guard try existing.blob("payload") == payload, Int64(op.atHead) == sequence - 1 else {
                throw Denial(409, "message_id_conflict")
            }
            guard try existing.text("payload_sha256") == digest else { throw ProviderFault("incoherent retained digest") }
            note.sequence = sequence
            return appendResponse(200, op.messageID, sequence, digest, try existing.int("stored_at"))
        }
        guard let issued = Syntax.messageIDIssued(op.messageID) else { throw Denial.invalid }
        if issued > now + 60 { throw Denial.invalid }
        if now >= issued + 86400 { throw Denial(410, "message_id_expired") }
        if op.atHead < UInt64(m.head) { throw Denial(409, "head_changed") }
        if op.atHead > UInt64(m.head) { throw Denial.invalid }
        if m.head >= Engine.maxSequence || now > Syntax.maxTime - offer.retentionSeconds { throw Denial.unavailable }
        let w = try tx.one("SELECT day_bucket, new_appends FROM resource_windows WHERE circle_id=? AND member_id=?",
                           [c, .text(s.memberID)])
        let day = now / 86400
        let used = try w.int("day_bucket") == day ? try w.int("new_appends") : 0
        let dailyDelay = used >= offer.newAppendsPerMemberPerDay ? 86400 - now % 86400 : 0
        let storageDelay = try capacityDelay(m, incoming: Int64(payload.count))
        if storageDelay > 0 || dailyDelay > 0 {
            throw Denial(429, storageDelay > 0 ? "circle_capacity" : "rate_limited", retryAfter: max(storageDelay, dailyDelay))
        }
        let next = m.head + 1
        try tx.exec("UPDATE resource_windows SET day_bucket=?,new_appends=? WHERE circle_id=? AND member_id=?",
                    [.integer(day), .integer(used + 1), c, .text(s.memberID)])
        try tx.exec("""
            INSERT INTO messages(circle_id,sequence,sender_member_id,message_id,payload,payload_sha256,stored_at)
            VALUES (?,?,?,?,?,?,?)
            """, [c, .integer(next), .text(s.memberID), .text(op.messageID), .blob(payload), .text(digest), .integer(now)])
        try tx.exec("""
            UPDATE circles SET head_sequence=?,retained_message_count=retained_message_count+1,
              retained_payload_bytes=retained_payload_bytes+? WHERE circle_id=?
            """, [.integer(next), .integer(Int64(payload.count)), c])
        note.sequence = next
        return appendResponse(201, op.messageID, next, digest, now)
    }

    private func appendResponse(_ status: Int, _ messageID: String, _ sequence: Int64, _ digest: String,
                                _ storedAt: Int64) -> ProviderResponse {
        .json(status, .object([
            ("messageID", .string(messageID)), ("sequence", .string(String(sequence))),
            ("payloadDigest", .object([("algorithm", .string("sha-256")), ("value", .string(digest))])),
            ("storedAt", .string(Syntax.isoSecond(storedAt))),
        ]))
    }

    /// Seconds until enough retained messages expire to make room for a new
    /// message of `incoming` bytes (0 when there is room now).
    private func capacityDelay(_ m: Meta, incoming: Int64) throws -> Int64 {
        let shortBytes = m.bytes + incoming - offer.maxRetainedPayloadBytes
        let shortRows: Int64 = m.count == offer.maxRetainedMessages ? 1 : 0
        if shortBytes <= 0 && shortRows == 0 { return 0 }
        let rows = try tx.rows("""
            SELECT stored_at, length(payload) AS bytes FROM messages WHERE circle_id=? ORDER BY sequence LIMIT ?
            """, [.text(m.circleID), .integer(max(shortRows, shortBytes))])
        var freed: Int64 = 0, n: Int64 = 0
        for row in rows {
            freed += try row.int("bytes")
            n += 1
            if freed >= shortBytes && n >= shortRows {
                return try row.int("stored_at") + offer.retentionSeconds - now
            }
        }
        throw ProviderFault("no sufficient retained prefix")
    }

    // MARK: - Leave

    struct Receipt {
        var keyID: String
        var departedAt: Int64
        var expiresAt: Int64
    }

    private func receipt(_ circleID: String, _ memberID: String) throws -> Receipt? {
        guard let r = try tx.row("SELECT * FROM leave_receipts WHERE circle_id=? AND member_id=?",
                                 [.text(circleID), .text(memberID)]) else { return nil }
        return Receipt(keyID: try r.text("authorizing_key_id"), departedAt: try r.int("departed_at"),
                       expiresAt: try r.int("receipt_expires_at"))
    }

    private func leave(_ m: Meta, _ s: SignedRequest, _ eligible: Eligible) throws -> ProviderResponse {
        if case .leaveReceipt(let receipt) = eligible { return leaveResponse(m, s.memberID, receipt) }
        if now > Syntax.maxTime - Engine.leaveReceiptSeconds { throw Denial.unavailable }
        if m.state == "active" && now > Syntax.maxTime - offer.retentionSeconds { throw Denial.unavailable }
        let c = SQLiteValue.text(m.circleID), member = SQLiteValue.text(s.memberID)
        if try receipt(m.circleID, s.memberID) != nil { throw ProviderFault("receipt exists for a current member") }
        if m.state == "active" {
            // The first Leave closes the Circle; the head is never incremented.
            try tx.exec("UPDATE circles SET circle_state='closed',closed_at=?,final_head=head_sequence WHERE circle_id=?",
                        [.integer(now), c])
            try tx.exec("""
                UPDATE member_keys SET key_state='revoked' WHERE circle_id=? AND (member_id,key_id) IN
                  (SELECT member_id,new_key_id FROM rotations WHERE circle_id=? AND rotation_state='pending')
                """, [c, c])
            try tx.exec("UPDATE rotations SET rotation_state='cancelled' WHERE circle_id=? AND rotation_state='pending'", [c])
        }
        try tx.exec("UPDATE members SET member_state='departed' WHERE circle_id=? AND member_id=?", [c, member])
        try tx.exec("UPDATE member_keys SET key_state='revoked' WHERE circle_id=? AND member_id=?", [c, member])
        try tx.exec("""
            INSERT INTO leave_receipts(circle_id,member_id,authorizing_key_id,departed_at,receipt_expires_at)
            VALUES (?,?,?,?,?)
            """, [c, member, .text(s.keyID), .integer(now), .integer(now + Engine.leaveReceiptSeconds)])
        return leaveResponse(try meta(m.circleID), s.memberID,
                             Receipt(keyID: s.keyID, departedAt: now, expiresAt: now + Engine.leaveReceiptSeconds))
    }

    private func leaveResponse(_ m: Meta, _ memberID: String, _ receipt: Receipt) -> ProviderResponse {
        .json(200, .object([
            ("circleID", .string(m.circleID)), ("memberID", .string(memberID)), ("state", .string("closed")),
            ("closedAt", .int(m.closedAt ?? 0)), ("finalHead", .string(String(m.finalHead ?? m.head))),
            ("departedAt", .int(receipt.departedAt)), ("receiptExpiresAt", .int(receipt.expiresAt)),
        ]))
    }

    // MARK: - Authorization key rotation

    struct Rotation {
        var memberID: String
        var newKeyID: String
        var oldKeyID: String
        var state: String
        var createdAt: Int64
        var expiresAt: Int64
        var confirmedAt: Int64?
        var newState: String
        var oldState: String
        var publicKey: [UInt8]
    }

    private func rotation(_ circleID: String, _ memberID: String, _ keyID: String) throws -> Rotation? {
        guard let r = try tx.row("""
            SELECT r.*, n.key_state AS new_state, n.public_key, o.key_state AS old_state FROM rotations r
            JOIN member_keys n ON n.circle_id=r.circle_id AND n.member_id=r.member_id AND n.key_id=r.new_key_id
            JOIN member_keys o ON o.circle_id=r.circle_id AND o.member_id=r.member_id AND o.key_id=r.old_key_id
            WHERE r.circle_id=? AND r.member_id=? AND r.new_key_id=?
            """, [.text(circleID), .text(memberID), .text(keyID)]) else { return nil }
        return Rotation(
            memberID: memberID, newKeyID: keyID, oldKeyID: try r.text("old_key_id"), state: try r.text("rotation_state"),
            createdAt: try r.int("created_at"), expiresAt: try r.int("expires_at"), confirmedAt: try r.optionalInt("confirmed_at"),
            newState: try r.text("new_state"), oldState: try r.text("old_state"), publicKey: try r.blob("public_key"))
    }

    private func expireDueRotations(_ circleID: String) throws {
        let c = SQLiteValue.text(circleID)
        let due = try tx.rows("""
            SELECT member_id, new_key_id FROM rotations WHERE circle_id=? AND rotation_state='pending' AND expires_at<=?
            """, [c, .integer(now)])
        for row in due {
            let member = SQLiteValue.text(try row.text("member_id")), key = SQLiteValue.text(try row.text("new_key_id"))
            try tx.exec("UPDATE member_keys SET key_state='expired' WHERE circle_id=? AND member_id=? AND key_id=? AND key_state='pending'",
                        [c, member, key])
            try tx.exec("UPDATE rotations SET rotation_state='expired' WHERE circle_id=? AND member_id=? AND new_key_id=?",
                        [c, member, key])
        }
    }

    private func rotationResponse(_ r: Rotation, status: Int) -> ProviderResponse {
        var body: [(String, WireJSON)] = [
            ("memberID", .string(r.memberID)), ("oldKeyID", .string(r.oldKeyID)), ("newKeyID", .string(r.newKeyID)),
            ("state", .string(r.state)), ("createdAt", .string(Syntax.isoSecond(r.createdAt))),
            ("expiresAt", .string(Syntax.isoSecond(r.expiresAt))),
        ]
        if r.state == "confirmed", let confirmedAt = r.confirmedAt {
            body.append(("confirmedAt", .string(Syntax.isoSecond(confirmedAt))))
        }
        return .json(status, .object(body))
    }

    private func registerRotation(_ s: SignedRequest, _ op: Operation) throws -> ProviderResponse {
        let circleID = s.route.circleID, c = SQLiteValue.text(circleID), member = SQLiteValue.text(s.memberID)
        // Representation and key validity precede every state diagnostic.
        guard let value = try? StrictJSON.parse(op.body), let v = value.exactObject(["algorithm", "publicKey"]),
              v["algorithm"]?.stringValue == "ed25519", let text = v["publicKey"]?.stringValue
        else { throw Denial.invalid }
        guard Syntax.isCommitment(text), let key = Base64.canonicalURL(text, count: 32), keys.isValid(key) else {
            throw Denial.semantic
        }
        if let existing = try rotation(circleID, s.memberID, op.newKeyID), existing.state == "pending",
           existing.oldKeyID == s.keyID, existing.publicKey == key {
            guard existing.newState == "pending", existing.oldState == "active", now < existing.expiresAt else {
                throw ProviderFault("incoherent pending retry")
            }
            return rotationResponse(existing, status: 200)
        }
        if try tx.exists("SELECT 1 FROM member_keys WHERE circle_id=? AND member_id=? AND key_id=?", [c, member, .text(op.newKeyID)])
            || tx.exists("SELECT 1 FROM member_keys WHERE circle_id=? AND public_key=?", [c, .blob(key)]) {
            throw Denial(409, "authorization_key_rotation_conflict")
        }
        if try tx.exists("SELECT 1 FROM rotations WHERE circle_id=? AND member_id=? AND rotation_state='pending'", [c, member]) {
            throw Denial(409, "authorization_key_rotation_pending")
        }
        let used = try tx.count("SELECT count(*) AS n FROM member_keys WHERE circle_id=? AND member_id=?", [c, member])
        if used >= Engine.maxLifetimeKeys { throw Denial(409, "key_budget_exhausted") }
        if now > Syntax.maxTime - Engine.rotationSeconds { throw Denial.unavailable }
        try tx.exec("""
            INSERT INTO member_keys(circle_id,member_id,key_id,public_key,key_state,registered_at) VALUES (?,?,?,?,'pending',?)
            """, [c, member, .text(op.newKeyID), .blob(key), .integer(now)])
        try tx.exec("""
            INSERT INTO rotations(circle_id,member_id,new_key_id,old_key_id,rotation_state,created_at,expires_at)
            VALUES (?,?,?,?,'pending',?,?)
            """, [c, member, .text(op.newKeyID), .text(s.keyID), .integer(now), .integer(now + Engine.rotationSeconds)])
        guard let next = try rotation(circleID, s.memberID, op.newKeyID) else { throw ProviderFault("rotation missing") }
        return rotationResponse(next, status: 201)
    }

    private func confirmRotation(_ s: SignedRequest, _ eligible: Eligible) throws -> ProviderResponse {
        guard case .rotation(let row, let kind) = eligible, row.newKeyID == s.keyID else {
            throw ProviderFault("missing rotation confirmation binding")
        }
        switch kind {
        case .expired: throw Denial(410, "authorization_key_rotation_expired")
        case .retry: return rotationResponse(row, status: 200)
        case .pending: break
        }
        let c = SQLiteValue.text(s.route.circleID), member = SQLiteValue.text(row.memberID)
        // The one-active-key index forces retirement before activation.
        try tx.exec("""
            UPDATE member_keys SET key_state='retired',retired_at=? WHERE circle_id=? AND member_id=? AND key_id=? AND key_state='active'
            """, [.integer(now), c, member, .text(row.oldKeyID)])
        try tx.exec("""
            UPDATE member_keys SET key_state='active',activated_at=? WHERE circle_id=? AND member_id=? AND key_id=? AND key_state='pending'
            """, [.integer(now), c, member, .text(row.newKeyID)])
        try tx.exec("""
            UPDATE rotations SET rotation_state='confirmed',confirmed_at=? WHERE circle_id=? AND member_id=? AND new_key_id=?
            """, [.integer(now), c, member, .text(row.newKeyID)])
        guard let next = try rotation(s.route.circleID, row.memberID, row.newKeyID), next.state == "confirmed" else {
            throw ProviderFault("rotation confirmation failed")
        }
        return rotationResponse(next, status: 200)
    }

    // MARK: - Formation commands

    private func formationResponse(_ m: Meta, status: Int) throws -> ProviderResponse {
        let c = SQLiteValue.text(m.circleID)
        let rosterSize = try tx.count("SELECT count(*) AS n FROM members WHERE circle_id=?", [c])
        let confirmations = try tx.count("SELECT count(*) AS n FROM formation_confirmations WHERE circle_id=?", [c])
        return .json(status, .object([
            ("circleID", .string(m.circleID)), ("state", .string(m.state)), ("rosterCommitment", .string(m.rosterCommitment)),
            ("rosterSize", .int(rosterSize)), ("confirmationsReceived", .int(confirmations)),
            ("formationID", .string(m.formationID)), ("expiresAt", .int(m.formationExpiresAt)),
            ("formationOutcome", .string(m.outcome)),
        ]))
    }

    private func formationCommand(_ m: Meta, _ s: SignedRequest, _ op: Operation) throws -> ProviderResponse {
        if op.kind == .provision {
            guard op.canonicalShape else { throw Denial.invalid }
            guard formationMatches(m, op) else { throw Denial(409, "circle_conflict") }
            if m.state != "closed" { return try formationResponse(m, status: 200) }
        } else {
            guard op.binding != nil else { throw Denial.invalid }
            guard formationMatches(m, op) else { throw Denial(409, "roster_commitment_conflict") }
        }
        if m.state == "closed" {
            if m.outcome == "aborted" && op.kind == .abort && m.abortMemberID == s.memberID {
                return try formationResponse(m, status: 200)
            }
            if m.outcome == "aborted" { throw Denial(410, "formation_aborted") }
            if m.outcome == "expired" { throw Denial(410, "formation_expired") }
            throw ProviderFault("unexpected terminal formation class")
        }
        if m.state == "active" {
            if op.kind == .abort { throw Denial(409, "formation_already_active") }
            return try formationResponse(m, status: 200)
        }
        guard m.state == "pending", now < m.formationExpiresAt else { throw ProviderFault("unqualified pending operation") }
        if op.kind == .abort {
            return try formationResponse(try terminatePending(m, outcome: "aborted", aborter: s.memberID), status: 200)
        }
        let c = SQLiteValue.text(m.circleID)
        if try tx.exists("SELECT 1 FROM formation_confirmations WHERE circle_id=? AND member_id=?", [c, .text(s.memberID)]) {
            return try formationResponse(m, status: 202)
        }
        try tx.exec("INSERT INTO formation_confirmations(circle_id,member_id,initial_key_id,confirmed_at) VALUES (?,?,?,?)",
                    [c, .text(s.memberID), .text(s.keyID), .integer(now)])
        let rosterSize = try tx.count("SELECT count(*) AS n FROM members WHERE circle_id=?", [c])
        let confirmations = try tx.count("SELECT count(*) AS n FROM formation_confirmations WHERE circle_id=?", [c])
        guard confirmations == rosterSize else { return try formationResponse(m, status: 202) }
        // The final confirmation activates every member and initial key.
        try tx.exec("UPDATE member_keys SET key_state='active',activated_at=? WHERE circle_id=? AND key_state='pending'",
                    [.integer(now), c])
        try tx.exec("UPDATE members SET member_state='active' WHERE circle_id=? AND member_state='pending'", [c])
        try tx.exec("UPDATE circles SET circle_state='active',formation_outcome='activated' WHERE circle_id=? AND circle_state='pending'", [c])
        return try formationResponse(try meta(m.circleID), status: 200)
    }
}

extension Engine {
    // MARK: - Retirement

    /// Private maintenance, never reachable over HTTP: logical retirement of
    /// a terminal Circle (CDA-RT-001) once every proof, receipt and retention
    /// window has ended, as `retireCommittedCircle` and
    /// `NamespaceAdmission.retire` of the Node provider. All rows of the
    /// Circle and its namespace record are deleted: no tombstone remains,
    /// the live slot is released, and the CircleID is absent from then on
    /// (never reissued or revived; a later provision of the same FormationID
    /// creates an unrelated Circle with a new CircleID).
    mutating func retire(_ circleID: String) throws -> RetirementOutcome {
        guard Syntax.isID(circleID) else { throw ProviderFault("invalid CircleID") }
        guard let current = try record(circleID: circleID) else { return .retired }
        guard current.phase == "committed" else { return .deferred("uncertain-reservation") }
        var m = try meta(circleID)
        guard m.formationID == current.formationID else { throw ProviderFault("retirement record mismatch") }
        if m.state == "active" { return .deferred("active") }
        if m.state == "pending" {
            if now < m.formationExpiresAt { return .deferred("pending") }
            m = try terminatePending(m, outcome: "expired", aborter: nil)
        }
        guard m.state == "closed" else { throw ProviderFault("retirement requires a terminal Circle") }
        let c = SQLiteValue.text(circleID)
        if m.outcome == "activated" {
            guard let closedAt = m.closedAt else { throw ProviderFault("closed Circle without closedAt") }
            if now < closedAt + offer.retentionSeconds { return .deferred("ordinary-access") }
            for row in try tx.rows("SELECT receipt_expires_at FROM leave_receipts WHERE circle_id=?", [c])
            where now < (try row.int("receipt_expires_at")) {
                return .deferred("leave-receipt")
            }
        } else if now <= m.formationExpiresAt + Formation.terminalGrace {
            // Inclusive historical proof admission; E+300 itself is eligible.
            return .deferred("formation-grace")
        }
        m = try refreshRetention(m)
        guard m.count == 0, m.bytes == 0, try !tx.exists("SELECT 1 FROM messages WHERE circle_id=?", [c]) else {
            throw ProviderFault("unexpired payload at retirement")
        }
        // Every admitted nonce is retained through expires_at inclusive.
        try tx.exec("DELETE FROM request_nonces WHERE circle_id=? AND expires_at<?", [c, .integer(now)])
        if try tx.exists("SELECT 1 FROM request_nonces WHERE circle_id=?", [c]) { return .deferred("nonce-window") }
        for table in ["leave_receipts", "formation_confirmations", "rotations", "resource_windows", "member_keys",
                      "members", "circles"] {
            try tx.exec("DELETE FROM \(table) WHERE circle_id=?", [c])
        }
        try tx.exec("DELETE FROM circle_records WHERE circle_id=? AND formation_id=? AND phase='committed'",
                    [c, .text(current.formationID)])
        guard try record(circleID: circleID) == nil else { throw ProviderFault("retirement left a record") }
        return .retired
    }
}

/// The result of a retirement attempt.
public enum RetirementOutcome: Sendable, Equatable {
    /// The Circle's rows and its namespace record are gone (or never existed).
    case retired
    /// Not yet: a window is still open (`active`, `pending`,
    /// `ordinary-access`, `leave-receipt`, `formation-grace`,
    /// `nonce-window`) or the record is an uncertain reservation.
    case deferred(String)
}

/// Public keys that passed the strict point and subgroup check, so that each
/// key is checked once per process.
final class ValidatedKeys: Sendable {
    private let valid = Mutex<Set<[UInt8]>>([])

    func isValid(_ key: [UInt8]) -> Bool {
        if valid.withLock({ $0.contains(key) }) { return true }
        guard Ed25519Strict.isValidPublicKey(key) else { return false }
        valid.withLock { _ = $0.insert(key) }
        return true
    }
}
