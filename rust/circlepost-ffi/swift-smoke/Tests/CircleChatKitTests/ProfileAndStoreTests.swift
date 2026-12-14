import CircleChatKit
@testable import CircleChatSQLite
import CirclePost
import SQLiteSwift
import Foundation
import XCTest

final class LocalProfileTests: XCTestCase {
    func testCreateFindRenameAndPermissions() throws {
        let dir = try temporaryDirectory()
        let registry = try ProfileRegistry(root: dir.appendingPathComponent("profiles"))
        let anna = try registry.create(name: "Anna")
        let work = try registry.create(name: " Anna Arbeit ")
        XCTAssertEqual(work.name, "Anna Arbeit")
        XCTAssertNotEqual(anna.id, work.id)
        XCTAssertEqual(anna.id.count, 22)
        XCTAssertNotNil(anna.id.range(of: "^[A-Za-z0-9_-]{22}$", options: .regularExpression))
        XCTAssertEqual(try registry.profiles().map { $0.name }, ["Anna", "Anna Arbeit"])
        XCTAssertEqual(try registry.find("Anna").id, anna.id)
        XCTAssertEqual(try registry.find(work.id).name, "Anna Arbeit")
        XCTAssertThrowsError(try registry.find("Ben")) { XCTAssertEqual($0 as? ProfileError, .unknown("Ben")) }
        XCTAssertThrowsError(try registry.create(name: "  ")) { XCTAssertEqual($0 as? ProfileError, .invalidName("")) }
        _ = try registry.create(name: "Anna Arbeit")
        XCTAssertThrowsError(try registry.find("Anna Arbeit")) { XCTAssertEqual($0 as? ProfileError, .invalidName("Anna Arbeit")) }

        // LP-13: renaming keeps the ProfileID and the directory.
        let renamed = try registry.rename(anna.id, to: "Anna privat")
        XCTAssertEqual(renamed.id, anna.id)
        XCTAssertEqual(try registry.find("Anna privat").id, anna.id)

        // LP-6, LP-7: key namespace from the ID; private modes.
        XCTAssertEqual(anna.keyNamespace(), "org.circle.chat.\(anna.id)")
        let mode = { (url: URL) in (try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? NSNumber)?.intValue }
        XCTAssertEqual(try mode(registry.root), 0o700)
        XCTAssertEqual(try mode(registry.directory(of: anna.id)), 0o700)
        XCTAssertEqual(try mode(registry.root.appendingPathComponent("profiles.json")), 0o600)
    }

    func testOneWriterPerProfileDifferentProfilesInParallel() throws {
        let dir = try temporaryDirectory()
        let registry = try ProfileRegistry(root: dir)
        let anna = try registry.create(name: "Anna")
        let ben = try registry.create(name: "Ben")
        let first = try registry.open(anna.id)
        // LP-8: a second handle (here: same process) fails at once.
        XCTAssertThrowsError(try registry.open(anna.id)) { XCTAssertEqual($0 as? ProfileError, .inUse(anna.id)) }
        // LP-9: another profile opens in parallel.
        let other = try registry.open(ben.id)
        // An open profile cannot be deleted.
        XCTAssertThrowsError(try registry.delete(anna.id) { _ in XCTFail("keys erased while open") })
        first.close()
        // LP-10: released; the lock file left behind does not block.
        XCTAssertTrue(FileManager.default.fileExists(atPath: registry.directory(of: anna.id).appendingPathComponent("lock").path))
        let again = try registry.open(anna.id)
        again.close()
        other.close()
    }

    func testLockIsReleasedWhenTheHandleGoesAway() throws {
        let dir = try temporaryDirectory()
        let registry = try ProfileRegistry(root: dir)
        let anna = try registry.create(name: "Anna")
        do { _ = try registry.open(anna.id) }  // dropped without close
        try registry.open(anna.id).close()
    }

    func testDeleteErasesDirectoryAndKeys() throws {
        let dir = try temporaryDirectory()
        let registry = try ProfileRegistry(root: dir)
        let anna = try registry.create(name: "Anna")
        let ben = try registry.create(name: "Ben")
        let keys = try FileAuthorizationKeyStore(directory: registry.directory(of: anna.id).appendingPathComponent("keys"))
        let formation = try FormationID("AAAAAAAAAAAAAAAAAAAAAA")
        try keys.save(AuthorizationKey.generate(), formationID: formation, slot: .active)
        var erased: [String] = []
        try registry.delete(anna.id) { profile in
            erased.append(profile.id)
            try keys.deleteAll()
        }
        XCTAssertEqual(erased, [anna.id])
        XCTAssertFalse(FileManager.default.fileExists(atPath: registry.directory(of: anna.id).path))
        XCTAssertEqual(try registry.profiles().map { $0.id }, [ben.id])
        XCTAssertThrowsError(try registry.open(anna.id)) { XCTAssertEqual($0 as? ProfileError, .unknown(anna.id)) }
    }

    func testFileKeyStore() throws {
        let dir = try temporaryDirectory()
        let keys = try FileAuthorizationKeyStore(directory: dir.appendingPathComponent("keys"))
        // Keys are kept per membership under its FormationID (the CircleID
        // is not known when the formation key must already be durable).
        let circle = try FormationID("AAAAAAAAAAAAAAAAAAAAAA")
        XCTAssertNil(try keys.load(formationID: circle, slot: .active))
        let first = AuthorizationKey.generate(), second = AuthorizationKey.generate()
        try keys.save(first, formationID: circle, slot: .active)
        try keys.save(second, formationID: circle, slot: .pending)
        XCTAssertEqual(try keys.load(formationID: circle, slot: .active)?.storageRepresentation, first.storageRepresentation)
        try keys.save(second, formationID: circle, slot: .active)
        XCTAssertEqual(try keys.load(formationID: circle, slot: .active)?.storageRepresentation, second.storageRepresentation)
        let file = keys.directory.appendingPathComponent("\(circle.text).active.key")
        let mode = (try FileManager.default.attributesOfItem(atPath: file.path)[.posixPermissions] as? NSNumber)?.intValue
        XCTAssertEqual(mode, 0o600)
        // A fresh store on the same directory reads the same key.
        let reopened = try FileAuthorizationKeyStore(directory: keys.directory)
        XCTAssertEqual(try reopened.load(formationID: circle, slot: .pending)?.storageRepresentation, second.storageRepresentation)
        try keys.delete(formationID: circle, slot: .pending)
        XCTAssertNil(try keys.load(formationID: circle, slot: .pending))
        try keys.deleteAll()
        XCTAssertNil(try keys.load(formationID: circle, slot: .active))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: keys.directory.path), [])
    }
}

/// The same contract, run against every ChatStore.
final class ChatStoreContractTests: XCTestCase {
    func testJSONArchive() async throws {
        let dir = try temporaryDirectory()
        try await Self.contract { try ChatArchive(directory: dir) }
    }

    /// A chat database of the draft.20 schema (circle_id NOT NULL) keeps its
    /// rows and accepts records without a CircleID after migration 3.
    func testSQLiteMigratesToProviderAssignedCircleIDs() async throws {
        let dir = try temporaryDirectory()
        let path = dir.appendingPathComponent("chat.sqlite").path
        let old = try await SQLiteDatabase.open(SQLiteConfiguration(path: path), migrations: Array(SQLiteChatStore.migrations.prefix(2)))
        let before = CircleRecord(formationID: "F0", circleID: "C0", memberID: "M0", creator: true, deliveryOrigin: "https://p.example",
                                  labels: ["M0": "Anna"], createdAt: 1_600_000_000)
        try await SQLiteChatStore(database: old).save(before)
        await old.close()
        let store = try await SQLiteChatStore.open(path: path)
        let kept = try await store.record(formationID: "F0")
        XCTAssertEqual(kept, before)
        let fresh = CircleRecord(formationID: "F1", memberID: "M1", creator: false, deliveryOrigin: "https://p.example",
                                 labels: [:], createdAt: 1_600_000_100)
        try await store.save(fresh)
        let reread = try await store.record(formationID: "F1")
        XCTAssertEqual(reread, fresh)
        await store.close()
    }

    func testSQLite() async throws {
        let dir = try temporaryDirectory()
        let path = dir.appendingPathComponent("chat.sqlite").path
        var opened: [SQLiteChatStore] = []
        try await Self.contract {
            let store = try await SQLiteChatStore.open(path: path)
            opened.append(store)
            return store
        } close: {
            for store in opened { await store.close() }
            opened.removeAll()
        }
    }

    static func message(_ id: String, _ sequence: UInt64?, own: Bool = false, text: String = "x", delivery: ChatMessage.Delivery = .stored) -> ChatMessage {
        ChatMessage(id: id, sequence: sequence, sender: own ? "me" : "peer", own: own, kind: .text, text: text, delivery: delivery,
                    epoch: sequence.map { _ in 1 })
    }

    static func contract(
        _ open: () async throws -> any ChatStore, close: () async -> Void = {}
    ) async throws {
        var store = try await open()
        // Before the provider assigned a CircleID (draft.22, E04) the record has none.
        var record = CircleRecord(formationID: "F1", memberID: "M1", creator: true, deliveryOrigin: "https://p.example",
                                  labels: ["M1": "Anna", "M2": "Bän"], createdAt: 1_700_000_000)
        try await store.save(record)
        let unpinned = try await store.record(formationID: "F1")
        XCTAssertNil(unpinned?.circleID)
        try await store.save(CircleRecord(formationID: "F2", circleID: "C2", memberID: "M9", creator: false, deliveryOrigin: "",
                                          labels: [:], createdAt: 1_700_000_100))
        record.circleID = "C1"  // pinned
        record.activated = true
        record.stopped = nil
        try await store.save(record)
        let fetched = try await store.record(formationID: "F1")
        XCTAssertEqual(fetched, record)
        let all = try await store.records()
        XCTAssertEqual(all.map(\.formationID), ["F1", "F2"])

        // Messages: order of insertion, duplicates by id or sequence ignored.
        try await store.apply([.append(message("intent-1", nil, own: true, text: "Hallo", delivery: .sending))], circleID: "C1")
        try await store.apply([
            .append(message("m-5", 5, text: "Hi")),
            .append(message("m-5", 5, text: "dupe id")),
            .append(message("other", 5, text: "dupe sequence")),
            .ownEcho(intent: "intent-1", sequence: 6, epoch: 2),
            .ownEcho(intent: "unknown", sequence: 7, epoch: 2),
            .append(message("m-8", 8, text: "Grüße \u{1F600}")),
        ], circleID: "C1")
        try await store.apply([.append(message("intent-2", nil, own: true, text: "zwei", delivery: .sending)),
                               .setDelivery(id: "intent-2", .failed)], circleID: "C1")
        try await store.apply([.append(message("m-5", 5, text: "late dupe"))], circleID: "C1")
        try await store.apply([.append(message("c2", 1))], circleID: "C2")

        let expected = [
            ChatMessage(id: "intent-1", sequence: 6, sender: "me", own: true, kind: .text, text: "Hallo", delivery: .stored, epoch: 2),
            message("m-5", 5, text: "Hi"),
            message("m-8", 8, text: "Grüße \u{1F600}"),
            message("intent-2", nil, own: true, text: "zwei", delivery: .failed),
        ]
        var messages = try await store.messages(circleID: "C1")
        XCTAssertEqual(messages, expected)

        // The same semantics as the pure definition.
        var reference: [ChatMessage] = []
        ChatStoreChange.apply([.append(expected[0]), .append(expected[1]), .append(expected[2]), .append(expected[3])], to: &reference)
        XCTAssertEqual(reference, messages)

        // Durable: a fresh store on the same storage reads the same.
        await close()
        store = try await open()
        messages = try await store.messages(circleID: "C1")
        XCTAssertEqual(messages, expected)
        let reread = try await store.record(formationID: "F1")
        XCTAssertEqual(reread, record)

        try await store.eraseMessages(circleID: "C1")
        let erased = try await store.messages(circleID: "C1")
        XCTAssertEqual(erased, [])
        let untouched = try await store.messages(circleID: "C2")
        XCTAssertEqual(untouched.map(\.id), ["c2"])
        try await store.remove(formationID: "F2")
        let remaining = try await store.records()
        XCTAssertEqual(remaining.map(\.formationID), ["F1"])
        let missing = try await store.record(formationID: "F2")
        XCTAssertNil(missing)
        await close()
    }
}
