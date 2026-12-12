import Crypto
import Foundation
import XCTest
@testable import CircleSDK

final class ClientTests: XCTestCase {
    let origin = try! DeliveryOrigin("https://delivery.example")
    let circle = try! CircleID("AAECAwQFBgcICQoLDA0ODw")
    let credential = MemberCredential(memberID: try! MemberID("EBESExQVFhcYGRobHB0eHw"), key: .generate())
    let messageID = try! MessageID("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA")
    let payload = Data("opaque-mls-private-message".utf8)

    func client(_ transport: MockTransport) -> CirclePostClient {
        CirclePostClient(origin: origin, transport: transport, clock: { 1_796_040_000 })
    }

    func receipt(sequence: UInt64, payload: Data, messageID: String? = nil) -> HTTPResponse {
        let digest = Base64URL.encode(Data(SHA256.hash(data: payload)))
        return .json(201, """
        {"messageID":"\(messageID ?? self.messageID.text)","sequence":"\(sequence)",\
        "payloadDigest":{"algorithm":"sha-256","value":"\(digest)"},"storedAt":"2026-11-30T12:00:00Z"}
        """)
    }

    func testDiscoveryIsUnsignedAndNoStore() async throws {
        let transport = MockTransport([.success(.json(200, try fixture("capabilities-core.json")))])
        let caps = try await client(transport).capabilities()
        XCTAssertEqual(caps.pinnedOffer.retentionSeconds, 7_776_000)
        let sent = try XCTUnwrap(transport.sent.first)
        XCTAssertEqual(sent.request.method, "GET")
        XCTAssertEqual(sent.request.targetURI, "https://delivery.example/v1/capabilities")
        XCTAssertEqual(sent.request.headers.map(\.name), ["Cache-Control"])
        XCTAssertEqual(sent.request.header("Cache-Control"), "no-store, no-cache")
        XCTAssertNil(sent.request.body)
    }

    func testIncompatibleDiscoveryIsUntrusted() async throws {
        let old = String(decoding: try fixture("capabilities-core.json"), as: UTF8.self).replacingOccurrences(of: "draft.23", with: "draft.22")
        let transport = MockTransport([.success(.json(200, old))])
        do {
            _ = try await client(transport).capabilities()
            XCTFail("accepted incompatible offer")
        } catch let CirclePostError.untrustedResponse(reason) {
            XCTAssertTrue(reason.contains("version"), reason)
        }
    }

    func testAppendSignsAndChecksReceipt() async throws {
        let transport = MockTransport([.success(receipt(sequence: 42, payload: payload))])
        let result = try await client(transport).append(circle, atHead: 41, messageID: messageID, payload: payload, as: credential)
        XCTAssertTrue(result.created)
        XCTAssertEqual(result.receipt.sequence, 42)
        let sent = try XCTUnwrap(transport.sent.first)
        XCTAssertEqual(sent.limit, 16_384)
        XCTAssertEqual(sent.request.targetURI, "https://delivery.example/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?atHead=41")
        XCTAssertEqual(sent.request.header("CirclePost-Message-ID"), messageID.text)
        XCTAssertEqual(sent.request.header("Content-Type"), "application/octet-stream")
        XCTAssertNotNil(sent.request.header("Signature"))
        XCTAssertEqual(sent.request.body, payload)
    }

    func testAppendReceiptMustMatchRequest() async throws {
        let cases: [(String, HTTPResponse)] = [
            ("wrong sequence", receipt(sequence: 43, payload: payload)),
            ("wrong digest", receipt(sequence: 42, payload: Data("other".utf8))),
            ("wrong id", receipt(sequence: 42, payload: payload, messageID: "m1.1796040000.AQAAAAAAAAAAAAAAAAAAAA")),
        ]
        for (label, response) in cases {
            do {
                _ = try await client(MockTransport([.success(response)]))
                    .append(circle, atHead: 41, messageID: messageID, payload: payload, as: credential)
                XCTFail(label)
            } catch let error as CirclePostError {
                guard case .inconsistentResponse = error else { return XCTFail("\(label): \(error)") }
                XCTAssertTrue(error.outcomeUnknown, label)
            }
        }
    }

    func testAppendProblemAndUnknownOutcome() async throws {
        let transport = MockTransport([
            .success(.problem(409, code: "circlepost.head_changed")),
            .failure(.network("connection reset")),
        ])
        let c = client(transport)
        do {
            _ = try await c.append(circle, atHead: 41, messageID: messageID, payload: payload, as: credential)
            XCTFail("expected problem")
        } catch let error as CirclePostError {
            guard case let .problem(p, _) = error else { return XCTFail("\(error)") }
            XCTAssertEqual(p.code, "circlepost.head_changed")
            XCTAssertFalse(error.outcomeUnknown)
        }
        do {
            _ = try await c.append(circle, atHead: 41, messageID: messageID, payload: payload, as: credential)
            XCTFail("expected transport error")
        } catch let error as CirclePostError {
            XCTAssertEqual(error, .transport(.network("connection reset")))
            XCTAssertTrue(error.outcomeUnknown)
        }
        // Two sends, each with its own fresh nonce: no replayed signature.
        let inputs = transport.sent.map { $0.request.header("Signature-Input") }
        XCTAssertEqual(Set(inputs).count, 2)
    }

    func testRequestBoundsAreCheckedBeforeSending() async throws {
        let transport = MockTransport([])
        let c = client(transport)
        for (label, body, head) in [("empty", Data(), UInt64(1)), ("oversize", Data(count: 65_537), 1), ("no sequence left", Data([1]), 18_446_744_073_709_551_614)] {
            do {
                _ = try await c.append(circle, atHead: head, messageID: messageID, payload: body, as: credential)
                XCTFail(label)
            } catch let error as CirclePostError {
                guard case .invalidRequest = error else { return XCTFail("\(label): \(error)") }
            }
        }
        do {
            _ = try await c.provisionCircle(circle, body: Data(count: 16_385), as: credential)
            XCTFail("oversize control body")
        } catch CirclePostError.invalidRequest {}
        XCTAssertTrue(transport.sent.isEmpty)
    }

    /// draft.22 (E04): provision goes to the formation route, sends no
    /// CircleID and returns the Provider-assigned one; a status for another
    /// formation is inconsistent; a different CircleID than the pinned one is a
    /// sticky conflict.
    func testProvisionUsesFormationRouteAndReturnsAssignedCircleID() async throws {
        let formation = try FormationID("v9ka8LHbOyB33Xld05-LcQ")
        let assigned = try CircleID("TRjm85alm3_OKH87tozdHg")
        func status(_ circleID: String, formationID: String = formation.text, http: Int = 201) -> HTTPResponse {
            .json(http, """
            {"circleID":"\(circleID)","state":"pending","rosterCommitment":"\(String(repeating: "A", count: 43))",\
            "rosterSize":2,"confirmationsReceived":1,"formationID":"\(formationID)","expiresAt":1796299200,"formationOutcome":"pending"}
            """)
        }
        let body = try fixture("circle-provision.jcs.json")
        let transport = MockTransport([
            .success(status(assigned.text)), .success(status(assigned.text, formationID: circle.text)), .success(status(circle.text, http: 202)),
        ])
        let c = client(transport)
        let result = try await c.provisionCircle(formation, body: body, as: credential)
        XCTAssertEqual(result.httpStatus, 201)
        XCTAssertEqual(result.status.circleID, assigned)
        XCTAssertEqual(result.status.formationID, formation)
        let sent = try XCTUnwrap(transport.sent.first)
        XCTAssertEqual(sent.request.method, "PUT")
        XCTAssertEqual(sent.request.targetURI, "https://delivery.example/v1/formations/v9ka8LHbOyB33Xld05-LcQ")
        XCTAssertFalse(String(decoding: try XCTUnwrap(sent.request.body), as: UTF8.self).contains("circleID"))
        XCTAssertNil(sent.request.header("CirclePost-Admission-Token"))
        do {
            _ = try await c.provisionCircle(formation, body: body, as: credential)
            XCTFail("status for another formation")
        } catch let error as CirclePostError {
            guard case .inconsistentResponse = error else { return XCTFail("\(error)") }
        }
        do {
            _ = try await c.confirmActivation(formation, body: Data("{}".utf8), as: credential, pinnedCircleID: assigned)
            XCTFail("different CircleID accepted")
        } catch let error as CirclePostError {
            XCTAssertEqual(error, .circleIDConflict(pinned: assigned, received: circle))
            XCTAssertFalse(error.outcomeUnknown)
        }
        XCTAssertEqual(transport.sent[2].request.targetURI, "https://delivery.example/v1/formations/v9ka8LHbOyB33Xld05-LcQ/activation")
    }

    func testFetchPageChecks() async throws {
        let page = try fixture("message-page.json") // after=40: rows 41, 42; head 47; hasMore
        let transport = MockTransport([.success(.json(200, page)), .success(.json(200, page)), .success(.json(200, page))])
        let c = client(transport)
        let ok = try await c.fetch(circle, after: 40, limit: 2, as: credential)
        XCTAssertEqual(ok.messages.map(\.sequence), [41, 42])
        XCTAssertEqual(transport.sent[0].limit, 1_048_576)
        XCTAssertEqual(transport.sent[0].request.targetURI, "https://delivery.example/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?after=40&limit=2")
        for (after, limit) in [(UInt64(39), UInt64?(2)), (40, 1)] {
            do {
                _ = try await c.fetch(circle, after: after, limit: limit, as: credential)
                XCTFail("after \(after) limit \(String(describing: limit))")
            } catch CirclePostError.inconsistentResponse {}
        }
    }

    func testFetchPageRules() throws {
        func page(_ text: String) throws -> MessagePage { try CirclePostResponse.decode(MessagePage.self, from: Data(text.utf8)) }
        let emptyAtHead = try page(#"{"messages":[],"nextCursor":"47","headAtRead":"47","retentionFloorAtRead":"1","hasMore":false,"stateAtRead":"active"}"#)
        XCTAssertNoThrow(try CirclePostClient.checkPage(emptyAtHead, after: 47, limit: nil))
        XCTAssertThrowsError(try CirclePostClient.checkPage(emptyAtHead, after: 46, limit: nil), "empty before head")
        let lyingHasMore = try page(#"{"messages":[],"nextCursor":"47","headAtRead":"47","retentionFloorAtRead":"1","hasMore":true,"stateAtRead":"active"}"#)
        XCTAssertThrowsError(try CirclePostClient.checkPage(lyingHasMore, after: 47, limit: nil), "hasMore at head")
        let floorAhead = try page(#"{"messages":[],"nextCursor":"47","headAtRead":"47","retentionFloorAtRead":"48","hasMore":false,"stateAtRead":"active"}"#)
        XCTAssertNoThrow(try CirclePostClient.checkPage(floorAhead, after: 47, limit: nil), "empty retained suffix at head")
        XCTAssertThrowsError(try CirclePostClient.checkPage(floorAhead, after: 45, limit: nil), "floor beyond cursor")
    }

    func testHeadAgainstPinnedOffer() async throws {
        let head = try fixture("log-head-closed.json")
        let caps = try CirclePostResponse.decode(Capabilities.self, from: fixture("capabilities-core.json"))
        let transport = MockTransport([.success(.json(200, head)), .success(.json(200, head))])
        let c = client(transport)
        let h = try await c.head(circle, as: credential, pinnedOffer: caps.pinnedOffer)
        XCTAssertEqual(h.head, 9_007_199_254_740_993)
        let other = PinnedOffer(maxRetainedMessages: 10_000, maxRetainedPayloadBytes: 16_777_216, dataRequestsPerMemberPerMinute: 60,
                                controlRequestsPerMemberPerMinute: 12, newAppendsPerMemberPerDay: 120, retentionSeconds: 86_461)
        do {
            _ = try await c.head(circle, as: credential, pinnedOffer: other)
            XCTFail("retention mismatch accepted")
        } catch CirclePostError.inconsistentResponse {}
    }

    func testLeaveReceiptMustMatchMember() async throws {
        let body = try fixture("leave-receipt-first.json")
        let mine = try await client(MockTransport([.success(.json(200, body))])).leave(circle, as: credential)
        XCTAssertEqual(mine.finalHead, 9_007_199_254_740_993)
        let stranger = MemberCredential(memberID: try MemberID("MDEyMzQ1Njc4OTo7PD0-Pw"), key: .generate())
        do {
            _ = try await client(MockTransport([.success(.json(200, body))])).leave(circle, as: stranger)
            XCTFail("foreign receipt accepted")
        } catch CirclePostError.inconsistentResponse {}
    }

    func testConfirmRotationSignsWithNewKey() async throws {
        let newKey = AuthorizationKey.generate()
        let body = """
        {"memberID":"EBESExQVFhcYGRobHB0eHw","oldKeyID":"\(credential.key.keyID.text)","newKeyID":"\(newKey.keyID.text)",\
        "state":"confirmed","createdAt":"2026-11-30T12:00:00Z","expiresAt":"2026-11-30T12:05:00Z","confirmedAt":"2026-11-30T12:02:00Z"}
        """
        let transport = MockTransport([.success(.json(200, body))])
        let status = try await client(transport).confirmKeyRotation(circle, as: MemberCredential(memberID: credential.memberID, key: newKey))
        XCTAssertEqual(status.state, .confirmed)
        let sent = try XCTUnwrap(transport.sent.first?.request)
        XCTAssertTrue(sent.targetURI.hasSuffix("/authorization-key-rotations/\(newKey.keyID.text)/confirm"))
        XCTAssertTrue(sent.header("Signature-Input")!.contains("keyid=\"\(newKey.keyID.text)\""))
    }
}
