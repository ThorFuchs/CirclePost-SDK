import Foundation
import SQLiteSwift
import Synchronization

/// Metadata about one answered request, for a monitor: which Circle, which
/// operation, which member, the outcome and sizes. Never a payload, a key, a
/// signature or a body.
public struct ProviderEvent: Sendable, Hashable {
    public var time: Int64
    public var method: String
    public var operation: String?
    public var circleID: String?
    public var memberID: String?
    public var status: Int
    public var problemCode: String?
    public var sequence: Int64?
    public var payloadBytes: Int?
    public var circleState: String?
    /// The client FormationID of a formation route (provision, activation,
    /// formation-abort); `circleID` is then the Provider-assigned CircleID it
    /// resolved to, if any.
    public var formationID: String?

    public init(time: Int64, method: String, operation: String? = nil, circleID: String? = nil, memberID: String? = nil,
                status: Int, problemCode: String? = nil, sequence: Int64? = nil, payloadBytes: Int? = nil,
                circleState: String? = nil, formationID: String? = nil) {
        self.time = time
        self.method = method
        self.operation = operation
        self.circleID = circleID
        self.memberID = memberID
        self.status = status
        self.problemCode = problemCode
        self.sequence = sequence
        self.payloadBytes = payloadBytes
        self.circleState = circleState
        self.formationID = formationID
    }
}

/// The local CDA development provider: answers raw HTTP requests from one
/// SQLite database in `directory`. Every request runs in one write
/// transaction, so requests are serialized as in the single-threaded Node
/// provider. Local development only: no conformance claim.
public actor CircleProvider {
    public nonisolated let capabilities: Capabilities
    public nonisolated let directory: String
    public nonisolated let events: AsyncStream<ProviderEvent>
    private let eventSink: AsyncStream<ProviderEvent>.Continuation
    private let clock: @Sendable () -> Int64
    private let keys = ValidatedKeys()
    /// The CircleID source; a CSPRNG, replaced only by tests.
    var generateCircleID: @Sendable () -> String = Engine.randomCircleID
    var database: SQLiteDatabase?

    /// - Parameters:
    ///   - clock: The current UTC second (the control listener adds a
    ///     forward-only test offset).
    public init(capabilities: Capabilities, directory: String,
                clock: @escaping @Sendable () -> Int64 = { Int64(Date().timeIntervalSince1970) }) async throws {
        self.capabilities = capabilities
        self.directory = directory
        self.clock = clock
        (events, eventSink) = AsyncStream.makeStream(of: ProviderEvent.self, bufferingPolicy: .bufferingNewest(4096))
        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        database = try await Self.open(directory)
    }

    /// Opens or creates the store. A store of another schema version (such
    /// as a draft.20 store) is refused with `StoreError`, never migrated.
    private static func open(_ directory: String) async throws -> SQLiteDatabase {
        let path = (directory as NSString).appendingPathComponent(Store.fileName)
        do {
            return try await SQLiteDatabase.open(SQLiteConfiguration(path: path), migrations: Store.migrations)
        } catch {
            let reason = error.underlying?.reason ?? error.reason ?? String(describing: error)
            throw StoreError(description: "cannot open the provider store \(path) (schema version \(Store.schemaVersion), "
                + "edition \(Capabilities.edition)): \(reason). Start with a fresh --dir.")
        }
    }

    public nonisolated var now: Int64 { clock() }

    /// A CDA problem answer for the edge (`code` without the `cda.` prefix).
    public nonisolated func problem(status: Int, code: String) -> ProviderResponse {
        .problem(Denial(status, code))
    }

    /// Closes the database and opens it again, like a provider process
    /// restart: nothing in memory survives.
    public func restart() async throws {
        await database?.close()
        database = nil
        database = try await Self.open(directory)
    }

    public func close() async {
        await database?.close()
        database = nil
        eventSink.finish()
    }

    public func handle(_ request: ProviderRequest) async -> ProviderResponse {
        let now = clock()
        var event = ProviderEvent(time: now, method: request.method, status: 0)
        let response = await answer(request, event: &event)
        event.status = response.status
        event.problemCode = response.problemCode
        eventSink.yield(event)
        return response
    }

    private enum Outcome: Sendable {
        case answered(ProviderResponse, EventNote)
        case fault(String)
    }

    private func answer(_ request: ProviderRequest, event: inout ProviderEvent) async -> ProviderResponse {
        let route: Route
        do { route = try Routing.classify(method: request.method, target: request.target) }
        catch { return .problem(error) }
        event.operation = route.kind.rawValue
        if route.kind == .discovery { return .json(200, capabilities.discoveryBody) }
        if route.kind == .pushRegister || route.kind == .pushUnregister { return .problem(.notFound) }
        if route.kind.isFormation { event.formationID = route.formationID } else { event.circleID = route.circleID }
        guard let database else { return .problem(.unavailable) }
        let offer = capabilities.offer, keys = self.keys, clock = self.clock, generate = generateCircleID
        let outcome: Outcome
        do {
            outcome = try await database.writeOrRollback { (t: SQLiteTransaction) throws(SQLiteError) -> SQLiteTransactionOutcome<Outcome> in
                var engine = Engine(tx: Tx(t: t), offer: offer, now: clock(), keys: keys, generateCircleID: generate)
                do {
                    let response = try engine.run(request, route: route)
                    return .commit(.answered(response, engine.note))
                } catch let denial as Denial {
                    // Denials keep what the request already did (an expired
                    // formation, a consumed nonce), as in the Node provider.
                    return .commit(.answered(.problem(denial), engine.note))
                } catch let error as SQLiteError {
                    throw error
                } catch {
                    return .rollback(.fault(String(describing: error)))
                }
            }
        } catch {
            outcome = .fault(String(describing: error))
        }
        switch outcome {
        case .answered(let response, let note):
            if let circleID = note.circleID { event.circleID = circleID }
            event.memberID = note.memberID
            event.sequence = note.sequence
            event.payloadBytes = note.payloadBytes
            event.circleState = note.circleState
            return response
        case .fault(let reason):
            FileHandle.standardError.write(Data("circle-provider fault: \(reason)\n".utf8))
            return .problem(.unavailable)
        }
    }
}

extension CircleProvider {
    /// Private maintenance, not reachable over HTTP: retires a terminal
    /// Circle once all its windows have ended, deleting its rows and its
    /// namespace record (no tombstone). See `RetirementOutcome`.
    public func retire(circleID: String) async throws -> RetirementOutcome {
        guard let database else { throw ProviderFault("the provider is closed") }
        let offer = capabilities.offer, keys = self.keys, clock = self.clock
        return try await database.writeOrRollback { (t: SQLiteTransaction) throws(SQLiteError) -> SQLiteTransactionOutcome<Result<RetirementOutcome, ProviderFault>> in
            var engine = Engine(tx: Tx(t: t), offer: offer, now: clock(), keys: keys)
            do {
                return .commit(.success(try engine.retire(circleID)))
            } catch let error as SQLiteError {
                throw error
            } catch {
                return .rollback(.failure(ProviderFault(String(describing: error))))
            }
        }.get()
    }

    /// Replaces the CircleID source (tests only).
    func useCircleIDGenerator(_ generate: @escaping @Sendable () -> String) {
        generateCircleID = generate
    }
}

/// The provider store cannot be used, for example because it was written
/// for an earlier edition. The provider uses fresh stores only.
public struct StoreError: Error, CustomStringConvertible, Sendable {
    public var description: String
}

/// The provider's clock: this host's wall clock plus a forward-only test
/// offset that only the loopback control listener moves.
public final class ProviderClock: Sendable {
    private let offset = Mutex<Int64>(0)

    public init() {}

    public var now: Int64 { Int64(Date().timeIntervalSince1970) + offset.withLock { $0 } }

    /// Moves the clock forward by `seconds` and returns the new offset.
    @discardableResult
    public func advance(_ seconds: Int64) -> Int64 {
        offset.withLock { $0 += max(0, seconds); return $0 }
    }
}
