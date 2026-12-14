// An in-memory carrier for tests: every envelope a device emits goes to every
// other device, as a nearby mesh would deliver it. Odd devices keep their
// records and messages in the SQLite store, even ones in the JSON archive, so
// both ChatStores run in the same formations and chats; odd devices keep
// their keys in files, as on Linux.
import CircleChatKit
import CircleChatSQLite
import CircleMLS
import CircleSDK
import Foundation
import XCTest

final class ChatMesh: @unchecked Sendable {
    let devices: [ChatDevice]
    private let lock = NSLock()
    private var queue: [(from: Int, envelope: Data)] = []
    private(set) var delivered = 0
    private(set) var notForThisDevice = 0
    private(set) var deferred = 0
    /// Code-pairing events by device, in delivery order.
    private(set) var codeEvents: [(device: Int, event: CodeEvent)] = []

    init(count: Int, directory: URL, makeClient: @escaping @Sendable (String) throws -> CirclePostClient = { _ in throw URLError(.notConnectedToInternet) },
         clock: @escaping @Sendable () -> UInt64 = { UInt64(Date().timeIntervalSince1970) }) async throws {
        var devices: [ChatDevice] = []
        for i in 0..<count {
            let dir = directory.appendingPathComponent("device\(i)")
            if i % 2 == 1 {
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                let store = try await SQLiteChatStore.open(path: dir.appendingPathComponent("chat.sqlite").path)
                devices.append(try ChatDevice(directory: dir, keys: try FileAuthorizationKeyStore(directory: dir.appendingPathComponent("keys")),
                                              store: store, makeClient: makeClient, clock: clock))
            } else {
                devices.append(try ChatDevice(directory: dir, keys: InMemoryAuthorizationKeyStore(), makeClient: makeClient, clock: clock))
            }
        }
        self.devices = devices
        for (i, device) in devices.enumerated() {
            await device.hub.connect { [weak self] envelopes in
                self?.lock.withLock { self?.queue += envelopes.map { (i, $0) } }
            }
        }
    }

    /// Delivers until no device emits anything more.
    func pump(maxRounds: Int = 1000) async throws {
        for _ in 0..<maxRounds {
            guard let next = lock.withLock({ queue.isEmpty ? nil : queue.removeFirst() }) else { return }
            for (i, device) in devices.enumerated() where i != next.from {
                switch await device.hub.receive(next.envelope) {
                case .accepted, .duplicate: delivered += 1
                case .notForThisDevice: notForThisDevice += 1
                case .deferred: deferred += 1
                case let .code(event): codeEvents.append((i, event))
                case let other: XCTFail("device \(i): \(other)")
                }
            }
        }
        XCTFail("the mesh did not settle")
    }

    /// Creator (device 0) forms a Circle with everyone else, pairing one
    /// person after another over directly shown QR texts.
    func form(labels: [String], origin: String) async throws -> [CircleRecord] {
        precondition(labels.count == devices.count)
        let creator = devices[0]
        let created = try await creator.createCircle(ownLabel: labels[0], otherLabels: Array(labels.dropFirst()), deliveryOrigin: origin)
        var records = [created]
        let slots = try await creator.status(created.formationID).slots.filter { !$0.own }
        // Slots are not in label order: device i pairs the slot labelled labels[i].
        for (i, label) in labels.enumerated().dropFirst() {
            let slot = try XCTUnwrap(slots.first { $0.displayLabel == label })
            let invitee = devices[i]
            let q1 = try await creator.hub.pairingQR(formationID: created.formationID, slotID: slot.slotId)
            let (record, q2) = try await invitee.scanInvitation(q1)
            try await creator.hub.scanResponse(formationID: created.formationID, qrText: q2)
            try await pump()
            let value1 = try await invitee.status(record.formationID).stage
            XCTAssertEqual(value1, .awaitingConsent)
            try await invitee.hub.consent(formationID: record.formationID)
            try await pump()
            let value2 = try await invitee.status(record.formationID).stage
            XCTAssertEqual(value2, .bound)
            records.append(record)
        }
        let value3 = try await creator.status(created.formationID).stage
        XCTAssertEqual(value3, .allBound)
        try await creator.hub.finalize(formationID: created.formationID)
        try await pump()
        return records
    }
}
