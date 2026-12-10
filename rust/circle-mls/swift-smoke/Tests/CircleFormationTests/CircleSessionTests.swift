// CircleSession (Core/Pull) against the in-process FakeProvider: paged Pull,
// own-echo acceptance, outcome-unknown 503 with an exact resend, a
// head-changed conflict and a self-update. The same flows run over real HTTP
// against the CDA reference harness in CircleInteropTests (S04).
import CircleCore
import CircleFormation
import CircleMLS
import CircleSDK
import Foundation
import XCTest

extension FormationProviderDriverTests {
    private func activated() async throws -> (CircleSession, CircleSession, Device, Device, FakeProvider) {
        let h = UInt64(Date().timeIntervalSince1970) - 7200
        let (a, b, circle) = try formed(at: h)
        let clock = TestClock(h + 700)
        let provider = FakeProvider()
        _ = try await driver(a, provider, clock, maxWait: 0).run(formationID: a.formationID)
        _ = try await driver(b, provider, clock).run(formationID: b.formationID)
        clock.sleep(10)
        _ = try await driver(a, provider, clock).run(formationID: a.formationID)
        for d in [a, b] {
            XCTAssertEqual(try d.engine.formationStatus(formationId: d.formationID).stage, .activated)
        }
        let client = CDAClient(origin: try ProviderOrigin(origin), transport: provider)
        let id = try CircleID(circle)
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
        XCTAssertEqual(reason, "cda.provider_unavailable")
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
}
