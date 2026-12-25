// The states a client must keep apart (CP-MLS-001 §9, erratum CP-E08): not
// sent, unresolved, accepted, not accepted, and an incomplete history, as the
// session and the chat report them against the in-process FakeProvider.
import CircleChatKit
import CirclePost
import Foundation
import XCTest

extension FormationDeliveryDriverTests {
    private func chat(_ session: CircleSession, _ device: Device, _ directory: URL) throws -> CircleChat {
        let member = CircleMember(engine: session.engine, client: session.client, memberID: session.credential.memberID,
                                  formationID: try FormationID(device.formationID), circleID: session.circleID,
                                  keys: InMemoryAuthorizationKeyStore())
        try member.adopt(formationKey: session.credential.key)
        return CircleChat(member: member, store: try ChatArchive(directory: directory))
    }

    private func withDirectory(_ body: (URL) async throws -> Void) async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("circle-states-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        try await body(dir)
    }

    private func deliveries(_ chat: CircleChat) async throws -> [String: ChatMessage.Delivery] {
        Dictionary(uniqueKeysWithValues: try await chat.messages().filter(\.own).map { ($0.text, $0.delivery) })
    }

    func testAMessageWrittenOfflineIsNotSentAndNeverShownAsUnderway() async throws {
        let (sa, _, a, _, provider) = try await activated()
        try await withDirectory { dir in
            let chat = try chat(sa, a, dir)
            provider.offline = true
            do {
                try await chat.send("offline")
                XCTFail("send without network")
            } catch {}
            let after = try await deliveries(chat)
            XCTAssertEqual(after, ["offline": .notSent])
            XCTAssertNil(try sa.engine.status(circleId: sa.circleID.text).pending)

            provider.offline = false
            try await chat.send("online")
            let later = try await deliveries(chat)
            XCTAssertEqual(later, ["offline": .notSent, "online": .stored])
        }
    }

    func testSendingAgainKeepsOneMessage() async throws {
        let (sa, sb, a, _, provider) = try await activated()
        try await withDirectory { dir in
            let chat = try chat(sa, a, dir)
            provider.offline = true
            do {
                try await chat.send("eins")
                XCTFail("send without network")
            } catch {}
            var messages = try await chat.messages()
            let id = try XCTUnwrap(messages.first?.id)
            // Still offline: the message stays as it was.
            do {
                try await chat.sendAgain(id)
                XCTFail("send without network")
            } catch {}
            messages = try await chat.messages()
            XCTAssertEqual(messages.map(\.delivery), [.notSent])

            provider.offline = false
            try await chat.sendAgain(id)
            // Once it is in the log, nothing is sent any more.
            try await chat.sendAgain(id)
            messages = try await chat.messages()
            XCTAssertEqual(messages.map(\.id), [id])
            XCTAssertEqual(messages.map(\.delivery), [.stored])

            // Proven not accepted: B took the slot.
            provider.holdAppends = 1
            try await chat.send("zwei")
            guard case .accepted(_, 2) = try await sb.send(Data("B".utf8)) else { return XCTFail("B sends") }
            try await chat.refresh()
            messages = try await chat.messages()
            let failed = try XCTUnwrap(messages.first { $0.text == "zwei" })
            XCTAssertEqual(failed.delivery, .failed)
            try await chat.sendAgain(failed.id)
            let now = try await deliveries(chat)
            XCTAssertEqual(now, ["eins": .stored, "zwei": .stored])
            messages = try await chat.messages()
            XCTAssertEqual(messages.filter(\.own).count, 2)

            do {
                try await chat.sendAgain("never")
                XCTFail("no such message")
            } catch let error as ChatDeviceError {
                XCTAssertEqual(error, .unknownMessage("never"))
            }
        }
    }

    func testAnUnresolvedMessageIsSettledByTheLog() async throws {
        let (sa, sb, a, _, provider) = try await activated()
        try await withDirectory { dir in
            let chat = try chat(sa, a, dir)
            provider.holdAppends = 1
            try await chat.send("eins")
            var now = try await deliveries(chat)
            XCTAssertEqual(now, ["eins": .sending])
            // A second message cannot be prepared while the first is open.
            provider.holdAppends = 1
            do {
                try await chat.send("zwei")
                XCTFail("second record while one is pending")
            } catch let CircleSessionError.pendingRecord(_) {}
            now = try await deliveries(chat)
            XCTAssertEqual(now, ["eins": .sending, "zwei": .notSent])

            // B takes the slot: the open record is proven not accepted, and
            // the text is still there.
            guard case .accepted(_, 1) = try await sb.send(Data("B".utf8)) else { return XCTFail("B sends") }
            try await chat.refresh()
            now = try await deliveries(chat)
            XCTAssertEqual(now, ["eins": .failed, "zwei": .notSent])

            // Another open record that the exact resend settles.
            provider.holdAppends = 1
            try await chat.send("drei")
            now = try await deliveries(chat)
            XCTAssertEqual(now["drei"], .sending)
            try await chat.refresh()
            now = try await deliveries(chat)
            XCTAssertEqual(now, ["eins": .failed, "zwei": .notSent, "drei": .stored])
        }
    }

    func testAnErrorAfterTheRecordWasPreparedLeavesItUnresolved() async throws {
        let (sa, sb, a, _, _) = try await activated()
        try await withDirectory { dir in
            let chat = try chat(sa, a, dir)
            // Prepared, then the app ended before anything was sent, and the
            // Circle closed in the meantime.
            _ = try a.engine.prepareApplication(
                circleId: sa.circleID.text, atHead: 0, messageId: try MessageID(issuedAt: 1_796_040_000).text,
                plaintext: Data("spät".utf8), intentRef: "late")
            guard case .left = try await sb.leave() else { return XCTFail("leave") }
            do {
                _ = try await sa.resumePending()
                XCTFail("append after closure")
            } catch let error as CircleSessionError {
                XCTAssertEqual(error, .closed(finalHead: 0))
            }
            guard case .unresolved = try sa.intentState("late") else { return XCTFail("the record is unresolved") }
            XCTAssertEqual(try sa.intentState("never"), .notSent)
            let state = try await chat.state()
            XCTAssertTrue(state.closed)
            XCTAssertFalse(state.historyIncomplete)
        }
    }

    func testARetentionGapIsAnIncompleteHistory() async throws {
        let (sa, sb, _, b, provider) = try await activated()
        for text in ["eins", "zwei", "drei"] {
            guard case .accepted = try await sa.send(Data(text.utf8)) else { return XCTFail("send") }
        }
        try await withDirectory { dir in
            let chat = try chat(sb, b, dir)
            XCTAssertFalse(try sb.engine.status(circleId: sb.circleID.text).historyIncomplete)
            provider.expire(sa.circleID.text, before: 3)
            let state = try await chat.refresh()
            XCTAssertTrue(state.historyIncomplete)
            do {
                try await chat.send("x")
                XCTFail("send while blocked")
            } catch CircleSessionError.blocked {}
            let now = try await deliveries(chat)
            XCTAssertEqual(now, ["x": .notSent])
        }
    }
}
