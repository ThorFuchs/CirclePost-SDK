import CircleChatKit
import CirclePost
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

    /// The scan does not know the origin yet, so activation must not use the
    /// record as the scan left it.
    func testAnInvitedDeviceActivatesWithoutAskingForTheStatusFirst() async throws {
        struct Asked: Error, Equatable { let origin: String }
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let mesh = try await ChatMesh(count: 2, directory: dir, makeClient: { throw Asked(origin: $0) })
        let (creator, invitee) = (mesh.devices[0], mesh.devices[1])
        let created = try await creator.createCircle(ownLabel: "Anna", otherLabels: ["Ben"], deliveryOrigin: "https://provider.circle.test")
        let id = created.formationID
        let slots = try await creator.hub.status(formationID: id).slots
        let slot = try XCTUnwrap(slots.first { !$0.own })
        let q1 = try await creator.hub.pairingQR(formationID: id, slotID: slot.slotId)
        let (_, q2) = try await invitee.scanInvitation(q1)
        try await creator.hub.scanResponse(formationID: id, qrText: q2)
        try await mesh.pump()
        try await invitee.hub.consent(formationID: id)
        try await mesh.pump()
        try await creator.hub.finalize(formationID: id)
        try await mesh.pump()
        do {
            _ = try await invitee.activate(id)
            XCTFail("the client throws")
        } catch let error as Asked {
            XCTAssertEqual(error, Asked(origin: "https://provider.circle.test"))
        }
    }

    /// The server was out of reach until the attempts of one run were used up.
    func testALaterRunAsksTheServerAgain() async throws {
        final class Unreachable: CirclePostTransport, @unchecked Sendable {
            private let lock = NSLock()
            private var sent = 0
            var requests: Int { lock.withLock { sent } }
            func send(_ request: SignedRequest, responseLimit: Int) async throws -> HTTPResponse {
                lock.withLock { sent += 1 }
                throw URLError(.cannotConnectToHost)
            }
        }
        final class Clock: @unchecked Sendable {
            private let lock = NSLock()
            private var time = UInt64(Date().timeIntervalSince1970) - 6000
            /// Every look is ten seconds later, so the core's waits are over at once.
            func now() -> UInt64 { lock.withLock { time += 10; return time } }
            func advance(_ seconds: UInt64) { lock.withLock { time += seconds } }
        }
        struct Enough: Error {}
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let (server, clock) = (Unreachable(), Clock())
        let mesh = try await ChatMesh(count: 2, directory: dir, makeClient: {
            CirclePostClient(origin: try DeliveryOrigin($0), transport: server)
        }, clock: { clock.now() })
        let id = try await mesh.form(labels: ["Anna", "Ben"], origin: "https://provider.circle.test")[0].formationID
        for _ in 0..<40 {
            _ = try await mesh.devices[1].activate(id, maxWait: 0)
            clock.advance(60)
        }
        let before = server.requests
        XCTAssertEqual(before, 12)
        do {
            _ = try await mesh.devices[1].activateUntilSettled(id, sleep: { _ in throw Enough() })
            XCTFail("the server never answers")
        } catch is Enough {}
        XCTAssertGreaterThan(server.requests, before)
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

    /// CP-PC-001 over the mesh (SDK-D20): the creator shows a code, the
    /// invitee types it before the announce arrives, the four code messages
    /// run over the same carrier as the envelopes, both screens show the same
    /// sas, and the code-bound Circle reaches readiness.
    func testTwoDevicesFormByCodeOverTheMesh() async throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let mesh = try await ChatMesh(count: 2, directory: dir)
        let (creator, invitee) = (mesh.devices[0], mesh.devices[1])
        let created = try await creator.createCircle(ownLabel: "Anna", otherLabels: ["Ben"], deliveryOrigin: "https://provider.circle.test")
        let slots = try await creator.status(created.formationID).slots
        let slot = try XCTUnwrap(slots.first { !$0.own })
        let offer = try await creator.hub.offerCode(formationID: created.formationID, slotID: slot.slotId)
        XCTAssertEqual(Rendezvous.tag(nameplate: offer.nameplate), Rendezvous.tag(nameplate: String(offer.code.prefix(3))))

        let startedAtOnce = try await invitee.enterCode(offer.code.lowercased())
        XCTAssertFalse(startedAtOnce, "the announce is still on the carrier")
        try await mesh.pump()

        let events = mesh.codeEvents
        XCTAssertEqual(events.count, 4, "\(events)")
        guard case .started = events[0].event, events[0].device == 1,
              case .answered(slot.slotId) = events[1].event, events[1].device == 0,
              case let .joined(formationID, inviteeSAS) = events[2].event, events[2].device == 1,
              case let .verified(slot.slotId, creatorSAS) = events[3].event, events[3].device == 0
        else { return XCTFail("\(events)") }
        XCTAssertEqual(inviteeSAS, creatorSAS)
        XCTAssertEqual(creatorSAS.count, 4)
        XCTAssertEqual(formationID, created.formationID)

        let record = try await invitee.codeJoined(formationID)
        XCTAssertFalse(record.creator)
        try await creator.hub.confirmCode(slotID: slot.slotId)
        try await mesh.pump()
        let waiting = try await invitee.status(formationID).stage
        XCTAssertEqual(waiting, .awaitingConsent)
        try await invitee.hub.consent(formationID: formationID)
        try await mesh.pump()
        let bound = try await creator.status(created.formationID).stage
        XCTAssertEqual(bound, .allBound)
        try await creator.hub.finalize(formationID: created.formationID)
        try await mesh.pump()
        for device in mesh.devices {
            let stage = try await device.status(created.formationID).stage
            XCTAssertEqual(stage, .readinessComplete)
        }
    }

    func testAWrongCodeIsSeenByTheInviteeAndNothingIsStored() async throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let mesh = try await ChatMesh(count: 2, directory: dir)
        let (creator, invitee) = (mesh.devices[0], mesh.devices[1])
        let created = try await creator.createCircle(ownLabel: "Anna", otherLabels: ["Ben"], deliveryOrigin: "https://provider.circle.test")
        let slots = try await creator.status(created.formationID).slots
        let slot = try XCTUnwrap(slots.first { !$0.own })
        let offer = try await creator.hub.offerCode(formationID: created.formationID, slotID: slot.slotId)
        try await mesh.pump()
        let last: Character = offer.code.hasSuffix("0") ? "1" : "0"
        let started = try await invitee.enterCode(String(offer.code.dropLast()) + String(last))
        XCTAssertTrue(started, "the announce was already remembered")
        try await mesh.pump()
        guard case .wrongCode(nil, nil) = mesh.codeEvents.last?.event else { return XCTFail("\(mesh.codeEvents)") }
        let records = try await invitee.records()
        XCTAssertEqual(records, [])
        await XCTAssertThrowsErrorAsync(try await creator.hub.confirmCode(slotID: slot.slotId))
    }

    /// Withdrawn runs (S16b-3): a cancelled entry sends nothing, a second typed
    /// code replaces the first, and showing Q1 ends the slot's code.
    func testCancelledAndReplacedCodesEndTheirRuns() async throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let mesh = try await ChatMesh(count: 2, directory: dir)
        let (creator, invitee) = (mesh.devices[0], mesh.devices[1])
        let created = try await creator.createCircle(ownLabel: "Anna", otherLabels: ["Ben"], deliveryOrigin: "https://provider.circle.test")
        let slots = try await creator.status(created.formationID).slots
        let slot = try XCTUnwrap(slots.first { !$0.own })

        // Cancelled before the announce arrives: the announce starts nothing.
        let first = try await creator.hub.offerCode(formationID: created.formationID, slotID: slot.slotId)
        try await invitee.enterCode(first.code)
        await invitee.cancelCodeEntry()
        try await mesh.pump()
        XCTAssertEqual(mesh.codeEvents.count, 0, "\(mesh.codeEvents)")

        // A malformed code leaves a waiting entry alone; a new code replaces it.
        try await invitee.enterCode(first.code)
        await XCTAssertThrowsErrorAsync(try await invitee.enterCode("nope"))
        let second = try await creator.hub.offerCode(formationID: created.formationID, slotID: slot.slotId)
        try await invitee.enterCode(second.code)
        try await mesh.pump()
        guard case let .verified(_, sas) = mesh.codeEvents.last?.event else { return XCTFail("\(mesh.codeEvents)") }
        XCTAssertEqual(sas.count, 4)

        // Showing Q1 instead ends the code run: it can no longer be confirmed.
        _ = try await creator.hub.pairingQR(formationID: created.formationID, slotID: slot.slotId)
        await XCTAssertThrowsErrorAsync(try await creator.hub.confirmCode(slotID: slot.slotId))
    }

    /// PC-5: after three failed runs no code is offered until the person continues.
    func testThreeRejectedRunsStopCodesUntilThePersonContinues() async throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let mesh = try await ChatMesh(count: 4, directory: dir)
        let creator = mesh.devices[0]
        let created = try await creator.createCircle(ownLabel: "Anna", otherLabels: ["Ben"], deliveryOrigin: "https://provider.circle.test")
        let slots = try await creator.status(created.formationID).slots
        let slot = try XCTUnwrap(slots.first { !$0.own })
        for run in 1 ... 3 {
            let offer = try await creator.hub.offerCode(formationID: created.formationID, slotID: slot.slotId)
            try await mesh.devices[run].enterCode(offer.code)
            try await mesh.pump()
            let failures = try await creator.hub.rejectCode(slotID: slot.slotId)
            XCTAssertEqual(failures, UInt32(run))
        }
        do {
            _ = try await creator.hub.offerCode(formationID: created.formationID, slotID: slot.slotId)
            XCTFail("a fourth code was offered")
        } catch {
            XCTAssertEqual(error as? CodePairingError, .stoppedAfterFailures)
        }
        try await creator.hub.continueCodePairing(formationID: created.formationID, slotID: slot.slotId)
        _ = try await creator.hub.offerCode(formationID: created.formationID, slotID: slot.slotId)
    }
}

private func XCTAssertThrowsErrorAsync<T>(_ expression: @autoclosure () async throws -> T, file: StaticString = #filePath, line: UInt = #line) async {
    do {
        _ = try await expression()
        XCTFail("no error", file: file, line: line)
    } catch {}
}
