import Foundation
import XCTest
@testable import CircleSDK

final class EncodingTests: XCTestCase {
    func testBase64URLCanonical() throws {
        XCTAssertEqual(Base64URL.encode(Data([0xFB, 0xFF])), "-_8")
        XCTAssertEqual(Base64URL.decodeCanonical("-_8"), Data([0xFB, 0xFF]))
        XCTAssertNil(Base64URL.decodeCanonical("-_8="), "padding")
        XCTAssertNil(Base64URL.decodeCanonical("-_9"), "nonzero trailing bits")
        XCTAssertNil(Base64URL.decodeCanonical("+/8"), "standard alphabet")
        XCTAssertNil(Base64URL.decodeCanonical("A"), "impossible length")
    }

    func testIdentifier16() throws {
        let id = try Identifier16("TRjm85alm3_OKH87tozdHg")
        XCTAssertEqual(id.bytes.count, 16)
        XCTAssertThrowsError(try Identifier16("TRjm85alm3_OKH87tozdHh"), "noncanonical last char")
        XCTAssertThrowsError(try Identifier16("TRjm85alm3_OKH87tozdH"), "length")
        XCTAssertEqual(Identifier16.random().text.count, 22)
        XCTAssertNotEqual(Identifier16.random(), Identifier16.random())
    }

    func testCanonicalDecimal() throws {
        XCTAssertEqual(try CanonicalDecimal.parse("0"), 0)
        XCTAssertEqual(try CanonicalDecimal.parse("18446744073709551615"), .max)
        for bad in ["", "01", "+1", "-1", " 1", "1.0", "18446744073709551616", "1e3"] {
            XCTAssertThrowsError(try CanonicalDecimal.parse(bad), bad)
        }
    }

    func testMessageID() throws {
        let id = try MessageID("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA")
        XCTAssertEqual(id.issuedAt, 1_796_040_000)
        XCTAssertEqual(id.text, "m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA")
        for bad in ["m2.1.AAAAAAAAAAAAAAAAAAAAAA", "m1.01.AAAAAAAAAAAAAAAAAAAAAA", "m1.1000000000000.AAAAAAAAAAAAAAAAAAAAAA", "m1.1.AAAAAAAAAAAAAAAAAAAAAB"] {
            XCTAssertThrowsError(try MessageID(bad), bad)
        }
    }

    func testCanonicalTargetGrammar() throws {
        XCTAssertEqual(try CanonicalTarget(path: "/v1/circles/abc_-1/messages", query: "after=0&limit=5").originForm,
                       "/v1/circles/abc_-1/messages?after=0&limit=5")
        for bad in ["v1/x", "/", "/v1//x", "/v1/x/", "/v1/./x", "/v1/%41", "/v1/x y", "/v1/ä", "/v1\\x"] {
            XCTAssertThrowsError(try CanonicalTarget(path: bad), bad)
        }
        XCTAssertThrowsError(try CanonicalTarget(path: "/v1/x", query: ""))
        XCTAssertThrowsError(try CanonicalTarget(path: "/v1/x", query: "a=b?c"))
        XCTAssertThrowsError(try CanonicalTarget(path: "/v1/x", query: "a=%20"))
    }

    func testProviderOrigin() throws {
        XCTAssertNoThrow(try DeliveryOrigin("https://delivery.example"))
        XCTAssertNoThrow(try DeliveryOrigin("https://delivery.example:8443"))
        for bad in ["http://delivery.example", "https://Delivery.example", "https://delivery.example/", "https://delivery.example:443", "https://delivery.example:08443", "https://user@delivery.example", "https://"] {
            XCTAssertThrowsError(try DeliveryOrigin(bad), bad)
        }
    }

    func testOperationTargets() throws {
        let c = try CircleID("TRjm85alm3_OKH87tozdHg"), m = try MemberID("mHqOP0UDsBs9coPXk4yuyA"), k = try KeyID("0bnwbok6fz9vBeKOnjKjXQ")
        let f = try FormationID("v9ka8LHbOyB33Xld05-LcQ")
        let cases: [(CirclePostOperation, String, String)] = [
            (.getCapabilities, "GET", "/v1/capabilities"),
            // draft.22 (E04): formation routes are addressed by the FormationID.
            (.provisionCircle(f, body: Data("{}".utf8)), "PUT", "/v1/formations/\(f)"),
            (.confirmCircleActivation(f, body: Data("{}".utf8)), "POST", "/v1/formations/\(f)/activation"),
            (.getCircleHead(c), "GET", "/v1/circles/\(c)/head"),
            (.fetchMessages(c, after: 0, limit: nil), "GET", "/v1/circles/\(c)/messages?after=0"),
            (.fetchMessages(c, after: 41, limit: 100), "GET", "/v1/circles/\(c)/messages?after=41&limit=100"),
            (.leaveCircle(c), "POST", "/v1/circles/\(c)/leave"),
            (.unregisterPushSubscription(c, subscriptionID: k), "DELETE", "/v1/circles/\(c)/push-subscriptions/\(k)"),
            (.registerAuthorizationKeyRotation(c, memberID: m, newKeyID: k, body: Data("{}".utf8)), "PUT", "/v1/circles/\(c)/members/\(m)/authorization-key-rotations/\(k)"),
            (.confirmAuthorizationKeyRotation(c, memberID: m, newKeyID: k), "POST", "/v1/circles/\(c)/members/\(m)/authorization-key-rotations/\(k)/confirm"),
            (.abortCircleFormation(f, body: Data("{}".utf8)), "POST", "/v1/formations/\(f)/formation-abort"),
        ]
        for (op, method, target) in cases {
            XCTAssertEqual(op.method, method)
            XCTAssertEqual(try op.target().originForm, target)
        }
        XCTAssertThrowsError(try CirclePostOperation.fetchMessages(c, after: 0, limit: 0).target())
    }
}

final class JSONTests: XCTestCase {
    func testJCSFixtureIsFixedPoint() throws {
        var bytes = try fixture("circle-provision.jcs.json")
        if bytes.last == 0x0A { bytes.removeLast() }
        XCTAssertEqual(try JCS.canonicalize(bytes), bytes)
    }

    func testJCSOrderingAndEscaping() throws {
        // RFC 8785 §3.2.3 sorting is by UTF-16 code units.
        let input = Data(#"{"\u20ac":1,"\r":2,"\ud83d\ude00":3,"1":4,"a":"\u000f\"\\/é"}"#.utf8)
        let expected = "{\"\\r\":2,\"1\":4,\"a\":\"\\u000f\\\"\\\\/é\",\"€\":1,\"😀\":3}"
        XCTAssertEqual(String(decoding: try JCS.canonicalize(input), as: UTF8.self), expected)
    }

    func testStrictParserRejections() {
        let bad = [
            #"{"a":1,"a":2}"#, #"{"a":1.0}"#, #"{"a":-1}"#, #"{"a":01}"#, #"{"a":9007199254740992}"#,
            #"{"a":"\ud800"}"#, "\u{FEFF}{}", #"{"a":1} x"#, #"{"a":"x"#,
            String(repeating: "[", count: 17) + String(repeating: "]", count: 17),
        ]
        for text in bad {
            XCTAssertThrowsError(try StrictJSON.parse(Data(text.utf8)), text)
        }
        XCTAssertNoThrow(try StrictJSON.parse(Data((String(repeating: "[", count: 16) + String(repeating: "]", count: 16)).utf8)))
    }
}

final class ResponseTests: XCTestCase {
    func testDecodesFixtures() throws {
        let page = try CirclePostResponse.decode(MessagePage.self, from: fixture("message-page.json"))
        XCTAssertEqual(page.messages.map(\.sequence), [41, 42])
        XCTAssertEqual(page.messages[0].payload, Data([1, 2, 3, 4]))
        XCTAssertEqual(page.headAtRead, 47)
        XCTAssertTrue(page.hasMore)

        let closed = try CirclePostResponse.decode(MessagePage.self, from: fixture("message-page-closed.json"))
        XCTAssertEqual(closed.stateAtRead, .closed)
        XCTAssertNotNil(closed.closedAt)

        let receipt = try CirclePostResponse.decode(AppendReceipt.self, from: fixture("append-receipt.json"))
        XCTAssertEqual(receipt.sequence, 42)
        XCTAssertEqual(receipt.payloadDigest.sha256.count, 32)

        let head = try CirclePostResponse.decode(LogHead.self, from: fixture("log-head-closed.json"))
        XCTAssertEqual(head.head, 9_007_199_254_740_993, "beyond 2^53 kept exact as decimal string")
        XCTAssertEqual(head.state, .closed)

        let leave = try CirclePostResponse.decode(LeaveReceipt.self, from: fixture("leave-receipt-first.json"))
        XCTAssertEqual(leave.receiptExpiresAt, leave.departedAt + 86_400)

        let problem = try CirclePostResponse.decode(Problem.self, from: fixture("cursor-expired.json"))
        XCTAssertEqual(problem.code, "circlepost.cursor_expired")
        XCTAssertEqual(problem.retentionFloor, 21)
    }

    func testRejectsUnknownMembersAndInconsistentState() {
        XCTAssertThrowsError(try CirclePostResponse.decode(LogHead.self, from: Data(
            #"{"state":"active","head":"1","retentionFloor":"1","minimumRetentionSeconds":7776000,"extra":1}"#.utf8)))
        XCTAssertThrowsError(try CirclePostResponse.decode(LogHead.self, from: Data(
            #"{"state":"active","head":"1","retentionFloor":"1","minimumRetentionSeconds":7776000,"closedAt":5}"#.utf8)))
        XCTAssertThrowsError(try CirclePostResponse.decode(LogHead.self, from: Data(
            #"{"state":"active","head":1,"retentionFloor":"1","minimumRetentionSeconds":7776000}"#.utf8)))
    }

    func testUTF8WellFormednessMatchesRFC3629() {
        let valid: [[UInt8]] = [[], [0x7F], [0xC2, 0x80], [0xE0, 0xA0, 0x80], [0xED, 0x9F, 0xBF], [0xEE, 0x80, 0x80],
                                [0xF0, 0x90, 0x80, 0x80], [0xF4, 0x8F, 0xBF, 0xBF], Array("é€😀".utf8)]
        let invalid: [[UInt8]] = [[0x80], [0xC0, 0x80], [0xC1, 0xBF], [0xE0, 0x80, 0x80], [0xED, 0xA0, 0x80],
                                  [0xF0, 0x80, 0x80, 0x80], [0xF4, 0x90, 0x80, 0x80], [0xF5, 0x80, 0x80, 0x80],
                                  [0xFF], [0xC2], [0xE1, 0x80], [0xF1, 0x80, 0x80], [0xE1, 0x80, 0x41], [0xC2, 0xC2]]
        for b in valid { XCTAssertTrue(isWellFormedUTF8(b), "\(b)") }
        for b in invalid { XCTAssertFalse(isWellFormedUTF8(b), "\(b)") }
        // Agreement with the standard library over a grid of 1- to 4-byte
        // sequences around every lead byte from 0x70.
        if #available(macOS 15, iOS 18, *) {
            var seq: [[UInt8]] = []
            for a in UInt8(0x70)...0xFF {
                seq.append([a])
                for b in stride(from: 0x70, through: 0xFF, by: 0x07).map(UInt8.init) {
                    seq.append([a, b])
                    for c in [0x41, 0x80, 0x9F, 0xA0, 0xBF, 0xC0] as [UInt8] {
                        seq.append([a, b, c])
                        seq.append([a, b, c, 0x80])
                    }
                }
            }
            for b in seq {
                XCTAssertEqual(isWellFormedUTF8(b), String(validating: b, as: UTF8.self) != nil, "\(b)")
            }
        }
    }
}
