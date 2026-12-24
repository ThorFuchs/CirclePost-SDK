// The code of the guides in docs/guides, against a local Delivery Service.
// docs/build.sh compares every part between "guide:" lines with its page.
import CircleChatKit
import CirclePost
import Foundation
import XCTest

final class GuideTests: XCTestCase {
    func testFirstCircle() async throws {
        let harness = try Harness.fromEnvironment()
        let directory = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let server = harness.origin, transport = harness.transport
        let makeClient: @Sendable (String) throws -> CirclePostClient = { CirclePostClient(origin: try DeliveryOrigin($0), transport: transport) }
        let mesh = try await ChatMesh(count: 2, directory: directory, makeClient: makeClient)
        let anna = mesh.devices[0], eva = mesh.devices[1]
        do {
            let keys = InMemoryAuthorizationKeyStore(), directory = directory.appendingPathComponent("open")
            // guide: open
            let device = try ChatDevice(directory: directory, keys: keys, makeClient: { origin in
                CirclePostClient(origin: try DeliveryOrigin(origin), transport: transport)
            })
            // guide: end
            let records = try await device.records()
            XCTAssertEqual(records.count, 0)
        }

        // guide: create
        let circle = try await anna.createCircle(ownLabel: "Anna", otherLabels: ["Eva"], deliveryOrigin: server)
        let slot = try await anna.status(circle.formationID).slots.first { !$0.own }!
        let invitation = try await anna.hub.pairingQR(formationID: circle.formationID, slotID: slot.slotId)
        // guide: end

        // guide: join
        let (joined, answer) = try await eva.scanInvitation(invitation)
        // guide: end

        // guide: answer
        try await anna.hub.scanResponse(formationID: circle.formationID, qrText: answer)
        // guide: end
        try await mesh.pump()

        // guide: consent
        if try await eva.status(joined.formationID).stage == .awaitingConsent {
            try await eva.hub.consent(formationID: joined.formationID)
        }
        // guide: end
        try await mesh.pump()

        // guide: finalize
        if try await anna.status(circle.formationID).stage == .allBound {
            try await anna.hub.finalize(formationID: circle.formationID)
        }
        // guide: end
        try await mesh.pump()

        async let evaActivation = eva.activateUntilSettled(joined.formationID)
        // guide: activate
        let progress = try await anna.activateUntilSettled(circle.formationID)
        guard progress == .activated else { throw ChatDeviceError.unknownFormation(circle.formationID) }
        // guide: end
        let evaProgress = try await evaActivation
        XCTAssertEqual(evaProgress, .activated)

        let evaMember = try await eva.chat(joined.formationID).member
        // guide: member
        let member = try await anna.chat(circle.formationID).member
        try await member.recover()
        let session = try member.session()
        // guide: end

        // guide: send
        switch try await session.send(Data("Hello Eva".utf8), intentRef: "message-1") {
        case let .accepted(_, sequence): print("stored as number \(sequence)")
        case .notAccepted: print("somebody else was faster: send it again")
        case .pending: print("no answer yet: call resumePending() later")
        }
        // guide: end
        guard case .accepted = try session.intentState("message-1") else { return XCTFail("not accepted") }

        var received: [String] = []
        func store(_ text: String) { received.append(text) }
        do {
            let session = try evaMember.session()
            // guide: pull
            _ = try await session.pull()
            for event in try session.events() {
                if event.kind == .application, let text = event.plaintext {
                    store(String(decoding: text, as: UTF8.self))
                }
                try session.acknowledge(through: event.sequence)
            }
            // guide: end
            XCTAssertEqual(received, ["Hello Eva"])
            XCTAssertEqual(try session.events().count, 0)
        }

        // guide: state
        switch try session.intentState("message-1") {
        case .accepted: print("stored on the server")
        case .notSent, .notAccepted: print("not sent: the person may send it again")
        case .unresolved: print("being sent: nobody knows yet")
        }
        // guide: end

        // guide: resume
        if let outcome = try await session.resumePending() {
            print("the open message is settled: \(outcome)")
        }
        // guide: end

        // guide: rotate
        let renewed = try await member.rotateKey()
        // guide: end
        guard case .accepted = try await renewed.send(Data("with a new key".utf8)) else { return XCTFail("not accepted") }

        // guide: leave
        switch try await member.leave() {
        case let .left(receipt): print("closed at number \(receipt.finalHead)")
        case .pending: print("no answer yet: call leave() again")
        }
        // guide: end
        _ = try await evaMember.session().pull()
        XCTAssertEqual(try evaMember.engine.status(circleId: evaMember.circleID.text).phase, .closed)

        // guide: erase
        try member.erase()
        // guide: end
        XCTAssertThrowsError(try member.session())
    }
}
