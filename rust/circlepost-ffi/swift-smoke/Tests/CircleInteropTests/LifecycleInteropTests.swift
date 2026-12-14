// S05: Circle lifecycle with three endpoints of this SDK against the CirclePost
// local reference provider harness over real loopback HTTP: activation of a
// three-member formation, Core traffic, authorization key rotation (both
// phases, resume after an unknown outcome, old key refused), a provider
// restart between a stored Append and its reply, and Leave/closure
// (CP-CL-001): exact receipt on retry, sends suspended and refused with
// 410, closure observed by Pull, drain and erase, a late own Leave.
// Skipped unless scripts/circle-s04-interop.sh started the harness. Local
// interop evidence only; no conformance claim.
import CircleCore
import CircleFormation
import CircleMLS
import CircleSDK
import Foundation
import XCTest

final class LifecycleInteropTests: XCTestCase {
    func testThreeMembersRotateRestartAndCloseOverTheLocalProvider() async throws {
        let harness = try Harness.fromEnvironment()
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let members = try harness.formed(3, labels: ["Anna", "Ben", "Cleo"], dir: dir)
        let (a, b, c) = (members[0], members[1], members[2])
        let circle = try await harness.activate(members)
        let client = try harness.client
        let sa = try harness.session(a, circle), sb = try harness.session(b, circle)
        var sc = try harness.session(c, circle)

        // Core with three senders; everyone integrates every record.
        for (s, text) in [(sa, "Anna: Hallo"), (sb, "Ben: Hallo"), (sc, "Cleo: Hallo")] {
            guard case .accepted = try await s.send(Data(text.utf8)) else { return XCTFail("send \(text)") }
        }
        for s in [sa, sb, sc] { try await s.pull() }
        XCTAssertEqual(try plaintexts(sa), ["Ben: Hallo", "Cleo: Hallo"])
        XCTAssertEqual(try plaintexts(sc), ["Anna: Hallo", "Ben: Hallo"])

        // Key rotation (CP-KL-001). The app retains the new key before
        // Phase 1; the old key is refused afterwards.
        let oldCredential = c.credential
        var retained: [CircleSDK.AuthorizationKey] = []
        let rotated = try await sc.rotateAuthorizationKey { retained.append($0) }
        XCTAssertEqual(retained.map(\.keyID), [rotated.key.keyID])
        XCTAssertNotEqual(rotated.key.keyID, oldCredential.key.keyID)
        do {
            _ = try await client.head(circle, as: oldCredential)
            XCTFail("retired key still accepted")
        } catch let CirclePostError.problem(problem, _) {
            XCTAssertEqual(problem.code, "circlepost.authorization_key_inactive")
        }
        // Resume after an unknown outcome: the same retained key settles to
        // the same credential (Phase 1 refused for the retired key, the
        // confirmation replays).
        let resumed = try await sc.rotateAuthorizationKey(to: retained[0]) { _ in }
        XCTAssertEqual(resumed.key.keyID, rotated.key.keyID)
        sc = sc.with(credential: rotated)
        guard case .accepted = try await sc.send(Data("Cleo: neuer Schlüssel".utf8)) else { return XCTFail("send after rotation") }

        // A rotation that is pending repeats exactly; a second one conflicts.
        let pendingKey = CircleSDK.AuthorizationKey.generate()
        let body = Data(#"{"algorithm":"ed25519","publicKey":"\#(pendingKey.publicKeyBase64URL)"}"#.utf8)
        let p1 = try await client.registerKeyRotation(circle, newKeyID: pendingKey.keyID, body: body, as: a.credential)
        let p2 = try await client.registerKeyRotation(circle, newKeyID: pendingKey.keyID, body: body, as: a.credential)
        XCTAssertEqual(p1, p2)
        XCTAssertEqual(p1.state, .pending)
        let other = CircleSDK.AuthorizationKey.generate()
        do {
            _ = try await client.registerKeyRotation(
                circle, newKeyID: other.keyID,
                body: Data(#"{"algorithm":"ed25519","publicKey":"\#(other.publicKeyBase64URL)"}"#.utf8), as: a.credential)
            XCTFail("second pending rotation accepted")
        } catch let CirclePostError.problem(problem, _) {
            XCTAssertEqual(problem.code, "circlepost.authorization_key_rotation_pending")
        }

        // Provider restart between a stored Append and its reply: the
        // exact record replays from disk after the restart.
        try await sa.pull()
        let head = try a.engine.status(circleId: circle.text).cursor
        let record = try a.engine.prepareApplication(
            circleId: circle.text, atHead: head, messageId: try MessageID(issuedAt: harness.clock.now).text,
            plaintext: Data("Anna: über den Neustart".utf8), intentRef: "a-restart")
        let stored = try await client.append(circle, atHead: head, messageID: try MessageID(record.messageId), payload: record.bytes, as: a.credential)
        XCTAssertTrue(stored.created)
        try await harness.restartProvider()
        let replayed = try await sa.resumePending()
        XCTAssertEqual(replayed, .accepted(messageID: record.messageId, sequence: head + 1))
        for s in [sb, sc] { try await s.pull() }
        XCTAssertEqual(try plaintexts(sc).last, "Anna: über den Neustart")

        // A record prepared before closure, sent after it.
        let late = try a.engine.prepareApplication(
            circleId: circle.text, atHead: head + 1, messageId: try MessageID(issuedAt: harness.clock.now).text,
            plaintext: Data("Anna: zu spät".utf8), intentRef: "a-late")

        // Leave (CP-CL-001). The first transmission's reply is lost; the
        // retry through the session returns the exact original receipt.
        let first = try await client.leave(circle, as: b.credential)
        XCTAssertEqual(first.finalHead, head + 1)
        guard case let .left(receipt) = try await sb.leave() else { return XCTFail("leave retry") }
        XCTAssertEqual(receipt, first)
        let bStatus = try b.engine.status(circleId: circle.text)
        XCTAssertTrue(bStatus.leaving)
        XCTAssertEqual(bStatus.phase, .closed)
        XCTAssertEqual(bStatus.finalHead, head + 1)
        do {
            _ = try await sb.send(Data("Ben: nach dem Verlassen".utf8))
            XCTFail("send after leave")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .leaving)
        }

        // The provider refuses the late record with 410; the session drains.
        do {
            _ = try await sa.resumePending()
            XCTFail("append after closure")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .closed(finalHead: head + 1))
        }
        XCTAssertEqual(try a.engine.pendingRecord(circleId: circle.text)?.messageId, late.messageId, "never accepted, never resolved by the log")

        // Pull observes closure; sends and rotation stop locally, and the
        // provider refuses rotation with 410 too.
        let observed = try await sc.pull()
        XCTAssertEqual(observed.closedAt, receipt.closedAt)
        XCTAssertEqual(observed.headAtRead, head + 1)
        XCTAssertEqual(try c.engine.status(circleId: circle.text).phase, .closed)
        do {
            _ = try await sc.send(Data("Cleo: noch da?".utf8))
            XCTFail("send after closure")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .closed(finalHead: head + 1))
        }
        do {
            _ = try await sc.rotateAuthorizationKey { _ in }
            XCTFail("rotation after closure")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .closed(finalHead: head + 1))
        }
        let another = CircleSDK.AuthorizationKey.generate()
        do {
            _ = try await client.registerKeyRotation(
                circle, newKeyID: another.keyID,
                body: Data(#"{"algorithm":"ed25519","publicKey":"\#(another.publicKeyBase64URL)"}"#.utf8), as: rotated)
            XCTFail("provider rotation after closure")
        } catch let CirclePostError.problem(problem, _) {
            XCTAssertEqual(problem.status, 410)
            XCTAssertEqual(problem.code, "circlepost.circle_closed")
        }
        let closedHead = try await client.head(circle, as: rotated)
        XCTAssertEqual(closedHead.state, .closed)
        XCTAssertEqual(closedHead.head, head + 1)
        XCTAssertEqual(closedHead.closedAt, receipt.closedAt)

        // A remaining Member's own Leave after closure: same final head.
        guard case let .left(cleo) = try await sc.leave() else { return XCTFail("late own leave") }
        XCTAssertEqual(cleo.finalHead, head + 1)
        XCTAssertEqual(cleo.closedAt, receipt.closedAt)

        // Everyone is drained to the final head and erases.
        for (m, s) in [(a, sa), (b, sb), (c, sc)] {
            try await s.pull()
            let status = try m.engine.status(circleId: circle.text)
            XCTAssertEqual(status.cursor, head + 1)
            XCTAssertNil(status.blocked)
            try s.erase()
            XCTAssertEqual(try m.engine.status(circleId: circle.text).phase, .erased)
        }
    }
}
