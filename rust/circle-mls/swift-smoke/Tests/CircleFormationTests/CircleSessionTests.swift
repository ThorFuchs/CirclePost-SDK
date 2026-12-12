// CircleSession (Core/Pull) against the in-process FakeProvider: paged Pull,
// own-echo acceptance, outcome-unknown 503 with an exact resend, a
// head-changed conflict and a self-update (S04); Leave/closure and a
// retention gap (S05). The same flows run over real HTTP against the CirclePost
// reference harness in CircleInteropTests, key rotation included.
import CircleCore
import CircleFormation
import CircleMLS
import CircleSDK
import Foundation
import XCTest

extension FormationProviderDriverTests {
    func activated() async throws -> (CircleSession, CircleSession, Device, Device, FakeProvider) {
        let h = UInt64(Date().timeIntervalSince1970) - 7200
        let (a, b) = try formed(at: h)
        let clock = TestClock(h + 700)
        let provider = FakeProvider()
        _ = try await driver(a, provider, clock, maxWait: 0).run(formationID: a.formationID)
        _ = try await driver(b, provider, clock).run(formationID: b.formationID)
        clock.sleep(10)
        _ = try await driver(a, provider, clock).run(formationID: a.formationID)
        for d in [a, b] {
            XCTAssertEqual(try d.engine.formationStatus(formationId: d.formationID).stage, .activated)
        }
        let client = CirclePostClient(origin: try DeliveryOrigin(origin), transport: provider)
        // Both members pinned the same Provider-assigned CircleID.
        let pinned = try [a, b].map { try XCTUnwrap(try $0.engine.formationStatus(formationId: $0.formationID).circleId) }
        XCTAssertEqual(pinned[0], pinned[1])
        XCTAssertEqual(pinned[0], provider.circleID(formation: a.formationID))
        let id = try CircleID(pinned[0])
        return (CircleSession(engine: a.engine, client: client, credential: a.credential, circleID: id),
                CircleSession(engine: b.engine, client: client, credential: b.credential, circleID: id),
                a, b, provider)
    }

    private func texts(_ s: CircleSession) throws -> [String] {
        try s.events().filter { $0.kind == .application }.compactMap { $0.plaintext.map { String(decoding: $0, as: UTF8.self) } }
    }

    func testSessionSendsPullsInPagesAndResolvesUncertainAndLostSlots() async throws {
        let (sa, sb, _, b, provider) = try await activated()

        let first = try await sa.send(Data("eins".utf8), intentRef: "a-1")
        guard case .accepted(_, 1) = first else { return XCTFail("\(first)") }
        for text in ["zwei", "drei", "vier"] {
            let outcome = try await sb.send(Data(text.utf8))
            guard case .accepted = outcome else { return XCTFail("\(outcome)") }
        }
        // The fake serves two rows per page: Pull follows hasMore.
        let pulled = try await sa.pull()
        XCTAssertEqual(pulled.integrated, 3)
        XCTAssertEqual(pulled.cursor, 4)
        XCTAssertEqual(try texts(sa), ["zwei", "drei", "vier"])
        try sa.acknowledge(through: 4)
        XCTAssertTrue(try sa.events().isEmpty)

        // Outcome unknown: 503 keeps the record pending; a new send is refused
        // until the exact record has been sent again.
        provider.holdAppends = 1
        let uncertain = try await sa.send(Data("fünf".utf8))
        guard case let .pending(messageID, reason, _) = uncertain else { return XCTFail("\(uncertain)") }
        XCTAssertEqual(reason, "circlepost.delivery_service_unavailable")
        do {
            _ = try await sa.send(Data("sechs".utf8))
            XCTFail("second record while one is pending")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .pendingRecord(messageID: messageID))
        }
        let resent = try await sa.resumePending()
        XCTAssertEqual(resent, .accepted(messageID: messageID, sequence: 5))
        let resentAgain = try await sa.resumePending()
        XCTAssertNil(resentAgain)

        // Lost slot: B prepared at its stale head 4; A's record took 5.
        let stale = try b.engine.prepareApplication(
            circleId: sb.circleID.text, atHead: 4, messageId: try MessageID(issuedAt: 1_796_040_000).text,
            plaintext: Data("zu spät".utf8), intentRef: "b-late")
        let lost = try await sb.resumePending()
        XCTAssertEqual(lost, .notAccepted(messageID: stale.messageId))
        XCTAssertEqual(try texts(sb).last, "fünf")

        // Self-update to epoch 2, then ordinary traffic continues.
        let update = try await sb.selfUpdate()
        guard case .accepted(_, 6) = update else { return XCTFail("\(update)") }
        let after = try await sa.send(Data("sieben".utf8))
        guard case .accepted(_, 7) = after else { return XCTFail("\(after)") }
        try await sb.pull()
        XCTAssertEqual(try texts(sb).last, "sieben")
        for s in [sa, sb] {
            let status = try s.engine.status(circleId: s.circleID.text)
            XCTAssertEqual(status.epoch, 2)
            XCTAssertEqual(status.cursor, 7)
            XCTAssertNil(status.pending)
        }
        let appends = provider.seen.filter { $0.method == "POST" && $0.path.contains("/messages?") }
        XCTAssertEqual(Set(appends.filter { $0.path.hasSuffix("atHead=4") && $0.member == sa.credential.memberID.text }.map(\.body)).count, 1,
                       "the uncertain record was resent byte for byte")
    }

    func testLeaveClosesForEveryoneAndTheLateRecordIsRefused() async throws {
        let (sa, sb, a, _, provider) = try await activated()
        guard case .accepted(_, 1) = try await sa.send(Data("eins".utf8)) else { return XCTFail("send") }
        // A's record prepared before the closure, transmitted after it.
        let late = try a.engine.prepareApplication(
            circleId: sa.circleID.text, atHead: 1, messageId: try MessageID(issuedAt: 1_796_040_000).text,
            plaintext: Data("zu spät".utf8), intentRef: nil)

        // B leaves: the leave drains first, the intent is durable, the
        // engine closes at the receipt's final head.
        guard case let .left(receipt) = try await sb.leave() else { return XCTFail("leave") }
        XCTAssertEqual(receipt.finalHead, 1)
        let b = try sb.engine.status(circleId: sb.circleID.text)
        XCTAssertTrue(b.leaving)
        XCTAssertEqual(b.phase, .closed)
        XCTAssertEqual(b.cursor, 1)
        // An exact retry returns the original receipt; sends stay suspended.
        guard case let .left(again) = try await sb.leave() else { return XCTFail("retry") }
        XCTAssertEqual(again, receipt)
        do {
            _ = try await sb.send(Data("nach dem Verlassen".utf8))
            XCTFail("send after leave")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .leaving)
        }
        // Drained: Pull no longer asks the provider (it serves B no more).
        let before = provider.seen.count
        let drained = try await sb.pull()
        XCTAssertEqual(drained.cursor, 1)
        XCTAssertEqual(provider.seen.count, before)

        // A's late record meets 410; Pull observes closure.
        do {
            _ = try await sa.resumePending()
            XCTFail("append after closure")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .closed(finalHead: 1))
        }
        let status = try sa.engine.status(circleId: sa.circleID.text)
        XCTAssertEqual(status.phase, .closed)
        XCTAssertEqual(status.pending?.messageId, late.messageId)
        do {
            _ = try await sa.send(Data("noch einmal".utf8))
            XCTFail("send after closure")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .pendingRecord(messageID: late.messageId))
        }
        do {
            _ = try await sa.rotateAuthorizationKey { _ in XCTFail("no key retained after closure") }
            XCTFail("rotation after closure")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .closed(finalHead: 1))
        }
        try sa.erase()
        try sb.erase()
        XCTAssertEqual(try sa.engine.status(circleId: sa.circleID.text).phase, .erased)
    }

    func testRetentionGapBlocksAtTheDurableCursorWithoutSkipping() async throws {
        let (sa, sb, _, _, provider) = try await activated()
        for text in ["eins", "zwei", "drei"] {
            guard case .accepted = try await sa.send(Data(text.utf8)) else { return XCTFail("send") }
        }
        provider.expire(sa.circleID.text, before: 3)
        let gap = try await sb.pull()
        XCTAssertEqual(gap.cursor, 0)
        XCTAssertEqual(gap.blocked, "retention_gap: sequences 1..2 expired before integration")
        XCTAssertTrue(try sb.events().isEmpty, "nothing after the gap is integrated")
        let fetches = provider.seen.filter { $0.path.contains("/messages?after=") }.count
        _ = try await sb.pull()
        XCTAssertEqual(provider.seen.filter { $0.path.contains("/messages?after=") }.count, fetches, "sticky: no further fetch")
        do {
            _ = try await sb.send(Data("x".utf8))
            XCTFail("send while blocked")
        } catch let error as CircleSessionError {
            guard case .blocked = error else { return XCTFail("\(error)") }
        }
        // The reconciled member is unaffected: its cursor is at the floor's edge.
        guard case .accepted(_, 4) = try await sa.send(Data("vier".utf8)) else { return XCTFail("A continues") }
        try sb.erase(abandon: true)
    }

    func testAResumedRotationWhoseKeyExpiredEndsWithRotationExpired() async throws {
        let (sa, _, _, _, provider) = try await activated()
        let retained = CircleSDK.AuthorizationKey.generate()
        // Phase 1 for the retained key: already known (expired); the
        // confirmation tells it expired (CP-KL-001).
        provider.script = [
            FakeProvider.problem(409, "circlepost.authorization_key_rotation_conflict"),
            FakeProvider.problem(410, "circlepost.authorization_key_rotation_expired"),
        ]
        do {
            _ = try await sa.rotateAuthorizationKey(to: retained) { _ in }
            XCTFail("expired rotation resumed")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .rotationExpired(newKeyID: retained.keyID.text))
        }
        XCTAssertEqual(provider.seen.suffix(2).map(\.method), ["PUT", "POST"])
        XCTAssertTrue(provider.seen.last!.path.hasSuffix("/\(retained.keyID.text)/confirm"))
    }
}
