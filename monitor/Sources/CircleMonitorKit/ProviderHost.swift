import CircleProvider
@_exported import struct CircleProviderServer.RequestLogEntry
import CircleProviderServer
import Foundation
import Logging
import ServiceLifecycle
import Synchronization

/// How the monitor runs the provider.
public struct MonitorSettings: Sendable, Equatable, Codable {
    /// Listen address. The loopback interface until S15 adds TLS for the
    /// local network.
    public var host = "127.0.0.1"
    /// CDA listen port; 0 picks a free one.
    public var port = 8787
    /// Whether to open the loopback test control listener (clock, restart),
    /// as `circle-provider --control-port` does for the interop suite.
    public var controlEnabled = false
    public var controlPort = 8788
    /// The external CDA origin the clients pin.
    public var origin = "https://provider.example:8443"
    /// The database directory; nil starts each run in a new temporary one.
    public var directory: String?

    public init() {}
}

/// A running provider as the monitor shows it.
public struct ProviderSession: Sendable, Equatable {
    public var listen: String
    public var control: String?
    public var origin: String
    public var directory: String
    public var startedAt: Date
}

public enum ProviderHostError: Error, Equatable, CustomStringConvertible {
    case alreadyRunning
    case notRunning
    case didNotStart(String)

    public var description: String {
        switch self {
        case .alreadyRunning: "Der Provider läuft bereits."
        case .notRunning: "Der Provider läuft nicht."
        case .didNotStart(let reason): "Der Provider ist nicht gestartet: \(reason)"
        }
    }
}

/// Runs one `CircleProvider` with its HTTP listener (and optionally the
/// loopback test control listener) inside this process.
public actor ProviderHost {
    private var provider: CircleProvider?
    private var clock: ProviderClock?
    private var group: ServiceGroup?
    private var task: Task<Void, Never>?
    public private(set) var session: ProviderSession?

    public init() {}

    /// The discovery fixture (`capabilities-core.json`) of edition
    /// 0.1.0-draft.22, the same bytes as the CDA repository's and the SDK
    /// test fixture.
    public static func bundledCapabilities() -> [UInt8] {
        CapabilitiesFixture.bytes
    }

    /// Starts the provider and returns its session and its metadata event
    /// stream (which ends when the provider stops).
    /// - Parameter requestLog: Called with method, raw target, status and
    ///   problem code of every answered request (never a header or a body).
    public func start(_ settings: MonitorSettings, capabilities fixture: [UInt8],
                      requestLog: @escaping @Sendable (RequestLogEntry) -> Void = { _ in }) async throws
        -> (ProviderSession, AsyncStream<ProviderEvent>) {
        guard provider == nil else { throw ProviderHostError.alreadyRunning }
        let capabilities = try Capabilities(fixture: fixture, origin: settings.origin)
        let directory = settings.directory ?? (NSTemporaryDirectory() + "circle-monitor-" + UUID().uuidString)
        let clock = ProviderClock()
        let provider = try await CircleProvider(capabilities: capabilities, directory: directory, clock: { clock.now })
        let ports = BoundPorts()
        var services: [any Service] = [
            ProviderServer.application(provider: provider, host: settings.host, port: settings.port,
                                       log: requestLog, onRunning: { ports.set(listen: $0) }),
        ]
        if settings.controlEnabled {
            services.append(ControlServer.application(provider: provider, clock: clock, port: settings.controlPort,
                                                      onRunning: { ports.set(control: $0) }))
        }
        let group = ServiceGroup(configuration: .init(
            services: services.map { .init(service: $0) }, gracefulShutdownSignals: [],
            logger: Logger(label: "circle-monitor", factory: { _ in SwiftLogNoOpLogHandler() })))
        let task = Task {
            do { try await group.run() } catch { ports.fail(String(describing: error)) }
            ports.fail("the listeners stopped")
        }
        let deadline = ContinuousClock.now + .seconds(10)
        var bound: (listen: Int, control: Int?)?
        while bound == nil {
            if let failure = ports.failure {
                await provider.close()
                throw ProviderHostError.didNotStart(failure)
            }
            if ContinuousClock.now > deadline {
                await group.triggerGracefulShutdown()
                await task.value
                await provider.close()
                throw ProviderHostError.didNotStart("no listener within 10 s")
            }
            bound = ports.ready(needsControl: settings.controlEnabled)
            if bound == nil { try? await Task.sleep(for: .milliseconds(10)) }
        }
        let session = ProviderSession(
            listen: "http://\(settings.host):\(bound!.listen)", control: bound!.control.map { "http://127.0.0.1:\($0)" },
            origin: settings.origin, directory: directory, startedAt: Date())
        self.provider = provider
        self.clock = clock
        self.group = group
        self.task = task
        self.session = session
        return (session, provider.events)
    }

    /// Stops the listeners and closes the database. The event stream ends.
    public func stop() async {
        guard let provider else { return }
        await group?.triggerGracefulShutdown()
        await task?.value
        await provider.close()
        self.provider = nil
        self.clock = nil
        self.group = nil
        self.task = nil
        self.session = nil
    }

    /// Closes and reopens the database, like a provider process restart.
    public func restartStore() async throws {
        guard let provider else { throw ProviderHostError.notRunning }
        try await provider.restart()
    }

    /// Moves the provider clock forward (as the test control does) and
    /// returns the total offset.
    @discardableResult
    public func advanceClock(by seconds: Int64) throws -> Int64 {
        guard let clock else { throw ProviderHostError.notRunning }
        return clock.advance(seconds)
    }

    /// The provider's current UTC second (wall clock plus offset).
    public func now() throws -> Int64 {
        guard let clock else { throw ProviderHostError.notRunning }
        return clock.now
    }

    public func overview() async throws -> ProviderOverview {
        guard let provider else { throw ProviderHostError.notRunning }
        return try await provider.overview()
    }
}

/// The listener ports as they bind, or why they did not.
final class BoundPorts: Sendable {
    private struct State {
        var listen: Int?
        var control: Int?
        var failure: String?
    }
    private let state = Mutex(State())

    func set(listen: Int) { state.withLock { $0.listen = listen } }
    func set(control: Int) { state.withLock { $0.control = control } }
    func fail(_ reason: String) { state.withLock { if $0.failure == nil { $0.failure = reason } } }
    var failure: String? { state.withLock { $0.failure } }

    func ready(needsControl: Bool) -> (listen: Int, control: Int?)? {
        state.withLock { s in
            guard let l = s.listen, !needsControl || s.control != nil else { return nil }
            return (l, s.control)
        }
    }
}
