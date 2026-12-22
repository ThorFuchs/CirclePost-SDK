// S13: the demo chat's device layer end to end against the local provider:
// three ChatDevices form over the in-memory nearby mesh, activate over HTTP,
// chat with the archive as the only plaintext store, and one Leave closes the
// Circle for everyone.
import CircleChatKit
import CircleChatSQLite
import CirclePost
import Foundation
import XCTest

final class ChatInteropTests: XCTestCase {
    func testThreeChatDevicesFormActivateChatAndClose() async throws {
        let harness = try Harness.fromEnvironment()
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let clock = harness.clock
        let transport = harness.transport
        let mesh = try await ChatMesh(
            count: 3, directory: dir,
            makeClient: { origin in CirclePostClient(origin: try DeliveryOrigin(origin), transport: transport, clock: { Int64(clock.now) }) },
            clock: { clock.now })
        let records = try await mesh.form(labels: ["Anna", "Ben", "Cleo"], origin: harness.origin)
        let fid = records[0].formationID

        // Activation: every device runs its provider requests until the
        // core reports the Circle locally active.
        let outcomes = try await withThrowingTaskGroup(of: ActivationProgress.self) { group in
            for device in mesh.devices {
                group.addTask { try await device.activateUntilSettled(fid) }
            }
            return try await group.reduce(into: []) { $0.append($1) }
        }
        XCTAssertEqual(outcomes, [.activated, .activated, .activated])
        // Every record carries the same Provider-assigned CircleID now (E04).
        var circleIDs: Set<String?> = []
        for device in mesh.devices {
            let all = try await device.records()
            XCTAssertEqual(all.first?.activated, true)
            circleIDs.insert(all.first?.circleID)
            let forming = try await device.formingIDs()
            XCTAssertEqual(forming, [])
        }

        XCTAssertEqual(circleIDs.count, 1)
        let circleID = try XCTUnwrap(circleIDs.first ?? nil)
        XCTAssertNotEqual(circleID, fid)

        let anna = try await mesh.devices[0].chat(fid)
        let ben = try await mesh.devices[1].chat(fid)
        let cleo = try await mesh.devices[2].chat(fid)
        try await anna.send("Hallo zusammen")
        try await ben.refresh()
        try await cleo.send("Hi Anna")
        for chat in [anna, ben, cleo] { try await chat.refresh() }

        // The same two lines in the same log order everywhere; own lines are
        // stored with their sequence once the own echo came back.
        let lines = try await [anna, ben, cleo].asyncMap { chat in
            try await chat.messages().sorted { ($0.sequence ?? .max) < ($1.sequence ?? .max) }
        }
        for (i, messages) in lines.enumerated() {
            XCTAssertEqual(messages.map(\.text), ["Hallo zusammen", "Hi Anna"], "device \(i)")
            XCTAssertEqual(messages.map(\.delivery), [.stored, .stored])
            XCTAssertEqual(messages.map(\.sequence), lines[0].map(\.sequence))
            XCTAssertEqual(messages.map(\.own), [i == 0, i == 2])
        }
        let benRecords = try await mesh.devices[1].records()
        let benRecord = try XCTUnwrap(benRecords.first)
        XCTAssertEqual(lines[1].map { benRecord.labels[$0.sender ?? ""] }, ["Anna", "Cleo"])

        // Leave by Cleo closes the Circle; the others see it on refresh and
        // can no longer send. The archive keeps the conversation.
        guard case .left = try await cleo.leave() else { return XCTFail("leave") }
        let state = try await anna.refresh()
        XCTAssertTrue(state.closed)
        do {
            try await anna.send("Noch da?")
            XCTFail("send after closure")
        } catch let CircleSessionError.closed(finalHead) {
            XCTAssertNotNil(finalHead)
        }
        // Nothing was prepared for it, and the chat says so (CP-MLS-001 §9).
        let refused = try await anna.messages().first { $0.text == "Noch da?" }
        XCTAssertEqual(refused?.delivery, .notSent)
        XCTAssertFalse(state.historyIncomplete)
        let reopened = try ChatArchive(directory: dir.appendingPathComponent("device0/chat"))
        XCTAssertEqual(reopened.messages(circleID: circleID).filter { $0.delivery == .stored }.map(\.text), ["Hallo zusammen", "Hi Anna"])
        // Ben's records and messages are in the SQLite store (ChatMesh): read
        // them through a second, read-only use of the same file.
        let benStore = try await SQLiteChatStore.open(path: dir.appendingPathComponent("device1/chat.sqlite").path)
        let benLines = try await benStore.messages(circleID: circleID)
        XCTAssertEqual(benLines.filter { $0.delivery == .stored }.map(\.text), ["Hallo zusammen", "Hi Anna"])
        await benStore.close()
    }
}

extension Array {
    func asyncMap<T>(_ transform: (Element) async throws -> T) async rethrows -> [T] {
        var out: [T] = []
        for element in self { out.append(try await transform(element)) }
        return out
    }
}
