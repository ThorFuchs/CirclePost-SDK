// The shared boundary values of CP-E09 (`wire-boundaries.json`) against the
// value types this module parses itself. Everything a Delivery Service
// answers is read by the Rust core, whose tests cover the other groups.
import Foundation
import XCTest
import CirclePost

final class BoundaryTests: XCTestCase {
    private func cases(_ group: String) throws -> [[String: Any]] {
        let all = try XCTUnwrap(try JSONSerialization.jsonObject(with: fixture("wire-boundaries.json")) as? [String: Any])
        let cases = try XCTUnwrap(all[group] as? [[String: Any]])
        XCTAssertFalse(cases.isEmpty)
        return cases
    }

    func testDecimalStrings() throws {
        for c in try cases("decimalStrings") {
            let text = try XCTUnwrap(c["text"] as? String)
            let value = try? CanonicalDecimal.parse(text)
            XCTAssertEqual(value != nil, c["cursor"] as? Bool, "\(c["id"] ?? "")")
            if let value { XCTAssertEqual(CanonicalDecimal.format(value), text) }
        }
    }

    func testJSONIntegers() throws {
        for c in try cases("jsonIntegers") {
            let token = try XCTUnwrap(c["token"] as? String)
            XCTAssertEqual((try? StrictJSON.parse(Data("{\"v\":\(token)}".utf8))) != nil, c["integer"] as? Bool, token)
            XCTAssertEqual((try? MessageID("m1.\(token).AAAAAAAAAAAAAAAAAAAAAA")) != nil, c["utcSecond"] as? Bool, token)
        }
    }

    /// The form only; the clock tolerance is the Delivery Service's.
    func testMessageIDs() throws {
        for c in try cases("messageIDs") {
            let id = try XCTUnwrap(c["id"] as? String)
            let accepted = c["status"] as? Int != 400 || id == "too-far-future"
            XCTAssertEqual((try? MessageID(try XCTUnwrap(c["messageID"] as? String))) != nil, accepted, id)
        }
    }
}
