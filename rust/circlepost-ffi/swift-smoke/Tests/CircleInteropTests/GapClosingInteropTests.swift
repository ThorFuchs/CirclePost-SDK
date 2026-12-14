// S06: the remaining NOT_RUN paths of S03–S05, over real loopback HTTP
// against the CirclePost local reference provider harness: formation abort after
// provisioning (CP-FP-001 §6), expiry of a pending authorization key
// rotation (CP-KL-001, 3600 s), the per-Member rate limits with Retry-After
// (data and control lanes), and a Circle of the maximum size, 8 members.
// Every test needs a harness of its own (its clock only moves forward);
// scripts/circle-s04-interop.sh starts one per test. Local interop evidence
// only; no conformance claim.
import CircleCore
import CircleFormation
import CircleMLS
import CircleSDK
import Foundation
import XCTest

private func rotationBody(_ key: CircleSDK.AuthorizationKey) -> Data {
    Data(#"{"algorithm":"ed25519","publicKey":"\#(key.publicKeyBase64URL)"}"#.utf8)
}

final class GapClosingInteropTests: XCTestCase {
    func testTheCreatorAbortsAfterProvisioningAndBothSidesStop() async throws {
        let harness = try Harness.fromEnvironment()
        guard harness.control != nil else { throw XCTSkip("harness started without --control-port") }
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let members = try harness.formed(2, labels: ["Anna", "Ben"], dir: dir)
        let (a, b) = (members[0], members[1])
        let client = try harness.client

        // Provision and the creator's confirmation: pending. The creator
        // pinned the CircleID the provider assigned in its provision answer.
        let first = try await harness.fastDriver(a, maxWait: 0).run(formationID: a.formationID)
        guard case let .deferred(_, pending) = first else { return XCTFail("\(first)") }
        XCTAssertEqual(pending.delivery?.observation, .pending)
        let circle = try CircleID(XCTUnwrap(pending.circleId))

        // The creator changes their mind before the invitee confirms. The
        // core schedules the provider abort; waits advance the test clock.
        let stop = try a.engine.formationAbort(formationId: a.formationID, reason: "changed my mind", providerAbort: true, now: harness.clock.now)
        XCTAssertNotNil(stop.status.stopped)
        let aborted = try await harness.fastDriver(a, maxWait: 600).run(formationID: a.formationID)
        guard case let .idle(_, creator) = aborted else { return XCTFail("\(aborted)") }
        XCTAssertEqual(creator.delivery?.observation, .aborted)
        XCTAssertTrue(creator.mlsStateErased, "an aborted formation discards keys and MLS state")

        // The invitee's confirmation meets the aborted formation.
        let late = try await harness.fastDriver(b, maxWait: 600).run(formationID: b.formationID)
        guard case let .idle(_, invitee) = late else { return XCTFail("\(late)") }
        XCTAssertEqual(invitee.delivery?.observation, .aborted)
        XCTAssertNotEqual(invitee.stage, .activated)

        // The Circle was never activated: Core is not served.
        for m in [a, b] {
            do {
                _ = try await client.head(circle, as: m.credential)
                XCTFail("Core served for an aborted formation")
            } catch let CirclePostError.problem(problem, _) {
                XCTAssertEqual(problem.status, 404)
                XCTAssertEqual(problem.code, "circlepost.resource_not_found")
            }
        }
    }

    func testAPendingRotationExpiresAndTheOldKeyStays() async throws {
        let harness = try Harness.fromEnvironment()
        guard harness.control != nil else { throw XCTSkip("harness started without --control-port") }
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let members = try harness.formed(2, labels: ["Anna", "Ben"], dir: dir)
        let circle = try await harness.activate(members)
        let a = members[0]
        let client = try harness.client
        let sa = try harness.session(a, circle)

        // Phase 1 succeeds; the app crashes before Phase 2 and comes back
        // after more than an hour.
        let retained = CircleSDK.AuthorizationKey.generate()
        let pending = try await client.registerKeyRotation(circle, newKeyID: retained.keyID, body: rotationBody(retained), as: a.credential)
        XCTAssertEqual(pending.state, .pending)
        try await harness.advanceClock(by: 3600)

        do {
            _ = try await sa.rotateAuthorizationKey(to: retained) { _ in }
            XCTFail("expired rotation resumed")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .rotationExpired(newKeyID: retained.keyID.text))
        }
        // The old key is still the active key.
        let head = try await client.head(circle, as: a.credential)
        XCTAssertEqual(head.state, .active)
        do {
            _ = try await client.head(circle, as: MemberCredential(memberID: a.credential.memberID, key: retained))
            XCTFail("expired key accepted")
        } catch let CirclePostError.problem(problem, _) {
            XCTAssertEqual(problem.code, "circlepost.authorization_key_inactive")
        }
        // A fresh key rotates normally; the expired one is never reused.
        let rotated = try await sa.rotateAuthorizationKey { _ in }
        XCTAssertNotEqual(rotated.key.keyID, retained.keyID)
        guard case .accepted = try await sa.with(credential: rotated).send(Data("nach der Rotation".utf8)) else {
            return XCTFail("send with the fresh key")
        }
    }

    func testRateLimitsDeferTheExactRecordUntilTheWindowPasses() async throws {
        let harness = try Harness.fromEnvironment()
        guard harness.control != nil else { throw XCTSkip("harness started without --control-port") }
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let members = try harness.formed(2, labels: ["Anna", "Ben"], dir: dir)
        let circle = try await harness.activate(members)
        let (a, b) = (members[0], members[1])
        let client = try harness.client
        let sa = try harness.session(a, circle), sb = try harness.session(b, circle)
        let limits = try await client.capabilities()
        // Start one second into a fresh minute window, so that the loop
        // below stays inside it.
        try await harness.advanceClock(by: 61 - harness.clock.now % 60)

        // Data lane: reads until the provider refuses.
        var reads = 0
        var retryAfter: UInt64?
        while retryAfter == nil, reads <= 100 {
            do {
                _ = try await client.head(circle, as: a.credential)
                reads += 1
            } catch let CirclePostError.problem(problem, after) where problem.code == "circlepost.rate_limited" {
                XCTAssertEqual(problem.status, 429)
                retryAfter = after
            }
        }
        XCTAssertEqual(UInt64(reads), limits.limits.dataRequestsPerMemberPerMinute)
        let wait = try XCTUnwrap(retryAfter)
        XCTAssertTrue((1...60).contains(wait))

        // Pull is refused too; a record prepared now stays pending with the
        // provider's Retry-After, and goes out exactly once the window passed.
        do {
            _ = try await sa.pull()
            XCTFail("pull while limited")
        } catch let CirclePostError.problem(problem, _) {
            XCTAssertEqual(problem.code, "circlepost.rate_limited")
        }
        let record = try a.engine.prepareApplication(
            circleId: circle.text, atHead: 0, messageId: try MessageID(issuedAt: harness.clock.now).text,
            plaintext: Data("nach der Pause".utf8), intentRef: "a-limited")
        let deferred = try await sa.resumePending()
        // Retry-After counts down in whole seconds, so a second boundary may
        // fall between the two refusals: one second less is the same window.
        guard case let .pending(messageID, reason, after)? = deferred else { return XCTFail("\(String(describing: deferred))") }
        XCTAssertEqual(messageID, record.messageId)
        XCTAssertEqual(reason, "circlepost.rate_limited")
        XCTAssertTrue(after == wait || after == wait - 1, "Retry-After \(String(describing: after)) after \(wait)")

        // The control lane is separate: a rotation registers meanwhile.
        let key = CircleSDK.AuthorizationKey.generate()
        let registered = try await client.registerKeyRotation(circle, newKeyID: key.keyID, body: rotationBody(key), as: a.credential)
        XCTAssertEqual(registered.state, .pending)

        // Control lane: B's exact pending retries until the provider refuses.
        let bKey = CircleSDK.AuthorizationKey.generate()
        var control = 0
        var controlRefused = false
        while !controlRefused, control <= 30 {
            do {
                _ = try await client.registerKeyRotation(circle, newKeyID: bKey.keyID, body: rotationBody(bKey), as: b.credential)
                control += 1
            } catch let CirclePostError.problem(problem, _) where problem.code == "circlepost.rate_limited" {
                controlRefused = true
            }
        }
        XCTAssertEqual(UInt64(control), limits.limits.controlRequestsPerMemberPerMinute)
        _ = try await sb.pull() // B's data lane is untouched

        try await harness.advanceClock(by: wait)
        let sent = try await sa.resumePending()
        XCTAssertEqual(sent, .accepted(messageID: record.messageId, sequence: 1))
        try await sb.pull()
        XCTAssertEqual(try plaintexts(sb), ["nach der Pause"])
    }

    func testEightMembersFormActivateTalkUpdateAndClose() async throws {
        let harness = try Harness.fromEnvironment()
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let names = ["Anna", "Ben", "Cleo", "Dina", "Emil", "Finn", "Greta", "Hugo"]
        let members = try harness.formed(8, labels: names, dir: dir)
        let circle = try await harness.activate(members)
        let sessions = try members.map { try harness.session($0, circle) }

        for (s, name) in zip(sessions, names) {
            guard case .accepted = try await s.send(Data("\(name): Hallo".utf8)) else { return XCTFail("send \(name)") }
        }
        guard case .accepted(_, 9) = try await sessions[4].selfUpdate() else { return XCTFail("self-update") }
        guard case .accepted(_, 10) = try await sessions[7].send(Data("Hugo: in Epoche 2".utf8)) else { return XCTFail("epoch 2") }
        for (s, name) in zip(sessions, names) {
            try await s.pull()
            let others = names.filter { $0 != name }.map { "\($0): Hallo" } + (name == "Hugo" ? [] : ["Hugo: in Epoche 2"])
            XCTAssertEqual(try plaintexts(s), others, name)
            let status = try s.engine.status(circleId: circle.text)
            XCTAssertEqual(status.epoch, 2)
            XCTAssertEqual(status.cursor, 10)
        }

        guard case let .left(receipt) = try await sessions[2].leave() else { return XCTFail("leave") }
        XCTAssertEqual(receipt.finalHead, 10)
        for (m, s) in zip(members, sessions) {
            let pulled = try await s.pull()
            XCTAssertEqual(pulled.cursor, 10)
            XCTAssertEqual(try m.engine.status(circleId: circle.text).phase, .closed)
            try s.erase()
        }
    }
}
