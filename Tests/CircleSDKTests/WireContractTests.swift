import Foundation
import XCTest
@testable import CircleSDK

final class WireContractTests: XCTestCase {
    static let allOperations: [CDAOperation] = {
        let c = try! CircleID("AAECAwQFBgcICQoLDA0ODw")
        let m = try! MemberID("EBESExQVFhcYGRobHB0eHw")
        let k = try! KeyID("MDEyMzQ1Njc4OTo7PD0-Pw")
        let id = try! MessageID("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA")
        return [
            .getCapabilities, .provisionCircle(c, body: Data("{}".utf8)), .confirmCircleActivation(c, body: Data("{}".utf8)),
            .getCircleHead(c), .appendMessage(c, atHead: 0, messageID: id, payload: Data([1])),
            .fetchMessages(c, after: 0, limit: nil), .leaveCircle(c),
            .registerPushSubscription(c, subscriptionID: k, body: Data("{}".utf8)), .unregisterPushSubscription(c, subscriptionID: k),
            .registerAuthorizationKeyRotation(c, memberID: m, newKeyID: k, body: Data("{}".utf8)),
            .confirmAuthorizationKeyRotation(c, memberID: m, newKeyID: k), .abortCircleFormation(c, body: Data("{}".utf8)),
        ]
    }()

    /// The generated table equals the F1 wire-contract.json fixture exactly.
    func testGeneratedTableMatchesFixture() throws {
        let json = try StrictJSON.parse(fixture("wire-contract.json"))
        guard case let .string(edition)? = json["edition"] else { return XCTFail("edition") }
        XCTAssertEqual(edition, WireContract.edition)
        XCTAssertEqual(edition, CDAEdition.current)
        XCTAssertEqual(json["maxPageResponseBytes"], .integer(UInt64(WireContract.maxPageResponseBytes)))
        XCTAssertEqual(json["maxOtherResponseBytes"], .integer(UInt64(WireContract.maxOtherResponseBytes)))
        XCTAssertEqual(json["maxResponseHeaderBytes"], .integer(UInt64(WireContract.maxResponseHeaderBytes)))
        XCTAssertEqual(json["requiredCoreFeatures"], .array(WireContract.requiredCoreFeatures.map(JSONValue.string)))
        guard case let .array(ops)? = json["operations"] else { return XCTFail("operations") }
        XCTAssertEqual(ops.count, 12)
        XCTAssertEqual(WireContract.operations.count, 12)
        for op in ops {
            guard case let .string(id)? = op["id"], let c = WireContract.operations[id] else { return XCTFail("op") }
            XCTAssertEqual(op["method"], .string(c.method))
            XCTAssertEqual(op["path"], .string(c.path))
            XCTAssertEqual(op["request"]?["media"], c.requestMedia.map(JSONValue.string) ?? .null)
            guard case let .object(responses)? = op["responses"] else { return XCTFail("responses") }
            XCTAssertEqual(Set(responses.keys.compactMap(Int.init)), Set(c.responses.keys), id)
            for (status, r) in responses {
                let expected = try XCTUnwrap(c.responses[Int(status)!])
                XCTAssertEqual(r["media"], expected.media.map(JSONValue.string) ?? .null, "\(id) \(status)")
                XCTAssertEqual(r["schema"], expected.schema.map(JSONValue.string) ?? .null, "\(id) \(status)")
                guard case let .array(codes)? = r["codes"] else { return XCTFail("codes") }
                XCTAssertEqual(Set(codes.compactMap { if case let .string(s) = $0 { s } else { nil } }), expected.codes)
            }
        }
    }

    func testOperationsMapToContract() throws {
        XCTAssertEqual(Set(Self.allOperations.map(\.operationID)), Set(WireContract.operations.keys))
        for op in Self.allOperations {
            XCTAssertEqual(op.method, op.contract.method, op.operationID)
            XCTAssertEqual(op.content.mediaType, op.contract.requestMedia, op.operationID)
            // The concrete target instantiates the contract's path template.
            let template = op.contract.path.replacing(/\{[A-Za-z]+\}/, with: "[A-Za-z0-9_-]{22}")
            XCTAssertNotNil(try op.target().path.wholeMatch(of: Regex("^" + template + "$")), op.operationID)
        }
    }
}
