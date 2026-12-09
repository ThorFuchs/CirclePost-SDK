// Smoke test of the UniFFI Swift bindings: formation, framed log records and
// ordered receive across the FFI boundary. Local engine evidence only; the
// protocol behaviour itself is covered by the Rust tests in tests/facade.rs.
import CircleMLS
import Foundation
import XCTest

private let origin = "https://provider.example"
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
    /// Forms a two-member Circle; returns (creator, joiner, roster).
    private func form(_ a: CircleMls, _ b: CircleMls) throws -> [FormationResult] {
        let ka = try a.beginFormation(circleId: circle, memberId: memberID(1), origin: origin)
        let kb = try b.beginFormation(circleId: circle, memberId: memberID(2), origin: origin)
        let roster = [
            RosterEntry(memberId: memberID(1), signatureKey: ka),
            RosterEntry(memberId: memberID(2), signatureKey: kb),
        ]
        let now = UInt64(Date().timeIntervalSince1970)
        let kp = try b.createKeyPackage(circleId: circle, notBefore: now - 60, notAfter: now + 3600)
        let created = try a.createGroup(circleId: circle, roster: roster, keyPackages: [kp])
        let joined = try b.joinGroup(circleId: circle, roster: roster, welcome: XCTUnwrap(created.welcome))
        return [created, joined]
    }

    func testFormationAndMessageRoundTrip() throws {
        let a = try CircleMls.openInMemory()
        let b = try CircleMls.openInMemory()
        let results = try form(a, b)
        XCTAssertEqual(results.map(\.epoch), [1, 1])
        XCTAssertEqual(results[0].epochAuthenticator, results[1].epochAuthenticator)
        XCTAssertEqual(
            try a.readinessExporter(circleId: circle, context: Data("ctx".utf8)),
            try b.readinessExporter(circleId: circle, context: Data("ctx".utf8))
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
        XCTAssertThrowsError(try a.beginFormation(circleId: "not-a-circle", memberId: memberID(1), origin: origin)) { error in
            guard case CircleMlsError.InvalidInput = error else { return XCTFail("\(error)") }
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
}
