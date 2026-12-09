import Foundation
import XCTest
@testable import CircleSDK

final class ModelTests: XCTestCase {
    func mutate(_ name: String, _ change: (inout [String: Any]) -> Void) throws -> JSONValue {
        var object = try XCTUnwrap(JSONSerialization.jsonObject(with: fixture(name)) as? [String: Any])
        change(&object)
        return try StrictJSON.parse(JSONSerialization.data(withJSONObject: object))
    }

    func testCapabilitiesCore() throws {
        let caps = try CDAResponse.decode(Capabilities.self, from: fixture("capabilities-core.json"))
        XCTAssertNil(caps.push)
        XCTAssertEqual(caps.supportedOptionalFeatures, [])
        XCTAssertEqual(caps.pinnedOffer.retentionSeconds, 7_776_000)
        XCTAssertEqual(caps.pinnedOffer.dataRequestsPerMemberPerMinute, 60)
        XCTAssertEqual(caps.maxLiveCircles, 100)
    }

    func testCapabilitiesPush() throws {
        let caps = try CDAResponse.decode(Capabilities.self, from: fixture("capabilities-push.json"))
        XCTAssertEqual(caps.push?.platforms, ["apns", "fcm"])
        XCTAssertEqual(caps.push?.modes, ["generic-alert", "background-wakeup"])
    }

    func testCapabilitiesIncompatible() throws {
        func limits(_ o: inout [String: Any], _ key: String, _ value: Any) {
            var l = o["limits"] as! [String: Any]; l[key] = value; o["limits"] = l
        }
        func retention(_ o: inout [String: Any], _ key: String, _ value: Any) {
            var r = o["retention"] as! [String: Any]; r[key] = value; o["retention"] = r
        }
        let cases: [(String, (inout [String: Any]) -> Void)] = [
            ("older edition", { $0["version"] = "0.1.0-draft.19" }),
            ("release edition", { $0["version"] = "1.0.0" }),
            ("fixed limit", { limits(&$0, "maxMembers", 9) }),
            ("page size", { limits(&$0, "maxPageSize", 200) }),
            ("retention too short", { limits(&$0, "minimumRetentionSeconds", 86_460); retention(&$0, "minimumSeconds", 86_460); retention(&$0, "maximumSeconds", 86_460) }),
            ("retention mismatch", { retention(&$0, "maximumSeconds", 86_461) }),
            ("first admission", { retention(&$0, "firstAdmissionSeconds", 3_600) }),
            ("rate envelope", { limits(&$0, "dataRequestsPerMemberPerMinute", 187_649_984_473_769); limits(&$0, "controlRequestsPerMemberPerMinute", 187_649_984_473_769) }),
            ("unknown limit", { limits(&$0, "maxCircles", 1) }),
            ("welcome", { $0["welcomeDelivery"] = ["supported": true] }),
            ("missing core feature", { $0["supportedCoreFeatures"] = Array(($0["supportedCoreFeatures"] as! [String]).dropLast()) }),
            ("receipt feature", { $0["supportedOptionalFeatures"] = ["read-receipts"] }),
            ("optional overlaps core", { $0["supportedOptionalFeatures"] = ["ordered-log"] }),
            ("push name without push", { $0["supportedOptionalFeatures"] = ["push"] }),
            ("negative push with fields", { $0["push"] = ["supported": false, "modes": ["generic-alert"]] }),
            ("formation profile", { $0["formationProfiles"] = ["cda-formation-v0"] }),
            ("namespace", { $0["namespaceCapacity"] = ["maxLiveCircles": 11, "maxLifetimeCircleIDs": 10] }),
            ("deliveryReceipts", { $0["deliveryReceipts"] = ["supported": false] }),
        ]
        for (label, change) in cases {
            XCTAssertThrowsError(try Capabilities(json: mutate("capabilities-core.json", change)), label)
        }
        // Positive Push without the `push` optional name is also incompatible.
        XCTAssertThrowsError(try Capabilities(json: mutate("capabilities-push.json") { $0["supportedOptionalFeatures"] = [] }))
        XCTAssertThrowsError(try Capabilities(json: mutate("capabilities-push.json") { o in
            var p = o["push"] as! [String: Any]; p["platforms"] = ["apns", "apns"]; o["push"] = p
        }), "duplicate platform")
        // An unknown, non-prohibited optional feature may be ignored.
        XCTAssertNoThrow(try Capabilities(json: mutate("capabilities-core.json") { $0["supportedOptionalFeatures"] = ["future-thing"] }))
    }

    func testCircleStatus() throws {
        let valid: [String: Any] = [
            "circleID": "AAECAwQFBgcICQoLDA0ODw", "state": "pending", "rosterCommitment": String(repeating: "A", count: 43),
            "rosterSize": 3, "confirmationsReceived": 1, "formationID": "EBESExQVFhcYGRobHB0eHw",
            "expiresAt": 1_796_126_400, "formationOutcome": "pending",
        ]
        func status(_ change: (inout [String: Any]) -> Void = { _ in }) throws -> CircleStatus {
            var o = valid; change(&o)
            return try CircleStatus(json: StrictJSON.parse(JSONSerialization.data(withJSONObject: o)))
        }
        XCTAssertEqual(try status().rosterCommitment.count, 32)
        XCTAssertNoThrow(try status { $0["state"] = "closed"; $0["formationOutcome"] = "expired" })
        XCTAssertThrowsError(try status { $0["state"] = "active" }, "active must be activated")
        XCTAssertThrowsError(try status { $0["state"] = "closed" }, "closed cannot be pending")
        XCTAssertThrowsError(try status { $0["rosterSize"] = 1 })
        XCTAssertThrowsError(try status { $0["confirmationsReceived"] = 4 })
        XCTAssertThrowsError(try status { $0["rosterCommitment"] = String(repeating: "A", count: 42) + "B" }, "noncanonical")
    }

    func testRotationStatus() throws {
        let base: [String: Any] = [
            "memberID": "EBESExQVFhcYGRobHB0eHw", "oldKeyID": "AAECAwQFBgcICQoLDA0ODw", "newKeyID": "MDEyMzQ1Njc4OTo7PD0-Pw",
            "state": "confirmed", "createdAt": "2026-11-30T12:00:00Z", "expiresAt": "2026-11-30T12:05:00Z",
            "confirmedAt": "2026-11-30T12:02:00Z",
        ]
        func status(_ change: (inout [String: Any]) -> Void = { _ in }) throws -> AuthorizationKeyRotationStatus {
            var o = base; change(&o)
            return try AuthorizationKeyRotationStatus(json: StrictJSON.parse(JSONSerialization.data(withJSONObject: o)))
        }
        XCTAssertEqual(try status().state, .confirmed)
        XCTAssertThrowsError(try status { $0["confirmedAt"] = nil }, "confirmed requires confirmedAt")
        XCTAssertThrowsError(try status { $0["state"] = "pending" }, "pending forbids confirmedAt")
        XCTAssertThrowsError(try status { $0["createdAt"] = "2026-02-30T12:00:00Z" }, "impossible date")
    }

    func testUTCTimestamp() {
        XCTAssertEqual(UTCTimestamp.unixSeconds("1970-01-01T00:00:00Z"), 0)
        XCTAssertEqual(UTCTimestamp.unixSeconds("2026-11-30T12:00:00Z"), 1_796_040_000)
        XCTAssertEqual(UTCTimestamp.unixSeconds("9999-12-31T23:59:59Z"), 253_402_300_799)
        XCTAssertEqual(UTCTimestamp.unixSeconds("2024-02-29T00:00:00Z"), 1_709_164_800)
        for bad in ["2023-02-29T00:00:00Z", "2100-02-29T00:00:00Z", "2026-12-09T24:00:00Z", "2026-12-09T23:59:60Z",
                    "2026-12-09t10:00:00Z", "2026-12-09T10:00:00+00:00", "2026-12-09T10:00:00.5Z", "1969-12-31T23:59:59Z",
                    "2026-13-01T00:00:00Z", "2026-04-31T00:00:00Z"] {
            XCTAssertNil(UTCTimestamp.unixSeconds(bad), bad)
        }
    }
}
