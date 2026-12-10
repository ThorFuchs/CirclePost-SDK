import CircleProvider

/// One answered request in the monitor's log.
public struct ActivityEntry: Identifiable, Sendable, Hashable {
    public var id: Int
    public var event: ProviderEvent

    /// A CDA denial (4xx) or a provider failure (5xx).
    public var isDenied: Bool { event.status >= 400 }
}

/// What one member did, as the monitor counted it since the provider started.
public struct MemberActivity: Sendable, Equatable {
    public var requests = 0
    public var denied = 0
    /// Appends the provider stored (201), not retries.
    public var appends = 0
    public var lastActivity: Int64 = 0
    public var lastOperation: String?
}

/// What happened in one Circle, as the monitor counted it.
public struct CircleActivity: Sendable, Equatable {
    public var requests = 0
    public var denied = 0
    public var appends = 0
    public var appendedBytes = 0
    public var lastActivity: Int64 = 0
    public var members: [String: MemberActivity] = [:]
}

/// The monitor's request log: the newest `capacity` entries, plus counters
/// that cover every request since the last start or clear. Built from
/// `ProviderEvent`s only, so it holds metadata and never contents.
public struct ActivityLog: Sendable {
    public let capacity: Int
    /// Oldest first.
    public private(set) var entries: [ActivityEntry] = []
    public private(set) var circles: [String: CircleActivity] = [:]
    public private(set) var totalRequests = 0
    public private(set) var deniedRequests = 0
    /// Requests per HTTP status.
    public private(set) var statusCounts: [Int: Int] = [:]
    private var nextID = 1

    public init(capacity: Int = 5000) {
        self.capacity = max(1, capacity)
    }

    public mutating func record(_ event: ProviderEvent) {
        entries.append(ActivityEntry(id: nextID, event: event))
        nextID += 1
        if entries.count > capacity { entries.removeFirst(entries.count - capacity) }
        totalRequests += 1
        statusCounts[event.status, default: 0] += 1
        let denied = event.status >= 400
        if denied { deniedRequests += 1 }
        guard let circleID = event.circleID else { return }
        let stored = event.operation == "append" && event.status == 201
        var circle = circles[circleID] ?? CircleActivity()
        circle.requests += 1
        circle.lastActivity = max(circle.lastActivity, event.time)
        if denied { circle.denied += 1 }
        if stored {
            circle.appends += 1
            circle.appendedBytes += event.payloadBytes ?? 0
        }
        if let memberID = event.memberID {
            var member = circle.members[memberID] ?? MemberActivity()
            member.requests += 1
            if denied { member.denied += 1 }
            if stored { member.appends += 1 }
            member.lastActivity = max(member.lastActivity, event.time)
            member.lastOperation = event.operation
            circle.members[memberID] = member
        }
        circles[circleID] = circle
    }

    /// The retained entries, newest first; only one Circle's when given.
    public func entries(circleID: String? = nil) -> [ActivityEntry] {
        let selected = circleID.map { id in entries.filter { $0.event.circleID == id } } ?? entries
        return selected.reversed()
    }

    /// Forgets entries and counters; entry IDs keep increasing.
    public mutating func clear() {
        let next = nextID
        self = ActivityLog(capacity: capacity)
        nextID = next
    }
}
