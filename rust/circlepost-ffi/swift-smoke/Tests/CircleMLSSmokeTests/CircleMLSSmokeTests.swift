// Smoke test of the UniFFI Swift bindings: formation, framed log records and
// ordered receive across the FFI boundary. Local engine evidence only; the
// protocol behaviour itself is covered by the Rust tests in tests/facade.rs.
import CirclePost
import Foundation
import XCTest

private let origin = "https://delivery.example"
/// The client-chosen formation scope (MLS group_id, CP-MLS-001 §2).
private let formation = "v9ka8LHbOyB33Xld05-LcQ"
/// Stands in for the Provider-assigned CircleID (CP-FP-001 §6.1).
private let circle = "AAECAwQFBgcICQoLDA0ODw"

private func memberID(_ i: UInt8) -> String {
    Data(repeating: i, count: 16).base64URL
}

private func messageID(_ n: UInt32) -> String {
    var random = Data(count: 16)
    withUnsafeBytes(of: n.bigEndian) { random.replaceSubrange(0..<4, with: $0) }
    return "m1.1796040000.\(random.base64URL)"
}

private extension Data {
    var base64URL: String {
        base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }
}

final class CircleMLSSmokeTests: XCTestCase {
    /// Forms a two-member Circle under the FormationID and pins the
    /// Provider-assigned CircleID on both; returns (creator, joiner).
    private func form(_ a: CircleMls, _ b: CircleMls) throws -> [FormationResult] {
        let ka = try a.beginFormation(formationId: formation, memberId: memberID(1), origin: origin)
        let kb = try b.beginFormation(formationId: formation, memberId: memberID(2), origin: origin)
        let roster = [
            RosterEntry(memberId: memberID(1), signatureKey: ka),
            RosterEntry(memberId: memberID(2), signatureKey: kb),
        ]
        let now = UInt64(Date().timeIntervalSince1970)
        let kp = try b.createKeyPackage(formationId: formation, notBefore: now - 60, notAfter: now + 3600)
        let created = try a.createGroup(formationId: formation, roster: roster, keyPackages: [kp])
        let joined = try b.joinGroup(formationId: formation, roster: roster, welcome: XCTUnwrap(created.welcome))
        try a.pinCircleId(formationId: formation, circleId: circle)
        try b.pinCircleId(formationId: formation, circleId: circle)
        return [created, joined]
    }

    func testFormationAndMessageRoundTrip() throws {
        let a = try CircleMls.openInMemory()
        let b = try CircleMls.openInMemory()
        let results = try form(a, b)
        XCTAssertEqual(results.map(\.epoch), [1, 1])
        XCTAssertEqual(results[0].epochAuthenticator, results[1].epochAuthenticator)
        XCTAssertEqual(
            try a.readinessExporter(formationId: formation, context: Data("ctx".utf8)),
            try b.readinessExporter(formationId: formation, context: Data("ctx".utf8))
        )

        let record = try a.prepareApplication(
            circleId: circle, atHead: 0, messageId: messageID(1),
            plaintext: Data("hello".utf8), intentRef: "intent-1")
        XCTAssertEqual(record.kind, .application)
        XCTAssertEqual(Array(record.bytes.prefix(4)), [0, 1, 0, 2], "mls10 PrivateMessage")
        XCTAssertEqual(try a.pendingRecord(circleId: circle), record)

        let entry = LogEntry(sequence: 1, senderMemberId: memberID(1), messageId: record.messageId, payload: record.bytes)
        XCTAssertEqual(
            try a.receive(circleId: circle, entry: entry),
            .ownEcho(messageId: record.messageId, kind: .application, epoch: 1))
        XCTAssertEqual(
            try b.receive(circleId: circle, entry: entry),
            .application(senderMemberId: memberID(1), plaintext: Data("hello".utf8), notAcceptedMessageId: nil))

        let events = try b.events(circleId: circle)
        XCTAssertEqual(events.map(\.kind), [.application])
        try b.acknowledgeEvents(circleId: circle, throughSequence: 1)
        XCTAssertTrue(try b.events(circleId: circle).isEmpty)
        XCTAssertEqual(try b.status(circleId: circle).cursor, 1)
        XCTAssertNil(try a.status(circleId: circle).pending)
    }

    func testErrorsCrossTheBoundary() throws {
        let a = try CircleMls.openInMemory()
        XCTAssertThrowsError(try a.status(circleId: circle)) { error in
            guard case CircleMlsError.UnknownCircle = error else { return XCTFail("\(error)") }
        }
        XCTAssertThrowsError(try a.beginFormation(formationId: "not-a-formation", memberId: memberID(1), origin: origin)) { error in
            guard case CircleMlsError.InvalidInput = error else { return XCTFail("\(error)") }
        }
    }

    /// Erratum E04 across the FFI: the edition, ordinary operations only
    /// under the pinned CircleID, and the sticky pin.
    func testCircleIDPinningAcrossFFI() throws {
        XCTAssertEqual(circlepostEdition(), "0.1.0-draft.23")
        let a = try CircleMls.openInMemory()
        let b = try CircleMls.openInMemory()
        let ka = try a.beginFormation(formationId: formation, memberId: memberID(1), origin: origin)
        let kb = try b.beginFormation(formationId: formation, memberId: memberID(2), origin: origin)
        let roster = [RosterEntry(memberId: memberID(1), signatureKey: ka), RosterEntry(memberId: memberID(2), signatureKey: kb)]
        let now = UInt64(Date().timeIntervalSince1970)
        let kp = try b.createKeyPackage(formationId: formation, notBefore: now - 60, notAfter: now + 3600)
        _ = try a.createGroup(formationId: formation, roster: roster, keyPackages: [kp])
        // Unpinned: neither the FormationID nor the future CircleID addresses it.
        for id in [formation, circle] {
            XCTAssertThrowsError(try a.status(circleId: id)) { error in
                guard case CircleMlsError.UnknownCircle = error else { return XCTFail("\(error)") }
            }
        }
        try a.pinCircleId(formationId: formation, circleId: circle)
        try a.pinCircleId(formationId: formation, circleId: circle) // same value: no-op
        XCTAssertEqual(try a.status(circleId: circle).epoch, 1)
        XCTAssertThrowsError(try a.status(circleId: formation))
        // A different CircleID later is a sticky conflict; the first pin stays.
        try a.pinCircleId(formationId: formation, circleId: memberID(9))
        XCTAssertThrowsError(try a.status(circleId: memberID(9)))
        XCTAssertNotNil(try a.status(circleId: circle).blocked)
        // A CircleID pinned by another local membership is refused.
        let other = "BAUGBwgJCgsMDQ4PEBESEw"
        _ = try a.beginFormation(formationId: other, memberId: memberID(3), origin: origin)
        XCTAssertThrowsError(try a.pinCircleId(formationId: other, circleId: circle)) { error in
            guard case CircleMlsError.NotPermitted = error else { return XCTFail("\(error)") }
        }
    }

    func testStateSurvivesReopen() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let path = dir.appendingPathComponent("a.sqlite").path

        let b = try CircleMls.openInMemory()
        var a: CircleMls? = try CircleMls.open(path: path)
        _ = try form(a!, b)
        let record = try a!.prepareSelfUpdate(circleId: circle, atHead: 0, messageId: messageID(2))
        a = nil

        let reopened = try CircleMls.open(path: path)
        XCTAssertEqual(try reopened.pendingRecord(circleId: circle), record)
        let entry = LogEntry(sequence: 1, senderMemberId: memberID(1), messageId: record.messageId, payload: record.bytes)
        XCTAssertEqual(
            try reopened.receive(circleId: circle, entry: entry),
            .ownEcho(messageId: record.messageId, kind: .selfUpdate, epoch: 2))
        XCTAssertEqual(
            try b.receive(circleId: circle, entry: entry),
            .peerCommit(senderMemberId: memberID(1), epoch: 2, notAcceptedMessageId: nil))
    }

    /// CP-FP-001 direct pairing across the FFI: QR texts and opaque
    /// envelopes are the only things the app carries between devices.
    func testAsynchronousPairingAcrossFFI() throws {
        // RFC 8032 test-vector public keys stand in for CirclePost HTTP keys.
        let creatorKey = AuthorizationPublicKey(
            keyId: memberID(7),
            publicKey: Data(hex: "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"))
        let inviteeKey = AuthorizationPublicKey(
            keyId: memberID(8),
            publicKey: Data(hex: "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"))
        let a = try CircleMls.openInMemory()
        let b = try CircleMls.openInMemory()
        let t: UInt64 = 1_796_040_000
        let created = try a.formationCreate(
            deliveryOrigin: origin, ownLabel: "Anna", otherLabels: ["Eva"], authorizationKey: creatorKey, now: t)
        XCTAssertEqual(created.stage, .pairing)
        let slot = try XCTUnwrap(created.slots.first { !$0.own })
        let q1 = try a.formationPairingQr(formationId: created.formationId, slotId: slot.slotId, now: t)
        XCTAssertTrue(q1.hasPrefix("CP1:"))
        let scan = try b.formationScanInvitation(qrText: q1, authorizationKey: inviteeKey, now: t)
        let challenge = try a.formationScanResponse(formationId: created.formationId, qrText: scan.responseQr, now: t)
        let response = try b.formationReceive(envelope: XCTUnwrap(challenge.outbound.first), now: t + 1)
        XCTAssertEqual(response.status.slots.map(\.displayLabel).sorted(), ["Anna", "Eva"])
        let confirm = try a.formationReceive(envelope: XCTUnwrap(response.outbound.first), now: t + 2)
        let waiting = try b.formationReceive(envelope: XCTUnwrap(confirm.outbound.first), now: t + 3)
        XCTAssertEqual(waiting.status.stage, .awaitingConsent)
        let acceptance = try b.formationConsent(formationId: scan.status.formationId, now: t + 4)
        let attestation = try a.formationReceive(envelope: XCTUnwrap(acceptance.outbound.first), now: t + 5)
        XCTAssertEqual(attestation.status.stage, .allBound)
        XCTAssertNotNil(attestation.status.boundRosterCommitment)
        let bound = try b.formationReceive(envelope: XCTUnwrap(attestation.outbound.first), now: t + 6)
        XCTAssertEqual(bound.status.stage, .bound)
        let replay = try a.formationReceive(envelope: XCTUnwrap(acceptance.outbound.first), now: t + 7)
        XCTAssertEqual(replay.disposition, .duplicate)
        XCTAssertEqual(replay.outbound, attestation.outbound)
    }

    func testFinalizationToReadinessAndActivationAcrossFFI() throws {
        // OpenMLS checks KeyPackage lifetimes against the system clock: H lies
        // two hours back and every logical time stays before the real time.
        let h = UInt64(Date().timeIntervalSince1970) - 7200
        let creatorKey = AuthorizationPublicKey(
            keyId: memberID(7),
            publicKey: Data(hex: "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"))
        let inviteeKey = AuthorizationPublicKey(
            keyId: memberID(8),
            publicKey: Data(hex: "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"))
        let a = try CircleMls.openInMemory()
        let b = try CircleMls.openInMemory()
        let created = try a.formationCreate(
            deliveryOrigin: origin, ownLabel: "Anna", otherLabels: ["Eva"], authorizationKey: creatorKey, now: h)
        let slot = try XCTUnwrap(created.slots.first { !$0.own })
        let q1 = try a.formationPairingQr(formationId: created.formationId, slotId: slot.slotId, now: h)
        let scan = try b.formationScanInvitation(qrText: q1, authorizationKey: inviteeKey, now: h)
        let challenge = try a.formationScanResponse(formationId: created.formationId, qrText: scan.responseQr, now: h)
        let response = try b.formationReceive(envelope: XCTUnwrap(challenge.outbound.first), now: h + 1)
        let confirm = try a.formationReceive(envelope: XCTUnwrap(response.outbound.first), now: h + 2)
        _ = try b.formationReceive(envelope: XCTUnwrap(confirm.outbound.first), now: h + 3)
        let acceptance = try b.formationConsent(formationId: scan.status.formationId, now: h + 4)
        let attestation = try a.formationReceive(envelope: XCTUnwrap(acceptance.outbound.first), now: h + 5)
        _ = try b.formationReceive(envelope: XCTUnwrap(attestation.outbound.first), now: h + 6)

        let f = h + 600
        let start = try a.formationFinalize(formationId: created.formationId, now: f)
        XCTAssertEqual(start.status.stage, .finalizing)
        XCTAssertEqual(start.status.finalizationExpiresAt, f + 86_400)
        let offer = try b.formationReceive(envelope: XCTUnwrap(start.outbound.first), now: f + 10)
        XCTAssertEqual(offer.status.stage, .offerSent)
        let group = try a.formationReceive(envelope: XCTUnwrap(offer.outbound.first), now: f + 20)
        XCTAssertEqual(group.status.stage, .groupEstablished)
        XCTAssertEqual(group.outbound.count, 2)
        let joined = try b.formationReceive(envelope: group.outbound[0], now: f + 30)
        let complete = try b.formationReceive(envelope: group.outbound[1], now: f + 31)
        XCTAssertEqual(complete.status.stage, .readinessComplete)
        let done = try a.formationReceive(envelope: XCTUnwrap(joined.outbound.first), now: f + 40)
        XCTAssertEqual(done.status.stage, .readinessComplete)
        XCTAssertEqual(done.status.rosterCommitment, complete.status.rosterCommitment)
        XCTAssertEqual(done.status.readinessCount, 2)

        // No CircleID before the provider assigns one (erratum E04).
        XCTAssertNil(created.circleId)
        XCTAssertNil(done.status.circleId)
        XCTAssertThrowsError(try a.status(circleId: circle))
        let activation = try a.formationActivation(formationId: created.formationId)
        let body = try XCTUnwrap(activation.provisionBody)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: body) as? [String: Any])
        XCTAssertEqual(json.count, 9)
        XCTAssertNil(json["circleID"])
        XCTAssertEqual(json["formationID"] as? String, created.formationId)
        XCTAssertEqual(json["rosterCommitment"] as? String, activation.rosterCommitment)
        // Local activation only through a validated provider answer (§6.2).
        guard case let .send(provision) = try a.formationDeliveryStep(formationId: created.formationId, now: f + 50) else {
            return XCTFail("no provision request")
        }
        XCTAssertEqual(provision.operation, .provision)
        XCTAssertEqual(provision.formationId, created.formationId)
        XCTAssertEqual(provision.body, body)
        func status(_ state: String, _ outcome: String, _ count: UInt64) -> DeliveryCircleStatus {
            DeliveryCircleStatus(
                circleId: circle, formationId: created.formationId, rosterCommitment: activation.rosterCommitment,
                rosterSize: 2, confirmationsReceived: count, expiresAt: activation.expiresAt,
                state: state, formationOutcome: outcome)
        }
        let pinned = try a.formationDeliveryOutcome(
            formationId: created.formationId, dispatch: provision.dispatch,
            outcome: .status(httpStatus: 201, status: status("pending", "pending", 0)), now: f + 51)
        // The first validated status pins the Provider-assigned CircleID.
        XCTAssertEqual(pinned.circleId, circle)
        XCTAssertEqual(try a.status(circleId: circle).epoch, 1)
        XCTAssertThrowsError(try a.prepareApplication(
            circleId: circle, atHead: 0, messageId: messageID(1), plaintext: Data("x".utf8), intentRef: nil))
        guard case let .send(confirm) = try a.formationDeliveryStep(formationId: created.formationId, now: f + 51) else {
            return XCTFail("no activation request")
        }
        XCTAssertEqual(confirm.operation, .activate)
        let activated = try a.formationDeliveryOutcome(
            formationId: created.formationId, dispatch: confirm.dispatch,
            outcome: .status(httpStatus: 200, status: status("active", "activated", 2)), now: f + 52)
        XCTAssertEqual(activated.stage, .activated)
        XCTAssertTrue(activated.keysErased)
        _ = try a.prepareApplication(
            circleId: circle, atHead: 0, messageId: messageID(1), plaintext: Data("x".utf8), intentRef: nil)
    }
}

private extension Data {
    init(hex: String) {
        var bytes = [UInt8]()
        var index = hex.startIndex
        while index < hex.endIndex {
            let next = hex.index(index, offsetBy: 2)
            bytes.append(UInt8(hex[index..<next], radix: 16)!)
            index = next
        }
        self.init(bytes)
    }
}
