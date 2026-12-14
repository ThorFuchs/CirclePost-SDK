// Shared support for the interop tests against the CirclePost local reference
// provider harness: an n-member offline formation (pairing and binding one
// person after another, then routed finalization transfers), harness
// endpoints from the environment, and a clock that follows the harness's
// test clock offset.
import CircleCore
import CircleFormation
import CircleMLS
import CircleSDK
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
import XCTest

extension Data {
    var base64URLText: String {
        base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }
}

/// One member device: its own engine database, formation and credential.
struct Member {
    let engine: CircleMls
    let formationID: String
    let credential: MemberCredential
}

/// Wall clock plus the offset the harness clock was advanced by.
final class HarnessClock: @unchecked Sendable {
    private let lock = NSLock()
    private var offset: UInt64 = 0
    var now: UInt64 { lock.withLock { UInt64(Date().timeIntervalSince1970) + offset } }
    func set(offset: UInt64) { lock.withLock { self.offset = offset } }
}

/// The harness started by scripts/circle-s04-interop.sh.
struct Harness: Sendable {
    let origin: String
    let transport: URLSessionTransport
    let control: URL?
    let clock = HarnessClock()

    static func fromEnvironment() throws -> Harness {
        let env = ProcessInfo.processInfo.environment
        guard let port = env["CIRCLEPOST_S04_PORT"].flatMap(UInt16.init), let origin = env["CIRCLEPOST_S04_ORIGIN"] else {
            throw XCTSkip("no local provider harness (run scripts/circle-s04-interop.sh)")
        }
        return Harness(origin: origin, transport: try XCTUnwrap(URLSessionTransport(loopbackPort: port)),
                       control: env["CIRCLEPOST_S04_CONTROL"].flatMap(URL.init(string:)))
    }

    var client: CirclePostClient {
        get throws {
            let clock = clock
            return CirclePostClient(origin: try DeliveryOrigin(origin), transport: transport, clock: { Int64(clock.now) })
        }
    }

    func session(_ m: Member, _ circle: CircleID) throws -> CircleSession {
        let clock = clock
        return CircleSession(engine: m.engine, client: try client, credential: m.credential, circleID: circle, clock: { clock.now })
    }

    func driver(_ m: Member, maxWait: UInt64, admission: AdmissionWallet? = nil) throws -> FormationProviderDriver {
        let clock = clock
        return FormationProviderDriver(
            engine: m.engine, client: try client, credential: m.credential, maxWait: maxWait, admission: admission,
            clock: { clock.now })
    }

    /// A driver whose waits advance the harness test clock instead of
    /// sleeping (needs the control listener).
    func fastDriver(_ m: Member, maxWait: UInt64) throws -> FormationProviderDriver {
        let clock = clock
        let harness = self
        return FormationProviderDriver(
            engine: m.engine, client: try client, credential: m.credential, maxWait: maxWait,
            clock: { clock.now }, sleep: { seconds in try await harness.advanceClock(by: seconds) })
    }

    // MARK: Test control (loopback only, never part of the CirclePost surface)

    private func post(_ path: String, _ body: [String: Any]? = nil) async throws -> [String: Any] {
        guard let control else { throw XCTSkip("harness started without --control-port") }
        var request = URLRequest(url: control.appendingPathComponent(path))
        request.httpMethod = "POST"
        if let body { request.httpBody = try JSONSerialization.data(withJSONObject: body) }
        let (data, response) = try await URLSession.shared.data(for: request)
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    /// Moves the harness clock and this process's clients forward.
    func advanceClock(by seconds: UInt64) async throws {
        let answer = try await post("clock", ["advanceSeconds": seconds])
        clock.set(offset: UInt64(try XCTUnwrap(answer["offset"] as? Int)))
    }

    /// Drops every provider execution and reopens storage from disk.
    func restartProvider() async throws {
        let answer = try await post("restart")
        XCTAssertEqual(answer["restarted"] as? Bool, true)
    }

    // MARK: Offline formation

    private func authorizationKey() -> (CircleMLS.AuthorizationKey, CircleSDK.AuthorizationKey) {
        let signing = CircleSDK.AuthorizationKey.generate()
        return (CircleMLS.AuthorizationKey(keyId: signing.keyID.text, publicKey: signing.privateKey.publicKey.rawRepresentation), signing)
    }

    /// Pairs and binds `n` members, one person after another, then finalizes
    /// to G03 by routing every transfer to the device holding its recipient
    /// key (a deferred input is offered again). Index 0 is the creator.
    func formed(_ n: Int, labels: [String], dir: URL) throws -> [Member] {
        precondition(labels.count == n)
        // H lies in the past: OpenMLS checks KeyPackage lifetimes against
        // the system clock, and every logical time must stay before now.
        let h = UInt64(Date().timeIntervalSince1970) - 900
        let (creatorKey, creatorSigning) = authorizationKey()
        let creator = try CircleMls.open(path: dir.appendingPathComponent("m0.sqlite").path)
        let created = try creator.formationCreate(
            deliveryOrigin: origin, ownLabel: labels[0], otherLabels: Array(labels.dropFirst()), authorizationKey: creatorKey, now: h)
        var devices = [(creator, created.formationId, creatorSigning)]
        for (i, slot) in created.slots.filter({ !$0.own }).enumerated() {
            let now = h + 10 * UInt64(i + 1)
            let (key, signing) = authorizationKey()
            let d = try CircleMls.open(path: dir.appendingPathComponent("m\(i + 1).sqlite").path)
            let q1 = try creator.formationPairingQr(formationId: created.formationId, slotId: slot.slotId, now: now)
            let scan = try d.formationScanInvitation(qrText: q1, authorizationKey: key, now: now)
            let challenge = try creator.formationScanResponse(formationId: created.formationId, qrText: scan.responseQr, now: now)
            let response = try d.formationReceive(envelope: XCTUnwrap(challenge.outbound.first), now: now + 1)
            let confirm = try creator.formationReceive(envelope: XCTUnwrap(response.outbound.first), now: now + 2)
            _ = try d.formationReceive(envelope: XCTUnwrap(confirm.outbound.first), now: now + 3)
            let acceptance = try d.formationConsent(formationId: scan.status.formationId, now: now + 4)
            let attestation = try creator.formationReceive(envelope: XCTUnwrap(acceptance.outbound.first), now: now + 5)
            XCTAssertEqual(try d.formationReceive(envelope: XCTUnwrap(attestation.outbound.first), now: now + 6).status.stage, .bound)
            devices.append((d, scan.status.formationId, signing))
        }
        XCTAssertEqual(try creator.formationStatus(formationId: created.formationId).stage, .allBound)
        let f = h + 300
        var queue = try creator.formationFinalize(formationId: created.formationId, now: f).outbound
        var rounds = 0
        while !queue.isEmpty {
            rounds += 1
            guard rounds < 50 else { throw XCTSkip("formation made no progress") }
            let pending = queue
            queue = []
            for envelope in pending {
                var delivered = false
                for (engine, _, _) in devices {
                    do {
                        let out = try engine.formationReceive(envelope: envelope, now: f + 60)
                        XCTAssertNotEqual(out.disposition, .conflict)
                        queue += out.outbound
                        delivered = true
                    } catch let CircleMlsError.InvalidInput(message) where message.contains("no local formation key") {
                        continue
                    } catch let CircleMlsError.NotPermitted(message) where message.contains("deferred") {
                        queue.append(envelope)
                        delivered = true
                    }
                    break
                }
                XCTAssertTrue(delivered, "envelope for no device")
            }
        }
        let members = try devices.map { engine, fid, signing in
            let status = try engine.formationStatus(formationId: fid)
            XCTAssertEqual(status.stage, .readinessComplete)
            XCTAssertNil(status.circleId, "no CircleID before the provider assigns one")
            return Member(engine: engine, formationID: fid, credential: MemberCredential(memberID: try MemberID(status.memberId), key: signing))
        }
        return members
    }

    /// CP-FP-001 §6 activation over HTTP: the creator provisions and
    /// confirms, every invitee confirms, then everyone observes `active`.
    /// Returns the Provider-assigned CircleID every member pinned (E04).
    /// `admission` holds one CP-CA-001 wallet per member (own profile).
    @discardableResult
    func activate(_ members: [Member], admission: [AdmissionWallet]? = nil) async throws -> CircleID {
        let wallet = { (i: Int) in admission?[i] }
        _ = try await driver(members[0], maxWait: 0, admission: wallet(0)).run(formationID: members[0].formationID)
        for (i, m) in members.enumerated().dropFirst() {
            _ = try await driver(m, maxWait: 0, admission: wallet(i)).run(formationID: m.formationID)
        }
        for (i, m) in members.enumerated() {
            let run = try await driver(m, maxWait: 5, admission: wallet(i)).run(formationID: m.formationID)
            guard case let .idle(_, status) = run else {
                XCTFail("\(run)")
                throw CirclePostError.invalidRequest("activation did not settle")
            }
            XCTAssertEqual(status.stage, .activated)
            XCTAssertTrue(status.keysErased)
        }
        let pinned = try members.map { try XCTUnwrap(try $0.engine.formationStatus(formationId: $0.formationID).circleId) }
        XCTAssertEqual(Set(pinned).count, 1, "every member pinned the same CircleID")
        XCTAssertNotEqual(pinned[0], members[0].formationID, "the CircleID is not the FormationID")
        return try CircleID(pinned[0])
    }
}

func plaintexts(_ s: CircleSession) throws -> [String] {
    try s.events().filter { $0.kind == .application }.compactMap { $0.plaintext.map { String(decoding: $0, as: UTF8.self) } }
}

func temporaryDirectory() throws -> URL {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("circlepost-s05-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir
}
