// CircleMember (S08) against the in-process FakeProvider: the authorization
// key lifecycle through an AuthorizationKeyStore — rotation promotes only
// once confirmed, `recover()` finishes a rotation interrupted after Phase 1
// or after confirmation, an expired rotation drops its key, and erasing the
// Circle deletes its keys. Also the engine's storage directory.
import CircleCore
import CircleFormation
import CircleMLS
import CircleSDK
import Foundation
import XCTest

extension FormationProviderDriverTests {
    private func member(_ session: CircleSession, _ keys: any AuthorizationKeyStore) throws -> CircleMember {
        let member = CircleMember(engine: session.engine, client: session.client, memberID: session.credential.memberID,
                                  circleID: session.circleID, keys: keys)
        try member.adopt(formationKey: session.credential.key)
        return member
    }

    func testAuthorizationKeysSurviveTheirStorageForm() throws {
        let key = CircleSDK.AuthorizationKey.generate()
        let copy = try CircleSDK.AuthorizationKey(storageRepresentation: key.storageRepresentation)
        XCTAssertEqual(copy.keyID, key.keyID)
        XCTAssertEqual(copy.publicKeyBase64URL, key.publicKeyBase64URL)
        XCTAssertThrowsError(try CircleSDK.AuthorizationKey(storageRepresentation: key.storageRepresentation.dropLast()))

        let store = InMemoryAuthorizationKeyStore()
        let circle = try CircleID("AAECAwQFBgcICQoLDA0ODw")
        XCTAssertNil(try store.load(circleID: circle, slot: .active))
        try store.save(key, circleID: circle, slot: .active)
        XCTAssertEqual(try store.load(circleID: circle, slot: .active)?.keyID, key.keyID)
        XCTAssertNil(try store.load(circleID: circle, slot: .pending))
        try store.delete(circleID: circle, slot: .active)
        try store.delete(circleID: circle, slot: .active)
        XCTAssertNil(try store.load(circleID: circle, slot: .active))
    }

    func testRotateKeyPromotesTheConfirmedKeyAndTheOldKeyIsRetired() async throws {
        let (sa, _, _, _, provider) = try await activated()
        let keys = InMemoryAuthorizationKeyStore()
        let a = try member(sa, keys)
        let recovered = try await a.recover()
        XCTAssertFalse(recovered, "nothing pending")
        let old = sa.credential.key.keyID
        let rotated = try await a.rotateKey()
        let active = try XCTUnwrap(try keys.load(circleID: a.circleID, slot: .active))
        XCTAssertNotEqual(active.keyID, old)
        XCTAssertEqual(rotated.credential.key.keyID, active.keyID)
        XCTAssertNil(try keys.load(circleID: a.circleID, slot: .pending))
        XCTAssertEqual(provider.rotations(a.circleID.text), [active.keyID.text: true])

        guard case .accepted = try await a.session().send(Data("neu".utf8)) else { return XCTFail("send with the new key") }
        do {
            _ = try await sa.pull()
            XCTFail("the old key is retired")
        } catch let CDAError.problem(problem, _) {
            XCTAssertEqual(problem.code, "cda.authorization_key_inactive")
        }
    }

    func testRecoverFinishesARotationInterruptedAfterPhaseOne() async throws {
        let (sa, _, _, _, provider) = try await activated()
        let keys = InMemoryAuthorizationKeyStore()
        let a = try member(sa, keys)
        // The app stored the new key and registered it, then was killed.
        let next = CircleSDK.AuthorizationKey.generate()
        try keys.save(next, circleID: a.circleID, slot: .pending)
        let body = Data(#"{"algorithm":"ed25519","publicKey":"\#(next.publicKeyBase64URL)"}"#.utf8)
        _ = try await sa.client.registerKeyRotation(sa.circleID, newKeyID: next.keyID, body: body, as: sa.credential)
        XCTAssertEqual(provider.rotations(a.circleID.text), [next.keyID.text: false])

        // A fresh process: a new CircleMember over the same store.
        let restarted = CircleMember(engine: sa.engine, client: sa.client, memberID: a.memberID, circleID: a.circleID, keys: keys)
        let recovered = try await restarted.recover()
        XCTAssertTrue(recovered)
        XCTAssertEqual(try keys.load(circleID: a.circleID, slot: .active)?.keyID, next.keyID)
        XCTAssertNil(try keys.load(circleID: a.circleID, slot: .pending))
        XCTAssertEqual(provider.rotations(a.circleID.text), [next.keyID.text: true])
        let again = try await restarted.recover()
        XCTAssertFalse(again)
    }

    func testRecoverSettlesARotationConfirmedBeforeTheKeyWasPromoted() async throws {
        let (sa, _, _, _, provider) = try await activated()
        let keys = InMemoryAuthorizationKeyStore()
        let a = try member(sa, keys)
        // Confirmed at the provider, killed before the active slot changed.
        let next = CircleSDK.AuthorizationKey.generate()
        _ = try await sa.rotateAuthorizationKey(to: next) { try keys.save($0, circleID: a.circleID, slot: .pending) }
        XCTAssertEqual(try keys.load(circleID: a.circleID, slot: .active)?.keyID, sa.credential.key.keyID)

        // Phase 1 with the retired key is refused; the confirmed retry replays.
        let recovered = try await a.recover()
        XCTAssertTrue(recovered)
        XCTAssertEqual(try keys.load(circleID: a.circleID, slot: .active)?.keyID, next.keyID)
        XCTAssertNil(try keys.load(circleID: a.circleID, slot: .pending))
        XCTAssertEqual(provider.seen.suffix(2).map(\.method), ["PUT", "POST"])
        guard case .accepted = try await a.session().send(Data("weiter".utf8)) else { return XCTFail("send after recovery") }
    }

    func testAnExpiredRotationDropsThePendingKeyAndKeepsTheActiveOne() async throws {
        let (sa, _, _, _, provider) = try await activated()
        let keys = InMemoryAuthorizationKeyStore()
        let a = try member(sa, keys)
        let spent = CircleSDK.AuthorizationKey.generate()
        try keys.save(spent, circleID: a.circleID, slot: .pending)
        provider.script = [
            FakeProvider.problem(409, "cda.authorization_key_rotation_conflict"),
            FakeProvider.problem(410, "cda.authorization_key_rotation_expired"),
        ]
        do {
            try await a.recover()
            XCTFail("expired rotation recovered")
        } catch let error as CircleSessionError {
            XCTAssertEqual(error, .rotationExpired(newKeyID: spent.keyID.text))
        }
        XCTAssertNil(try keys.load(circleID: a.circleID, slot: .pending))
        XCTAssertEqual(try keys.load(circleID: a.circleID, slot: .active)?.keyID, sa.credential.key.keyID)
        // A later rotation starts over with a fresh key.
        let rotated = try await a.rotateKey()
        XCTAssertNotEqual(rotated.credential.key.keyID, spent.keyID)
    }

    func testEraseDeletesTheCirclesKeys() async throws {
        let (sa, _, _, _, _) = try await activated()
        let keys = InMemoryAuthorizationKeyStore()
        let a = try member(sa, keys)
        try keys.save(.generate(), circleID: a.circleID, slot: .pending)
        try a.erase(abandon: true)
        XCTAssertEqual(try sa.engine.status(circleId: a.circleID.text).phase, .erased)
        for slot in AuthorizationKeySlot.allCases {
            XCTAssertNil(try keys.load(circleID: a.circleID, slot: slot))
        }
        XCTAssertThrowsError(try a.session()) { XCTAssertEqual($0 as? CircleMemberError, .noAuthorizationKey) }
    }

    func testTheEngineOpensInItsOwnDirectoryExcludedFromBackup() throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("circle-storage-\(UUID().uuidString)", isDirectory: true)
            .appendingPathComponent("Circle", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory.deletingLastPathComponent()) }
        _ = try CircleStorage.openEngine(in: directory)
        XCTAssertTrue(FileManager.default.fileExists(atPath: directory.appendingPathComponent(CircleStorage.databaseName).path))
        _ = try CircleStorage.openEngine(in: directory) // reopens
        #if canImport(Darwin)
        XCTAssertTrue(try CircleStorage.isExcludedFromBackup(directory))
        #endif
        #if os(iOS) && !targetEnvironment(simulator)
        // The simulator has no data protection and reports no class.
        let attributes = try FileManager.default.attributesOfItem(atPath: directory.appendingPathComponent(CircleStorage.databaseName).path)
        XCTAssertEqual(attributes[.protectionKey] as? FileProtectionType, CircleStorage.protection)
        #endif
    }

    #if canImport(Security)
    func testTheKeychainStoreKeepsKeysPerCircleAndSlot() throws {
        let store = KeychainAuthorizationKeyStore(service: "org.circle.sdk.tests.\(UUID().uuidString)")
        let circle = try CircleID("AAECAwQFBgcICQoLDA0ODw")
        let key = CircleSDK.AuthorizationKey.generate()
        do {
            try store.save(key, circleID: circle, slot: .active)
        } catch AuthorizationKeyStoreError.keychain(-34018) {
            throw XCTSkip("no keychain entitlement in this test host (errSecMissingEntitlement)")
        }
        defer { for slot in AuthorizationKeySlot.allCases { try? store.delete(circleID: circle, slot: slot) } }
        XCTAssertEqual(try store.load(circleID: circle, slot: .active)?.keyID, key.keyID)
        XCTAssertNil(try store.load(circleID: circle, slot: .pending))
        let next = CircleSDK.AuthorizationKey.generate()
        try store.save(next, circleID: circle, slot: .active) // update in place
        XCTAssertEqual(try store.load(circleID: circle, slot: .active)?.keyID, next.keyID)
        try store.delete(circleID: circle, slot: .active)
        try store.delete(circleID: circle, slot: .active)
        XCTAssertNil(try store.load(circleID: circle, slot: .active))
    }
    #endif
}
