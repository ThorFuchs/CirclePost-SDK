import Crypto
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
        let caps = try CirclePostResponse.decode(Capabilities.self, from: fixture("capabilities-core.json"))
        XCTAssertNil(caps.push)
        XCTAssertEqual(caps.supportedOptionalFeatures, [])
        XCTAssertEqual(caps.pinnedOffer.retentionSeconds, 7_776_000)
        XCTAssertEqual(caps.pinnedOffer.dataRequestsPerMemberPerMinute, 60)
        XCTAssertEqual(caps.maxLiveCircles, 100)
    }

    func testCapabilitiesPush() throws {
        let caps = try CirclePostResponse.decode(Capabilities.self, from: fixture("capabilities-push.json"))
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
            ("namespace zero", { $0["namespaceCapacity"] = ["maxLiveCircles": 0] }),
            // draft.22 (E04): no lifetime CircleID ceiling any more.
            ("lifetime ceiling", { $0["namespaceCapacity"] = ["maxLiveCircles": 100, "maxLifetimeCircleIDs": 10_000] }),
            ("draft.21 edition", { $0["version"] = "0.1.0-draft.21" }),
            ("draft.20 edition", { $0["version"] = "0.1.0-draft.20" }),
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

    /// A valid CP-CA-001 §2 object; the "DER" is opaque to the SDK, only
    /// tokenKeyID = SHA-256(DER) is checked.
    static func clientAdmission(_ change: (inout [String: Any]) -> Void = { _ in }) -> [String: Any] {
        let der = Data((0..<294).map { UInt8($0 % 251) })
        let id = Base64URL.encode(Data(SHA256.hash(data: der)))
        var o: [String: Any] = [
            "profile": "circlepost-client-admission-v1",
            "required": ["provision"],
            "attesters": ["apple-app-attest", "enrollment-token"],
            "tokenType": 2,
            "issuerKeys": [["tokenKeyID": id, "publicKey": Base64URL.encode(der), "notAfter": 1_767_225_600]],
            "issuance": ["maxTokensPerRequest": 8, "tokensPerCredentialPerDay": 20, "requestsPerMinute": 600],
            "newCirclesPerHour": 1000,
        ]
        change(&o)
        return o
    }

    func testClientAdmissionIsParsedNotUsed() throws {
        let caps = try Capabilities(json: mutate("capabilities-core.json") {
            $0["supportedOptionalFeatures"] = ["client-admission"]
            $0["clientAdmission"] = Self.clientAdmission()
        })
        let admission = try XCTUnwrap(caps.clientAdmission)
        XCTAssertEqual(admission.required, ["provision"])
        XCTAssertFalse(admission.requiredForActivation)
        XCTAssertEqual(admission.attesters, ["apple-app-attest", "enrollment-token"])
        XCTAssertEqual(admission.issuerKeys.count, 1)
        XCTAssertEqual(admission.newCirclesPerHour, 1000)
        XCTAssertNil(try CirclePostResponse.decode(Capabilities.self, from: fixture("capabilities-core.json")).clientAdmission)
        let both = try Capabilities(json: mutate("capabilities-core.json") {
            $0["supportedOptionalFeatures"] = ["client-admission"]
            $0["clientAdmission"] = Self.clientAdmission { $0["required"] = ["provision", "activation"] }
        })
        XCTAssertEqual(both.clientAdmission?.requiredForActivation, true)

        let bad: [(String, (inout [String: Any]) -> Void)] = [
            ("profile", { $0["profile"] = "cda-client-admission-v2" }),
            ("required activation only", { $0["required"] = ["activation"] }),
            ("required order", { $0["required"] = ["activation", "provision"] }),
            ("no attester", { $0["attesters"] = [String]() }),
            ("unknown attester", { $0["attesters"] = ["play-integrity"] }),
            ("duplicate attester", { $0["attesters"] = ["enrollment-token", "enrollment-token"] }),
            ("token type", { $0["tokenType"] = 1 }),
            ("no key", { $0["issuerKeys"] = [[String: Any]]() }),
            ("key id", { o in
                var k = (o["issuerKeys"] as! [[String: Any]])[0]; k["tokenKeyID"] = String(repeating: "A", count: 43); o["issuerKeys"] = [k]
            }),
            ("three keys", { o in let k = (o["issuerKeys"] as! [[String: Any]])[0]; o["issuerKeys"] = [k, k, k] }),
            ("key order", { o in
                var a = (o["issuerKeys"] as! [[String: Any]])[0], b = a
                a["notAfter"] = 1_767_225_601; b["notAfter"] = 1_767_225_600; o["issuerKeys"] = [a, b]
            }),
            ("issuance zero", { $0["issuance"] = ["maxTokensPerRequest": 0, "tokensPerCredentialPerDay": 20, "requestsPerMinute": 600] }),
            ("circles per hour", { $0["newCirclesPerHour"] = 0 }),
            ("unknown member", { $0["extra"] = true }),
        ]
        for (label, change) in bad {
            XCTAssertThrowsError(try Capabilities(json: mutate("capabilities-core.json") {
                $0["supportedOptionalFeatures"] = ["client-admission"]
                $0["clientAdmission"] = Self.clientAdmission(change)
            }), label)
        }
        // Present exactly when the optional name is advertised.
        XCTAssertThrowsError(try Capabilities(json: mutate("capabilities-core.json") { $0["supportedOptionalFeatures"] = ["client-admission"] }))
        XCTAssertThrowsError(try Capabilities(json: mutate("capabilities-core.json") { $0["clientAdmission"] = Self.clientAdmission() }))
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
