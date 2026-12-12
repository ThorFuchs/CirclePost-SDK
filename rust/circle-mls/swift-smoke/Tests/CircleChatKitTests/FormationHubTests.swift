import CircleChatKit
import CircleMLS
import Foundation
import XCTest

final class FormationHubTests: XCTestCase {
    func testThreeDevicesFormOverTheMeshWithRealTime() async throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let mesh = try await ChatMesh(count: 3, directory: dir)
        let records = try await mesh.form(labels: ["Anna", "Ben", "Cleo"], origin: "https://provider.circle.test")

        // Every device reached readiness for the same attempt, with the
        // same roster labels, and announces the same rendezvous tag.
        XCTAssertEqual(Set(records.map(\.formationID)).count, 1)
        // No provider has answered yet: no CircleID anywhere (draft.22, E04).
        XCTAssertEqual(records.map(\.circleID), [nil, nil, nil])
        for (device, record) in zip(mesh.devices, records) {
            let status = try await device.status(record.formationID)
            XCTAssertEqual(status.stage, .readinessComplete)
            XCTAssertEqual(status.readinessCount, 3)
            let all = try await device.records()
            let saved = try XCTUnwrap(all.first)
            XCTAssertEqual(Set(saved.labels.values), ["Anna", "Ben", "Cleo"])
            XCTAssertEqual(saved.ownLabel, ["Anna", "Ben", "Cleo"][records.firstIndex(of: record)!])
            XCTAssertEqual(saved.deliveryOrigin, "https://provider.circle.test")
            XCTAssertFalse(saved.activated)
            let value1 = try await device.formingIDs()
            XCTAssertEqual(value1, [record.formationID])
        }
        XCTAssertGreaterThan(mesh.notForThisDevice, 0, "broadcast reaches devices without the key")

        // Re-presented envelopes are duplicates: nothing changes.
        for (device, record) in zip(mesh.devices, records) {
            await device.hub.retransmit(formationIDs: [record.formationID])
        }
        try await mesh.pump()
        for (device, record) in zip(mesh.devices, records) {
            let value2 = try await device.status(record.formationID).stage
            XCTAssertEqual(value2, .readinessComplete)
        }
    }

    func testAnEnvelopeForNoDeviceAndGarbageChangeNothing() async throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let mesh = try await ChatMesh(count: 1, directory: dir)
        let disposition = await mesh.devices[0].hub.receive(Data("{}".utf8))
        guard case .rejected = disposition else { return XCTFail("\(disposition)") }
        let value3 = await mesh.devices[0].hub.deferredCount
        XCTAssertEqual(value3, 0)
    }

    func testCancellingBeforeBindingStopsLocally() async throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let mesh = try await ChatMesh(count: 2, directory: dir)
        let created = try await mesh.devices[0].createCircle(ownLabel: "Anna", otherLabels: ["Ben"], deliveryOrigin: "https://provider.circle.test")
        let slots = try await mesh.devices[0].status(created.formationID).slots
        let slot = try XCTUnwrap(slots.first { !$0.own })
        let q1 = try await mesh.devices[0].hub.pairingQR(formationID: created.formationID, slotID: slot.slotId)
        let (record, _) = try await mesh.devices[1].scanInvitation(q1)
        try await mesh.devices[1].stop(record.formationID)
        let value4 = try await mesh.devices[1].status(record.formationID).stopped
        XCTAssertNotNil(value4)
        let value5 = try await mesh.devices[1].records().first?.stopped
        XCTAssertNotNil(value5)
        let value6 = try await mesh.devices[1].formingIDs()
        XCTAssertEqual(value6, [])
    }
}
