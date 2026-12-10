import CircleProvider
import Foundation
import Observation

/// The monitor's state for the user interface: the provider's run state,
/// the Circle overview and the request log. It runs on the main actor; the
/// provider runs in its own actor.
@MainActor @Observable
public final class MonitorModel {
    public enum Phase: Equatable {
        case stopped
        case starting
        case running(ProviderSession)
        case stopping
        case failed(String)

        public var isRunning: Bool { if case .running = self { true } else { false } }
        public var session: ProviderSession? { if case .running(let s) = self { s } else { nil } }
    }

    public var settings: MonitorSettings
    public private(set) var phase: Phase = .stopped
    public private(set) var overview: ProviderOverview?
    public private(set) var log: ActivityLog
    /// The forward-only test offset of the provider clock.
    public private(set) var clockOffset: Int64 = 0
    /// The last failed action, for an alert.
    public var lastError: String?

    private let host = ProviderHost()
    private let capabilities: () throws -> [UInt8]
    private let requestLog: @Sendable (RequestLogEntry) -> Void
    private var eventTask: Task<Void, Never>?
    private var refreshScheduled = false

    public init(settings: MonitorSettings = MonitorSettings(), logCapacity: Int = 5000,
                capabilities: @escaping () throws -> [UInt8] = { ProviderHost.bundledCapabilities() },
                requestLog: @escaping @Sendable (RequestLogEntry) -> Void = { _ in }) {
        self.settings = settings
        self.log = ActivityLog(capacity: logCapacity)
        self.capabilities = capabilities
        self.requestLog = requestLog
    }

    public func start() async {
        switch phase {
        case .stopped, .failed: break
        default: return
        }
        phase = .starting
        log.clear()
        overview = nil
        clockOffset = 0
        do {
            let (session, events) = try await host.start(settings, capabilities: try capabilities(), requestLog: requestLog)
            phase = .running(session)
            eventTask = Task { [weak self] in
                for await event in events { self?.ingest(event) }
            }
            await refresh()
        } catch {
            phase = .failed(String(describing: error))
        }
    }

    public func stop() async {
        guard phase.isRunning else { return }
        phase = .stopping
        await host.stop()
        await eventTask?.value
        eventTask = nil
        phase = .stopped
    }

    /// Closes and reopens the provider's database, like a process restart.
    public func restartStore() async {
        await perform { try await self.host.restartStore() }
    }

    public func advanceClock(by seconds: Int64) async {
        await perform { self.clockOffset = try await self.host.advanceClock(by: seconds) }
    }

    public func clearLog() {
        log.clear()
    }

    /// Reads the Circle overview again.
    public func refresh() async {
        guard phase.isRunning else { return }
        do {
            overview = try await host.overview()
        } catch {
            lastError = String(describing: error)
        }
    }

    /// Records one event and schedules one overview refresh for a burst.
    func ingest(_ event: ProviderEvent) {
        log.record(event)
        guard !refreshScheduled else { return }
        refreshScheduled = true
        Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(150))
            guard let self else { return }
            self.refreshScheduled = false
            await self.refresh()
        }
    }

    private func perform(_ action: @escaping @MainActor () async throws -> Void) async {
        do {
            try await action()
            await refresh()
        } catch {
            lastError = String(describing: error)
        }
    }
}
