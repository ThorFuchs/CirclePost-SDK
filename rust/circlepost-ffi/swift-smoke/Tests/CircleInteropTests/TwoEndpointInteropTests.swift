// S04: two endpoints of this SDK against the CirclePost repository's local reference
// provider harness (local-provider/ of CirclePost-Cloudflare), over
// real HTTP/1.1 on the loopback interface with the real wall clock:
// formation activation (provision, both confirmations), Core Append/Fetch
// both ways, a self-update Commit, a head-changed conflict, and an exact
// Append retry after a lost reply. Skipped unless scripts/circle-s04-interop.sh
// started the harness. Local interop evidence only; no conformance claim.
import CircleCore
import CircleFormation
import CircleMLS
import CircleSDK
import Crypto
import Foundation
import XCTest

private extension Data {
    var base64URL: String {
        base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    init(hex: String) {
        var bytes = [UInt8]()
        var index = hex.startIndex
        while index < hex.endIndex {
            let next = hex.index(index, offsetBy: 2)
            bytes.append(UInt8(hex[index..<next], radix: 16)!)
            index = next
        }
        self.init(bytes)
    }
}

/// One endpoint: its own engine database, credential and session.
private struct Endpoint {
    let engine: CircleMls
    let formationID: String
    let credential: MemberCredential
}

final class TwoEndpointInteropTests: XCTestCase {
    private var origin = ""
    private var transport: URLSessionTransport!

    override func setUpWithError() throws {
        let env = ProcessInfo.processInfo.environment
        guard let port = env["CIRCLEPOST_S04_PORT"].flatMap(UInt16.init), let origin = env["CIRCLEPOST_S04_ORIGIN"] else {
            throw XCTSkip("no local provider harness (run scripts/circle-s04-interop.sh)")
        }
        self.origin = origin
        transport = try XCTUnwrap(URLSessionTransport(loopbackPort: port))
    }

    private var client: CirclePostClient {
        get throws { CirclePostClient(origin: try DeliveryOrigin(origin), transport: transport) }
    }

    /// Fresh Ed25519 authorization key (private key stays in this process).
    private func authorizationKey() throws -> (CircleMLS.AuthorizationKey, CircleSDK.AuthorizationKey) {
        let signing = CircleSDK.AuthorizationKey.generate()
        return (CircleMLS.AuthorizationKey(keyId: signing.keyID.text, publicKey: signing.privateKey.publicKey.rawRepresentation), signing)
    }

    /// Pairs, binds and finalizes a two-member formation up to G03, offline.
    private func formed(dir: URL) throws -> (Endpoint, Endpoint) {
        let (creatorKey, creatorSigning) = try authorizationKey()
        let (inviteeKey, inviteeSigning) = try authorizationKey()
        let a = try CircleMls.open(path: dir.appendingPathComponent("a.sqlite").path)
        let b = try CircleMls.open(path: dir.appendingPathComponent("b.sqlite").path)
        // H lies in the past: OpenMLS checks KeyPackage lifetimes against
        // the system clock, and every logical time must stay before now.
        let h = UInt64(Date().timeIntervalSince1970) - 900
        let created = try a.formationCreate(
            deliveryOrigin: origin, ownLabel: "Anna", otherLabels: ["Eva"], authorizationKey: creatorKey, now: h)
        let slot = try XCTUnwrap(created.slots.first { !$0.own })
        let q1 = try a.formationPairingQr(formationId: created.formationId, slotId: slot.slotId, now: h)
        let scan = try b.formationScanInvitation(qrText: q1, authorizationKey: inviteeKey, now: h)
        let challenge = try a.formationScanResponse(formationId: created.formationId, qrText: scan.responseQr, now: h)
        let response = try b.formationReceive(envelope: XCTUnwrap(challenge.outbound.first), now: h + 1)
        let confirm = try a.formationReceive(envelope: XCTUnwrap(response.outbound.first), now: h + 2)
        _ = try b.formationReceive(envelope: XCTUnwrap(confirm.outbound.first), now: h + 3)
        let acceptance = try b.formationConsent(formationId: scan.status.formationId, now: h + 4)
        let attestation = try a.formationReceive(envelope: XCTUnwrap(acceptance.outbound.first), now: h + 5)
        _ = try b.formationReceive(envelope: XCTUnwrap(attestation.outbound.first), now: h + 6)
        let f = h + 60
        let start = try a.formationFinalize(formationId: created.formationId, now: f)
        let offer = try b.formationReceive(envelope: XCTUnwrap(start.outbound.first), now: f + 10)
        let group = try a.formationReceive(envelope: XCTUnwrap(offer.outbound.first), now: f + 20)
        let joined = try b.formationReceive(envelope: group.outbound[0], now: f + 30)
        XCTAssertEqual(try b.formationReceive(envelope: group.outbound[1], now: f + 31).status.stage, .readinessComplete)
        XCTAssertEqual(try a.formationReceive(envelope: XCTUnwrap(joined.outbound.first), now: f + 40).status.stage, .readinessComplete)
        func endpoint(_ engine: CircleMls, _ fid: String, _ signing: CircleSDK.AuthorizationKey) throws -> Endpoint {
            let member = try engine.formationStatus(formationId: fid).memberId
            return Endpoint(engine: engine, formationID: fid,
                            credential: MemberCredential(memberID: try MemberID(member), key: signing))
        }
        XCTAssertNil(created.circleId, "no CircleID before the provider assigns one")
        return (try endpoint(a, created.formationId, creatorSigning),
                try endpoint(b, scan.status.formationId, inviteeSigning))
    }

    private func driver(_ e: Endpoint, maxWait: UInt64) throws -> FormationDeliveryDriver {
        FormationDeliveryDriver(engine: e.engine, client: try client, credential: e.credential, maxWait: maxWait)
    }

    private func session(_ e: Endpoint, _ circle: CircleID) throws -> CircleSession {
        CircleSession(engine: e.engine, client: try client, credential: e.credential, circleID: circle)
    }

    private func plaintexts(_ s: CircleSession) throws -> [String] {
        try s.events().filter { $0.kind == .application }.compactMap { $0.plaintext.map { String(decoding: $0, as: UTF8.self) } }
    }

    func testTwoEndpointsFormActivateAndExchangeOverTheLocalProvider() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("circlepost-s04-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let (a, b) = try formed(dir: dir)

        // Discovery: the harness serves the draft.23 capabilities document.
        let capabilities = try await client.capabilities()
        XCTAssertEqual(capabilities.maxLiveCircles, 100)
        XCTAssertNil(capabilities.clientAdmission)

        // Activation (CP-FP-001 §6): creator provisions and confirms
        // (202 pending), the invitee confirms (200 active), the creator
        // confirms again and observes active.
        let first = try await driver(a, maxWait: 0).run(formationID: a.formationID)
        guard case let .deferred(_, pending) = first else { return XCTFail("\(first)") }
        XCTAssertEqual(pending.delivery?.observation, .pending)
        let inviteeRun = try await driver(b, maxWait: 5).run(formationID: b.formationID)
        guard case let .idle(_, inviteeStatus) = inviteeRun else { return XCTFail("\(inviteeRun)") }
        XCTAssertEqual(inviteeStatus.stage, .activated)
        let creatorRun = try await driver(a, maxWait: 5).run(formationID: a.formationID)
        guard case let .idle(_, creatorStatus) = creatorRun else { return XCTFail("\(creatorRun)") }
        XCTAssertEqual(creatorStatus.stage, .activated)
        XCTAssertTrue(creatorStatus.keysErased && inviteeStatus.keysErased)
        // Both pinned the same Provider-assigned CircleID (E04).
        let circle = try CircleID(XCTUnwrap(creatorStatus.circleId))
        XCTAssertEqual(inviteeStatus.circleId, circle.text)
        XCTAssertNotEqual(circle.text, a.formationID)

        let sa = try session(a, circle), sb = try session(b, circle)
        let pinned = try await client.head(circle, as: a.credential)
        XCTAssertEqual(pinned.head, 0)
        XCTAssertEqual(pinned.state, .active)

        // Core both ways.
        guard case let .accepted(_, s1) = try await sa.send(Data("Hallo Eva".utf8), intentRef: "a-1") else {
            return XCTFail("first send not accepted")
        }
        XCTAssertEqual(s1, 1)
        let pulled = try await sb.pull()
        XCTAssertEqual(pulled.cursor, 1)
        XCTAssertEqual(try plaintexts(sb), ["Hallo Eva"])
        guard case .accepted(_, 2) = try await sb.send(Data("Hallo Anna".utf8)) else { return XCTFail("reply not accepted") }
        try await sa.pull()
        XCTAssertEqual(try plaintexts(sa), ["Hallo Anna"])

        // Self-update Commit: both move to epoch 2 and keep talking.
        guard case .accepted(_, 3) = try await sa.selfUpdate() else { return XCTFail("self-update not accepted") }
        try await sb.pull()
        XCTAssertEqual(try a.engine.status(circleId: circle.text).epoch, 2)
        XCTAssertEqual(try b.engine.status(circleId: circle.text).epoch, 2)
        guard case .accepted(_, 4) = try await sb.send(Data("nach dem Update".utf8)) else { return XCTFail("epoch 2 send") }
        try await sa.pull()
        XCTAssertEqual(try plaintexts(sa).last, "nach dem Update")

        // Conflict: B prepares at its (stale) head 4 after A took slot 5.
        guard case .accepted(_, 5) = try await sa.send(Data("zuerst".utf8)) else { return XCTFail("A slot 5") }
        let stale = try b.engine.prepareApplication(
            circleId: circle.text, atHead: 4, messageId: try MessageID(issuedAt: UInt64(Date().timeIntervalSince1970)).text,
            plaintext: Data("zu spät".utf8), intentRef: "b-late")
        let conflict = try await sb.resumePending()
        XCTAssertEqual(conflict, .notAccepted(messageID: stale.messageId))
        XCTAssertEqual(try plaintexts(sb).last, "zuerst")

        // Exact retry after a lost reply: the first Append is stored, its
        // reply discarded; the retry of the same record replays (200).
        let record = try a.engine.prepareApplication(
            circleId: circle.text, atHead: 5, messageId: try MessageID(issuedAt: UInt64(Date().timeIntervalSince1970)).text,
            plaintext: Data("einmal".utf8), intentRef: "a-once")
        let lost = try await client.append(circle, atHead: 5, messageID: try MessageID(record.messageId), payload: record.bytes, as: a.credential)
        XCTAssertTrue(lost.created)
        let replay = try await client.append(circle, atHead: 5, messageID: try MessageID(record.messageId), payload: record.bytes, as: a.credential)
        XCTAssertFalse(replay.created)
        XCTAssertEqual(replay.receipt, lost.receipt)
        let retried = try await sa.resumePending()
        XCTAssertEqual(retried, .accepted(messageID: record.messageId, sequence: 6))
        try await sb.pull()
        XCTAssertEqual(try plaintexts(sb).last, "einmal")
        XCTAssertEqual(try plaintexts(sb).filter { $0 == "einmal" }.count, 1, "stored once")

        // Both logs agree with the provider's head; nothing pending.
        let head = try await client.head(circle, as: b.credential)
        XCTAssertEqual(head.head, 6)
        for e in [a, b] {
            let status = try e.engine.status(circleId: circle.text)
            XCTAssertEqual(status.cursor, 6)
            XCTAssertNil(status.pending)
            XCTAssertNil(status.blocked)
        }
    }

    func testTheProviderRefusesAForeignMemberAndAnUnknownCircle() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("circlepost-s04-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let (a, _) = try formed(dir: dir)
        // Before provisioning there is no CircleID; the FormationID addresses
        // no Circle route.
        let formationAsCircle = try CircleID(a.formationID)
        do {
            _ = try await client.head(formationAsCircle, as: a.credential)
            XCTFail("head before provisioning")
        } catch let CirclePostError.problem(problem, _) {
            XCTAssertEqual(problem.code, "circlepost.authentication_failed")
        }
        let run = try await driver(a, maxWait: 0).run(formationID: a.formationID)
        let circle: CircleID
        switch run {
        case let .deferred(_, status), let .idle(_, status): circle = try CircleID(XCTUnwrap(status.circleId))
        }
        // Still not after provisioning: only the assigned CircleID is a Circle route.
        do {
            _ = try await client.head(formationAsCircle, as: a.credential)
            XCTFail("the FormationID served as a CircleID")
        } catch let CirclePostError.problem(problem, _) {
            XCTAssertEqual(problem.status, 401)
        }
        // A credential that is not on the roster is refused after provisioning.
        let (_, stranger) = try authorizationKey()
        let foreign = MemberCredential(memberID: try MemberID(Data(repeating: 9, count: 16).base64URL), key: stranger)
        do {
            _ = try await client.head(circle, as: foreign)
            XCTFail("foreign member read the head")
        } catch let CirclePostError.problem(problem, _) {
            XCTAssertEqual(problem.status, 401)
        }
    }
}
