import CircleProvider
import Foundation
import Testing
@testable import CircleMonitorKit
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

func event(_ operation: String?, circle: String? = "C", member: String? = nil, status: Int,
           time: Int64 = 100, bytes: Int? = nil) -> ProviderEvent {
    ProviderEvent(time: time, method: "POST", operation: operation, circleID: circle, memberID: member,
                  status: status, problemCode: status >= 400 ? "cda.x" : nil, sequence: nil,
                  payloadBytes: bytes, circleState: nil)
}

@Suite struct ActivityLogTests {
    @Test func countsPerCircleAndMember() {
        var log = ActivityLog(capacity: 10)
        log.record(event("discovery", circle: nil, status: 200))
        log.record(event("append", member: "a", status: 201, time: 101, bytes: 40))
        log.record(event("append", member: "a", status: 200, time: 102, bytes: 40))  // an exact retry
        log.record(event("append", member: "b", status: 409, time: 103))
        log.record(event("fetch", member: "b", status: 200, time: 104))
        #expect(log.totalRequests == 5 && log.deniedRequests == 1)
        #expect(log.statusCounts == [200: 3, 201: 1, 409: 1])
        let c = try! #require(log.circles["C"])
        #expect(c.requests == 4 && c.denied == 1 && c.appends == 1 && c.appendedBytes == 40 && c.lastActivity == 104)
        #expect(c.members["a"] == MemberActivity(requests: 2, denied: 0, appends: 1, lastActivity: 102, lastOperation: "append"))
        #expect(c.members["b"] == MemberActivity(requests: 2, denied: 1, appends: 0, lastActivity: 104, lastOperation: "fetch"))
        #expect(log.entries(circleID: "C").map(\.event.time) == [104, 103, 102, 101])
        #expect(log.entries().count == 5)
    }

    @Test func keepsTheNewestEntriesButCountsEverything() {
        var log = ActivityLog(capacity: 3)
        for t in 1...5 { log.record(event("head", status: 200, time: Int64(t))) }
        #expect(log.entries.map(\.event.time) == [3, 4, 5])
        #expect(log.entries.map(\.id) == [3, 4, 5])
        #expect(log.totalRequests == 5 && log.circles["C"]?.requests == 5)
        log.clear()
        #expect(log.entries.isEmpty && log.totalRequests == 0 && log.circles.isEmpty)
        log.record(event("head", status: 200))
        #expect(log.entries.map(\.id) == [6])
    }
}

@Suite struct LabelTests {
    @Test func texts() {
        #expect(Labels.operation("rotation-register") == "Schlüsselrotation")
        #expect(Labels.operation(nil) == "—")
        #expect(Labels.circleState("closed") == "Geschlossen")
        #expect(Labels.problem("cda.head_changed") == "head_changed")
        #expect(Labels.shortID("ABCDEFGHIJKLMNOPQRSTUw") == "ABCDEFGH…")
        #expect(Labels.bytes(512) == "512 B" && Labels.bytes(2048) == "2.0 KiB")
        #expect(Labels.offset(0) == "keiner" && Labels.offset(90_061) == "+1 d 1 h 1 min 1 s")
        let utc = TimeZone(identifier: "UTC")!
        let noon = Date(timeIntervalSince1970: 1_796_947_200 + 43_200)
        #expect(Labels.time(1_796_947_200 + 43_200 + 5, now: noon, timeZone: utc) == "12:00:05")
        #expect(Labels.time(0, now: noon, timeZone: utc) == "01.01.1970 00:00:00")
    }

    @Test func theBundledFixtureIsTheSDKFixture() throws {
        let sdk = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../Tests/CircleSDKTests/Fixtures/capabilities-core.json").standardized
        #expect(try ProviderHost.bundledCapabilities() == [UInt8](try Data(contentsOf: sdk)))
    }
}

@Suite(.serialized) struct MonitorModelTests {
    func request(_ method: String, _ url: String, body: String? = nil) async throws -> (Int, Data) {
        var r = URLRequest(url: URL(string: url)!)
        r.httpMethod = method
        if let body {
            r.httpBody = Data(body.utf8)
            r.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let (data, response) = try await URLSession.shared.data(for: r)
        return ((response as! HTTPURLResponse).statusCode, data)
    }

    @MainActor @Test func startsServesRecordsAndStops() async throws {
        var settings = MonitorSettings()
        settings.port = 0
        settings.controlEnabled = true
        settings.controlPort = 0
        let model = MonitorModel(settings: settings)
        await model.start()
        let session = try #require(model.phase.session, "\(model.phase)")
        #expect(model.overview?.circles == [])

        var (status, body) = try await request("GET", session.listen + "/v1/capabilities")
        #expect(status == 200)
        #expect(String(decoding: body, as: UTF8.self).contains("\"protocol\":\"CDA\""))
        let circleID = "AAAAAAAAAAAAAAAAAAAAAA"
        (status, _) = try await request("GET", session.listen + "/v1/circles/\(circleID)/head")
        #expect(status == 401)

        // The test control listener moves the same provider clock.
        let control = try #require(session.control)
        (status, body) = try await request("POST", control + "/clock", body: "{\"advanceSeconds\":3600}")
        #expect(status == 200 && String(decoding: body, as: UTF8.self).contains("\"offset\":3600"))
        await model.advanceClock(by: 60)
        #expect(model.clockOffset == 3660)

        for _ in 0..<200 where model.log.totalRequests < 2 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(model.log.totalRequests == 2 && model.log.deniedRequests == 1)
        let entries = model.log.entries()
        #expect(entries.map(\.event.operation) == ["head", "discovery"])
        #expect(entries[0].event.problemCode == "cda.authentication_failed")  // an unknown Circle
        #expect(model.log.circles[circleID]?.denied == 1)

        await model.restartStore()
        #expect(model.lastError == nil)
        await model.stop()
        #expect(model.phase == .stopped)
        await #expect(throws: (any Error).self) { try await request("GET", session.listen + "/v1/capabilities") }

        // A second start works and starts with an empty log.
        await model.start()
        #expect(model.phase.isRunning && model.log.totalRequests == 0)
        await model.stop()
    }

    @MainActor @Test func aTakenPortFailsTheStart() async throws {
        var settings = MonitorSettings()
        settings.port = 0
        let first = MonitorModel(settings: settings)
        await first.start()
        let session = try #require(first.phase.session)
        settings.port = Int(URL(string: session.listen)!.port!)
        let second = MonitorModel(settings: settings)
        await second.start()
        guard case .failed = second.phase else {
            Issue.record("expected a failed start, got \(second.phase)")
            return
        }
        await first.stop()
    }
}
