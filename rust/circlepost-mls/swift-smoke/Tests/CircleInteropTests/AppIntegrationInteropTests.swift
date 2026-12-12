// S08: the app-facing CircleMember over real loopback HTTP against the CirclePost
// local reference provider harness. The authorization keys live in an
// AuthorizationKeyStore, the engine in its own SQLite file; the app process
// "dies" at the two dangerous points of a rotation (after Phase 1, and after
// the confirmation but before the key was promoted) and a fresh CircleMember
// over the reopened engine and the same store recovers. A rotation that
// expired while the app was away drops its key and the old key stays.
// Local interop evidence only; no conformance claim.
import CircleCore
import CircleFormation
import CircleMLS
import CircleSDK
import Foundation
import XCTest

final class AppIntegrationInteropTests: XCTestCase {
    func testCircleMemberRotatesRecoversAfterCrashesAndErasesItsKeys() async throws {
        let harness = try Harness.fromEnvironment()
        guard harness.control != nil else { throw XCTSkip("harness started without --control-port") }
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let members = try harness.formed(2, labels: ["Anna", "Ben"], dir: dir)
        let circle = try await harness.activate(members)
        let (a, b) = (members[0], members[1])
        let sb = try harness.session(b, circle)
        // Keys live under the FormationID, the session uses the pinned CircleID.
        let keys = InMemoryAuthorizationKeyStore()
        let formation = try FormationID(a.formationID)
        let clock = harness.clock

        /// The app starting up: the engine reopened from its file, the keys
        /// from the store, any interrupted rotation finished first.
        func launch() async throws -> (CircleMember, Bool) {
            let engine = try CircleMls.open(path: dir.appendingPathComponent("m0.sqlite").path)
            let member = CircleMember(engine: engine, client: try harness.client, memberID: a.credential.memberID,
                                      formationID: formation, circleID: circle, keys: keys, clock: { clock.now })
            let recovered = try await member.recover()
            return (member, recovered)
        }
        func says(_ member: CircleMember, _ text: String) async throws {
            guard case .accepted = try await member.session().send(Data(text.utf8)) else { return XCTFail("send \(text)") }
            _ = try await sb.pull()
            XCTAssertEqual(try plaintexts(sb).last, text)
        }

        // Formation hands over the key; a plain rotation promotes the new one.
        var (anna, recovered) = try await launch()
        XCTAssertFalse(recovered)
        try anna.adopt(formationKey: a.credential.key)
        try await says(anna, "Anna: Formationsschlüssel")
        let first = try await anna.rotateKey()
        XCTAssertNil(try keys.load(formationID: formation, slot: .pending))
        try await says(anna, "Anna: erste Rotation")
        do {
            _ = try await harness.client.head(circle, as: a.credential)
            XCTFail("the formation key still works")
        } catch let CirclePostError.problem(problem, _) {
            XCTAssertEqual(problem.code, "circlepost.authorization_key_inactive")
        }

        // Crash 1: after Phase 1. The provider restarts too.
        let second = CircleSDK.AuthorizationKey.generate()
        try keys.save(second, formationID: formation, slot: .pending)
        let phaseOne = try await harness.client.registerKeyRotation(
            circle, newKeyID: second.keyID, body: rotationBody(second), as: try anna.credential())
        XCTAssertEqual(phaseOne.state, .pending)
        XCTAssertEqual(phaseOne.oldKeyID, first.credential.key.keyID)
        try await harness.restartProvider()
        (anna, recovered) = try await launch()
        XCTAssertTrue(recovered)
        XCTAssertEqual(try anna.credential().key.keyID, second.keyID)
        XCTAssertNil(try keys.load(formationID: formation, slot: .pending))
        try await says(anna, "Anna: nach Absturz eins")

        // Crash 2: confirmed at the provider, killed before the promotion.
        let third = CircleSDK.AuthorizationKey.generate()
        let confirmed = try await anna.session().rotateAuthorizationKey(to: third) {
            try keys.save($0, formationID: formation, slot: .pending)
        }
        XCTAssertEqual(confirmed.key.keyID, third.keyID)
        XCTAssertEqual(try anna.credential().key.keyID, second.keyID, "not promoted yet")
        (anna, recovered) = try await launch()
        XCTAssertTrue(recovered, "Phase 1 with the retired key is refused; the confirmed retry replays")
        XCTAssertEqual(try anna.credential().key.keyID, third.keyID)
        XCTAssertNil(try keys.load(formationID: formation, slot: .pending))
        try await says(anna, "Anna: nach Absturz zwei")

        // Away for more than an hour after Phase 1: the rotation expired.
        let spent = CircleSDK.AuthorizationKey.generate()
        try keys.save(spent, formationID: formation, slot: .pending)
        _ = try await harness.client.registerKeyRotation(
            circle, newKeyID: spent.keyID, body: rotationBody(spent), as: try anna.credential())
        try await harness.advanceClock(by: 3600)
        do {
            _ = try await launch()
            XCTFail("an expired rotation recovered")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .rotationExpired(newKeyID: spent.keyID.text))
        }
        XCTAssertNil(try keys.load(formationID: formation, slot: .pending), "the spent key is dropped")
        (anna, recovered) = try await launch()
        XCTAssertFalse(recovered)
        XCTAssertEqual(try anna.credential().key.keyID, third.keyID)
        try await says(anna, "Anna: alter Schlüssel gilt weiter")

        // Leave, then erase: the engine state and both key slots go.
        _ = try await anna.session().pull()
        guard case .left = try await anna.leave() else { return XCTFail("leave") }
        try anna.erase()
        XCTAssertEqual(try anna.engine.status(circleId: circle.text).phase, .erased)
        for slot in AuthorizationKeySlot.allCases {
            XCTAssertNil(try keys.load(formationID: formation, slot: slot))
        }
    }
}

private func rotationBody(_ key: CircleSDK.AuthorizationKey) -> Data {
    Data(#"{"algorithm":"ed25519","publicKey":"\#(key.publicKeyBase64URL)"}"#.utf8)
}
