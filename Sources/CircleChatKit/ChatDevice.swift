// Everything one chat device holds: the engine database, the formation hub,
// the app archive and the authorization keys, with the order of steps that
// keeps them consistent:
// - a formation's authorization key is stored under its FormationID right
//   after the core created or joined the attempt, before any provider
//   request (the Provider assigns the CircleID only in its answer);
// - activation runs the core's provider requests (FormationDeliveryDriver);
//   the core pins the Provider-assigned CircleID from the first validated
//   status and the record takes it over from the core's status;
// - only a locally `activated` (hence pinned) formation becomes a chat;
// - labels come from the bound roster the core verified.
import CirclePost
import Foundation

/// Where an activation run stands.
public enum ActivationProgress: Equatable, Sendable {
    /// Locally active: the Circle is a chat now.
    case activated
    /// Not yet: the core waits for something (readiness, other members'
    /// confirmations) or schedules the next request at `notBefore`.
    case waiting(reason: String, notBefore: UInt64?)
    /// Stopped or terminal; no chat will come from this attempt.
    case stopped(String)
}

public enum ChatDeviceError: Error, Equatable {
    /// No record (or, for a chat, no activated record) for this FormationID.
    case unknownFormation(String)
    /// The chat has no own message with this ID.
    case unknownMessage(String)
}

/// Everything one chat device holds: engine, formation, messages and keys.
public actor ChatDevice {
    public let engine: CircleMls
    public let hub: FormationHub
    public let store: any ChatStore
    public let keys: any AuthorizationKeyStore
    private let makeClient: @Sendable (String) throws -> CirclePostClient
    private let clock: @Sendable () -> UInt64
    private var chats: [String: CircleChat] = [:]
    /// The key for a typed code, until its run reports `.code(.joined)`.
    private var codeKey: AuthorizationKey?

    /// Opens the engine in `directory/engine` and uses `store` for the app's
    /// records and messages; without one, the JSON ChatArchive in
    /// `directory/chat`. `makeClient` builds the CirclePost client for a Circle's
    /// provider origin (the app decides the transport, e.g. loopback in
    /// development).
    ///
    /// `clock` also dates the formation, but the MLS engine checks the lifetime
    /// of a KeyPackage against the clock of the computer. A `clock` that is
    /// far from it can go on with existing Circles, not form a new one.
    public init(
        directory: URL, keys: any AuthorizationKeyStore, store: (any ChatStore)? = nil,
        makeClient: @escaping @Sendable (String) throws -> CirclePostClient,
        clock: @escaping @Sendable () -> UInt64 = { UInt64(Date().timeIntervalSince1970) }
    ) throws {
        engine = try CircleStorage.openEngine(in: directory.appendingPathComponent("engine"))
        self.store = try store ?? ChatArchive(directory: directory.appendingPathComponent("chat"))
        hub = FormationHub(engine: engine, clock: clock)
        self.keys = keys
        self.makeClient = makeClient
        self.clock = clock
    }

    public func records() async throws -> [CircleRecord] { try await store.records() }

    /// FormationIDs whose envelopes may still move (not activated, not stopped).
    public func formingIDs() async throws -> [String] {
        try await store.records().filter { !$0.activated && $0.stopped == nil }.map(\.formationID)
    }

    // MARK: Formation

    /// The creator starts a Circle for the intended roster.
    public func createCircle(ownLabel: String, otherLabels: [String], deliveryOrigin: String) async throws -> CircleRecord {
        let key = AuthorizationKey.generate()
        let status = try await hub.create(deliveryOrigin: deliveryOrigin, ownLabel: ownLabel, otherLabels: otherLabels, key: key)
        try keys.save(key, formationID: try FormationID(status.formationId), slot: .active)
        var record = CircleRecord(formationID: status.formationId, circleID: status.circleId, memberID: status.memberId,
                                  creator: true, deliveryOrigin: deliveryOrigin, labels: [:], createdAt: clock())
        record.labels = Self.labels(status)
        try await store.save(record)
        return record
    }

    /// The invitee scanned Q1: returns the record and the Q2 text to show.
    public func scanInvitation(_ qrText: String) async throws -> (CircleRecord, responseQR: String) {
        let key = AuthorizationKey.generate()
        let scan = try await hub.scanInvitation(qrText: qrText, key: key)
        try keys.save(key, formationID: try FormationID(scan.status.formationId), slot: .active)
        let record = CircleRecord(formationID: scan.status.formationId, circleID: scan.status.circleId, memberID: scan.status.memberId,
                                  creator: false, deliveryOrigin: scan.status.deliveryOrigin ?? "", labels: Self.labels(scan.status),
                                  createdAt: clock())
        try await store.save(record)
        return (record, scan.responseQr)
    }

    /// The invitee typed a code (CP-PC-001). The run continues on the carrier;
    /// once the hub reports `.code(.joined)`, call `codeJoined`.
    @discardableResult
    public func enterCode(_ code: String) async throws -> Bool {
        let key = AuthorizationKey.generate()
        let before = codeKey
        codeKey = key
        do {
            return try await hub.enterCode(code, key: key)
        } catch {
            // A malformed code changes nothing in the hub.
            codeKey = before
            throw error
        }
    }

    /// The person gave up on the typed code before `.code(.joined)`.
    public func cancelCodeEntry() async {
        codeKey = nil
        await hub.cancelCodeEntry()
    }

    /// After `.code(.joined)`: stores the key and the record, as after a scan.
    @discardableResult
    public func codeJoined(_ formationID: String) async throws -> CircleRecord {
        guard let key = codeKey else { throw ChatDeviceError.unknownFormation(formationID) }
        codeKey = nil
        try keys.save(key, formationID: try FormationID(formationID), slot: .active)
        let status = try await hub.status(formationID: formationID)
        let record = CircleRecord(formationID: formationID, circleID: status.circleId, memberID: status.memberId,
                                  creator: false, deliveryOrigin: status.deliveryOrigin ?? "", labels: Self.labels(status),
                                  createdAt: clock())
        try await store.save(record)
        return record
    }

    /// The core's status, with the record's labels, origin and stop refreshed.
    public func status(_ formationID: String) async throws -> FormationStatus {
        let status = try await hub.status(formationID: formationID)
        if var record = try await store.record(formationID: formationID) {
            let before = record
            let labels = Self.labels(status)
            if !labels.isEmpty { record.labels = labels }
            if let origin = status.deliveryOrigin, !origin.isEmpty { record.deliveryOrigin = origin }
            // The core's pin is authoritative and never changes once set.
            if let circleID = status.circleId { record.circleID = circleID }
            record.stopped = status.stopped
            if status.stage == .activated { record.activated = true }
            if record != before { try await store.save(record) }
        }
        return status
    }

    /// Cancels an unfinished attempt.
    public func stop(_ formationID: String) async throws {
        _ = try await hub.stop(formationID: formationID, reason: "cancelled by the person")
        _ = try await status(formationID)
    }

    /// Runs the core's provider requests once (CP-FP-001 §6), waiting at most
    /// `maxWait` seconds for a scheduled request.
    public func activate(_ formationID: String, maxWait: UInt64 = 10) async throws -> ActivationProgress {
        // First the status: it completes the record, which has no origin yet
        // right after a scan.
        let current = try await status(formationID)
        guard let record = try await store.record(formationID: formationID) else { throw ChatDeviceError.unknownFormation(formationID) }
        if current.stage == .activated { return .activated }
        if let stopped = current.stopped { return .stopped(stopped) }
        guard current.stage == .readinessComplete else { return .waiting(reason: "readiness", notBefore: nil) }
        let driver = FormationDeliveryDriver(engine: engine, client: try makeClient(record.deliveryOrigin),
                                             credential: try credential(record), maxWait: maxWait, clock: clock)
        let run = try await driver.run(formationID: formationID)
        let after = try await status(formationID)
        if after.stage == .activated { return .activated }
        if let stopped = after.stopped { return .stopped(stopped) }
        switch run {
        case let .deferred(notBefore, _): return .waiting(reason: "scheduled", notBefore: notBefore)
        case let .idle(reason, _): return .waiting(reason: reason, notBefore: nil)
        }
    }

    /// Runs activation until the Circle is active or stopped: sleeps until
    /// each scheduled request is due and polls every `poll` seconds while the
    /// core waits for others (readiness, the other members' confirmations).
    /// Cancel the task to give up; nothing is lost, a later run continues,
    /// also after the core used up its attempts for one run or paused.
    public func activateUntilSettled(
        _ formationID: String, poll: UInt64 = 3,
        sleep: @Sendable (UInt64) async throws -> Void = { try await Task.sleep(nanoseconds: $0 * 1_000_000_000) }
    ) async throws -> ActivationProgress {
        let current = try await status(formationID)
        if current.stage == .readinessComplete, current.stopped == nil {
            _ = try engine.formationDeliveryResume(formationId: formationID, now: clock())
        }
        while true {
            try Task.checkCancellation()
            let progress = try await activate(formationID, maxWait: 15)
            guard case let .waiting(_, notBefore) = progress else { return progress }
            let now = clock()
            let wait = notBefore.map { $0 > now ? $0 - now : 0 } ?? poll
            try await sleep(min(max(wait, 1), 60))
        }
    }

    // MARK: Chat

    /// The chat of an activated Circle.
    public func chat(_ formationID: String) async throws -> CircleChat {
        if let chat = chats[formationID] { return chat }
        guard let record = try await store.record(formationID: formationID), record.activated, let circleID = record.circleID
        else { throw ChatDeviceError.unknownFormation(formationID) }
        let member = CircleMember(engine: engine, client: try makeClient(record.deliveryOrigin), memberID: try MemberID(record.memberID),
                                  formationID: try FormationID(record.formationID), circleID: try CircleID(circleID),
                                  keys: keys, clock: clock)
        if let chat = chats[formationID] { return chat }  // another call finished first
        let chat = CircleChat(member: member, store: store, clock: clock)
        chats[formationID] = chat
        return chat
    }

    /// Marks a Circle closed in the list once its chat saw the closure.
    public func markClosed(_ formationID: String) async throws {
        guard var record = try await store.record(formationID: formationID), !record.closed else { return }
        record.closed = true
        try await store.save(record)
    }

    // MARK: -

    private func credential(_ record: CircleRecord) throws -> MemberCredential {
        guard let key = try keys.load(formationID: try FormationID(record.formationID), slot: .active) else { throw CircleMemberError.noAuthorizationKey }
        return MemberCredential(memberID: try MemberID(record.memberID), key: key)
    }

    static func labels(_ status: FormationStatus) -> [String: String] {
        var labels: [String: String] = [:]
        for slot in status.slots {
            if let id = slot.memberId { labels[id] = slot.displayLabel }
        }
        if labels[status.memberId] == nil, let own = status.slots.first(where: \.own) { labels[status.memberId] = own.displayLabel }
        return labels
    }
}
