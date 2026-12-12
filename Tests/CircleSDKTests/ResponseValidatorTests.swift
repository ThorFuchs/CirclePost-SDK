import Foundation
import XCTest
@testable import CircleSDK

final class ResponseValidatorTests: XCTestCase {
    let circle = try! CircleID("AAECAwQFBgcICQoLDA0ODw")
    var head: CirclePostOperation { .getCircleHead(circle) }
    var fetch: CirclePostOperation { .fetchMessages(circle, after: 12, limit: nil) }
    var append: CirclePostOperation {
        .appendMessage(circle, atHead: 41, messageID: try! MessageID("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA"), payload: Data([1]))
    }

    func assertUntrusted(_ response: HTTPResponse, _ op: CirclePostOperation, _ message: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertThrowsError(try ResponseValidator.validate(response, for: op), message, file: file, line: line) { error in
            guard case .untrustedResponse = error as? CirclePostError else {
                return XCTFail("\(message): expected untrusted, got \(error)", file: file, line: line)
            }
            XCTAssertTrue((error as! CirclePostError).outcomeUnknown, file: file, line: line)
        }
    }

    func problem(_ response: HTTPResponse, _ op: CirclePostOperation) throws -> (Problem, UInt64?) {
        do {
            _ = try ResponseValidator.validate(response, for: op)
        } catch let CirclePostError.problem(p, retryAfter) {
            return (p, retryAfter)
        }
        XCTFail("expected problem")
        throw CirclePostError.untrustedResponse("none")
    }

    func testSuccess() throws {
        let body = try fixture("log-head-closed.json")
        let v = try ResponseValidator.validate(.json(200, body), for: head)
        XCTAssertEqual(v.status, 200)
        XCTAssertNoThrow(try LogHead(json: XCTUnwrap(v.body)))
        // Header names are case-insensitive; directive compared case-insensitively.
        let mixed = HTTPResponse(status: 200, headers: ["cache-control": "No-Store", "CONTENT-TYPE": "application/json"], body: body)
        XCTAssertNoThrow(try ResponseValidator.validate(mixed, for: head))
    }

    func testBodylessSuccess() throws {
        let unregister = CirclePostOperation.unregisterPushSubscription(circle, subscriptionID: circle)
        let ok = HTTPResponse(status: 204, headers: ["Cache-Control": "no-store"], body: Data())
        XCTAssertNil(try ResponseValidator.validate(ok, for: unregister).body)
        assertUntrusted(HTTPResponse(status: 204, headers: ["Cache-Control": "no-store"], body: Data("x".utf8)), unregister, "body on 204")
    }

    func testCacheContract() throws {
        let body = try fixture("log-head-closed.json")
        assertUntrusted(HTTPResponse(status: 200, headers: ["Content-Type": "application/json"], body: body), head, "missing no-store")
        assertUntrusted(.json(200, body, extra: ["Cache-Control": "max-age=60"]), head, "cacheable")
        assertUntrusted(.json(200, body, extra: ["Cache-Control": "no-store, no-store"]), head, "combined duplicate")
        assertUntrusted(.json(200, body, extra: ["Content-Encoding": "gzip"]), head, "content coding")
    }

    func testStatusAndMediaContract() throws {
        let body = try fixture("log-head-closed.json")
        assertUntrusted(.json(302, "", extra: ["Location": "https://elsewhere.example/"]), head, "redirect")
        assertUntrusted(.json(201, body), head, "status not in contract for Head")
        assertUntrusted(.json(304, ""), head, "conditional")
        assertUntrusted(.json(200, body, media: "application/json; charset=utf-8"), head, "media parameters")
        assertUntrusted(.json(200, body, media: "text/html"), head, "media type")
        assertUntrusted(.json(200, "{\"state\":\"closed\",\"state\":\"active\"}"), head, "duplicate member")
        assertUntrusted(.json(200, Data(count: 16_385)), head, "oversize")
    }

    func testProblemContract() throws {
        let (p, retry) = try problem(.problem(404, code: "circlepost.resource_not_found"), head)
        XCTAssertEqual(p.code, "circlepost.resource_not_found")
        XCTAssertNil(retry)
        assertUntrusted(.problem(404, code: "circlepost.circle_closed"), head, "code not allowed for status")
        assertUntrusted(.problem(409, code: "circlepost.head_changed"), head, "status not allowed for Head")
        assertUntrusted(.json(404, #"{"type":"about:blank","title":"t","status":400,"code":"circlepost.resource_not_found"}"#,
                              media: "application/problem+json"), head, "status mismatch")
        assertUntrusted(.problem(404, code: "circlepost.resource_not_found", fields: #","unknown":1"#), head, "unknown member")
        assertUntrusted(.problem(404, code: "circlepost.resource_not_found", fields: #","head":"4""#), head, "cursor field on other code")
        assertUntrusted(.json(404, #"{"type":"about:blank","title":"t","status":404,"code":"circlepost.resource_not_found"}"#),
                        head, "problem with application/json")
        XCTAssertEqual(try problem(.problem(409, code: "circlepost.head_changed"), append).0.code, "circlepost.head_changed")
    }

    func testCursorExpired() throws {
        let body = try fixture("cursor-expired.json")
        let (p, _) = try problem(.json(410, body, media: "application/problem+json"), fetch)
        XCTAssertTrue(p.isCursorExpired)
        XCTAssertEqual(p.requestedCursor, 12)
        XCTAssertEqual(p.retentionFloor, 21)
        XCTAssertEqual(p.head, 47)
        assertUntrusted(.json(410, body, media: "application/problem+json"), append, "cursor_expired not allowed for Append")
        assertUntrusted(.problem(410, code: "circlepost.cursor_expired", fields: #","requestedCursor":"12""#), fetch, "partial cursor fields")
    }

    func testChallenge() throws {
        let challenge = ["WWW-Authenticate": #"CirclePost-Signature realm="circlepost-v1""#]
        XCTAssertEqual(try problem(.problem(401, code: "circlepost.authentication_failed", extra: challenge), head).0.status, 401)
        XCTAssertNoThrow(try problem(.problem(401, code: "circlepost.nonce_replayed", extra: ["WWW-Authenticate": #"circlepost-signature realm="circlepost-v1""#]), head))
        assertUntrusted(.problem(401, code: "circlepost.authentication_failed"), head, "401 without challenge")
        assertUntrusted(.problem(401, code: "circlepost.authentication_failed", extra: ["WWW-Authenticate": "Bearer"]), head, "bearer")
        assertUntrusted(.problem(401, code: "circlepost.authentication_failed", extra: ["WWW-Authenticate": #"CirclePost-Signature realm="other""#]), head, "realm")
        assertUntrusted(.problem(401, code: "circlepost.authentication_failed",
                                 extra: ["WWW-Authenticate": #"CirclePost-Signature realm="circlepost-v1", Basic"#]), head, "two challenges")
        assertUntrusted(.problem(403, code: "circlepost.member_not_authorized", extra: challenge), head, "challenge on 403")
    }

    func testRetryAfter() throws {
        XCTAssertEqual(try problem(.problem(429, code: "circlepost.rate_limited", extra: ["Retry-After": "17"]), head).1, 17)
        XCTAssertEqual(try problem(.problem(429, code: "circlepost.circle_capacity", extra: ["Retry-After": "3600"]), append).1, 3600)
        for bad in ["0", "07", "1.5", "Wed, 09 Dec 2026 10:00:00 GMT", " 5"] {
            assertUntrusted(.problem(429, code: "circlepost.rate_limited", extra: ["Retry-After": bad]), head, "Retry-After \(bad)")
        }
        assertUntrusted(.problem(429, code: "circlepost.rate_limited"), head, "429 without Retry-After")
        XCTAssertNil(try problem(.problem(503, code: "circlepost.delivery_service_unavailable"), head).1)
        XCTAssertEqual(try problem(.problem(503, code: "circlepost.delivery_service_unavailable", extra: ["Retry-After": "30"]), head).1, 30)
        assertUntrusted(.problem(503, code: "circlepost.delivery_service_unavailable", extra: ["Retry-After": "0"]), head, "503 zero")
    }

    func testResponseLimits() {
        XCTAssertEqual(ResponseValidator.responseLimit(for: fetch), 1_048_576)
        XCTAssertEqual(ResponseValidator.responseLimit(for: head), 16_384)
        XCTAssertEqual(ResponseValidator.responseLimit(for: append), 16_384)
    }
}
