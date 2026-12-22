// End-to-end evidence for S03d on the Swift side: the real circlepost-mls core
// schedules the CP-FP-001 provider requests, FormationDeliveryDriver signs and
// sends them through CirclePostClient, and an in-process fake provider answers on the
// wire (status codes, headers, JSON bodies) the way CP-FP-001 §6 describes.
// It is not a conformance run against a real provider.
import CirclePost
import Crypto
import Foundation
import XCTest

let origin = "https://delivery.example"

extension Data {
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

/// RFC 8032 §7.1 test keys 1 and 2.
let seeds = [
    "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
    "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
]

func key(_ i: Int) throws -> (AuthorizationPublicKey, AuthorizationKey) {
    let keyID = Data(repeating: UInt8(7 + i), count: 16).base64URL
    let privateKey = try Curve25519.Signing.PrivateKey(rawRepresentation: Data(hex: seeds[i]))
    return (
        AuthorizationPublicKey(keyId: keyID, publicKey: privateKey.publicKey.rawRepresentation),
        AuthorizationKey(keyID: try KeyID(keyID), privateKey: privateKey)
    )
}

/// Logical clock shared by the cores, the driver and its sleeper.
final class TestClock: @unchecked Sendable {
    private let lock = NSLock()
    private var value: UInt64
    private(set) var sleeps: [UInt64] = []
    init(_ value: UInt64) { self.value = value }
    var now: UInt64 { lock.withLock { value } }
    func sleep(_ seconds: UInt64) { lock.withLock { value += seconds; sleeps.append(seconds) } }
}

/// One CirclePost provider in memory, answering on the wire: formation (§6), a
/// minimal Core log (head, conditional Append with exact replay, Fetch) and
/// lifecycle (Leave/closure with receipt replay, retention floor).
final class FakeProvider: CirclePostTransport, @unchecked Sendable {
    struct Circle {
        var descriptor: [String: Any]
        var confirmed: Set<String> = []
        var aborted = false
        /// (messageID, sender, atHead, payload) in sequence order.
        var log: [(id: String, sender: String, atHead: UInt64, payload: Data)] = []
        /// Closure time; the head is then frozen (CP-CL-001).
        var closedAt: UInt64?
        /// Departed Members and their exact receipts.
        var receipts: [String: [String: Any]] = [:]
        /// First retained sequence.
        var floor: UInt64 = 1
        /// Key rotations by new keyID: (member, oldKeyID, confirmed).
        var rotations: [String: (member: String, old: String, confirmed: Bool)] = [:]
        /// Active keyID per Member, once a rotation was confirmed.
        var activeKeys: [String: String] = [:]
    }

    struct Seen: Equatable {
        let method: String
        let path: String
        let member: String
        let body: Data
    }

    private let lock = NSLock()
    private var circles: [String: Circle] = [:]
    /// FormationID -> Provider-assigned CircleID.
    private var formations: [String: String] = [:]
    /// Responses returned before any normal handling, in order.
    var script: [HTTPResponse] = []
    private(set) var seen: [Seen] = []

    /// The device has no network: no request arrives.
    var offline = false

    func send(_ request: SignedRequest, responseLimit: Int) async throws -> HTTPResponse {
        if offline { throw TransportError.network("offline") }
        return lock.withLock { handle(request) }
    }

    private func handle(_ request: SignedRequest) -> HTTPResponse {
        let path = String(request.targetURI.dropFirst(origin.count))
        let member = request.headers.first { $0.name == "CirclePost-Member-ID" }?.value ?? ""
        let body = request.body ?? Data()
        seen.append(Seen(method: request.method, path: path, member: member, body: body))
        if !script.isEmpty { return script.removeFirst() }
        let json = (try? JSONSerialization.jsonObject(with: body)) as? [String: Any] ?? [:]
        let pathOnly = String(path.split(separator: "?", maxSplits: 1).first ?? "")
        let query = path.contains("?") ? String(path.split(separator: "?", maxSplits: 1)[1]) : ""
        let parts = pathOnly.split(separator: "/").map(String.init)
        // draft.22 (E04): the formation routes are addressed by the FormationID;
        // the provider assigns the CircleID at the first provision.
        if parts.count >= 3, parts[0] == "v1", parts[1] == "formations" {
            return formation(request, fid: parts[2], action: parts.count > 3 ? parts[3] : nil, json: json, member: member)
        }
        guard parts.count >= 3, parts[0] == "v1", parts[1] == "circles" else { return Self.problem(404, "circlepost.resource_not_found") }
        let id = parts[2]
        if parts.count >= 7, parts[3] == "members", parts[5] == "authorization-key-rotations", var circle = circles[id] {
            return rotation(&circle, id: id, member: parts[4], newKey: parts[6], confirm: parts.count == 8,
                            signingKey: Self.keyID(request))
        }
        switch (request.method, parts.count > 3 ? parts[3] : nil) {
        case ("GET", "head"), ("GET", "messages"), ("POST", "messages"), ("POST", "leave"):
            guard var circle = circles[id], Self.roster(circle).contains(member) else {
                return Self.problem(401, "circlepost.authentication_failed")
            }
            if let active = circle.activeKeys[member], active != Self.keyID(request) {
                return Self.problem(403, "circlepost.authorization_key_inactive")
            }
            let head = UInt64(circle.log.count)
            if let receipt = circle.receipts[member] {
                return parts[3] == "leave" ? Self.json(200, receipt) : Self.problem(404, "circlepost.resource_not_found")
            }
            var closure: [String: Any] = [:]
            if let closedAt = circle.closedAt { closure["closedAt"] = closedAt }
            let state = circle.closedAt == nil ? "active" : "closed"
            if parts[3] == "leave" {
                let now = UInt64(Date().timeIntervalSince1970)
                if circle.closedAt == nil { circle.closedAt = now }
                let receipt: [String: Any] = [
                    "circleID": id, "memberID": member, "state": "closed", "closedAt": circle.closedAt!,
                    "finalHead": String(head), "departedAt": now, "receiptExpiresAt": now + 86_400,
                ]
                circle.receipts[member] = receipt
                circles[id] = circle
                return Self.json(200, receipt)
            }
            if request.method == "GET", parts[3] == "head" {
                return Self.json(200, ["state": state, "head": String(head), "retentionFloor": String(circle.floor),
                                       "minimumRetentionSeconds": 7_776_000].merging(closure) { a, _ in a })
            }
            if request.method == "GET" {
                let after = UInt64(query.dropFirst("after=".count).prefix { $0.isNumber }) ?? 0
                if after + 1 < circle.floor {
                    let object: [String: Any] = ["type": "about:blank", "title": "problem", "status": 410, "code": "circlepost.cursor_expired",
                                                 "requestedCursor": String(after), "retentionFloor": String(circle.floor), "head": String(head)]
                    return HTTPResponse(status: 410, headers: ["Cache-Control": "no-store", "Content-Type": "application/problem+json"],
                                        body: try! JSONSerialization.data(withJSONObject: object))
                }
                let rows = circle.log.enumerated().filter { UInt64($0.offset) >= after }.prefix(2)
                let messages: [[String: Any]] = rows.map { i, m in
                    ["messageID": m.id, "senderMemberID": m.sender, "sequence": String(i + 1),
                     "storedAt": "2026-12-10T10:00:00Z", "payload": m.payload.base64URL]
                }
                let next = rows.last.map { UInt64($0.offset + 1) } ?? after
                return Self.json(200, ["messages": messages, "nextCursor": String(next), "headAtRead": String(head),
                                       "retentionFloorAtRead": String(circle.floor), "hasMore": next < head,
                                       "stateAtRead": state].merging(closure) { a, _ in a })
            }
            let atHead = UInt64(query.dropFirst("atHead=".count)) ?? .max
            let messageID = request.headers.first { $0.name == "CirclePost-Message-ID" }?.value ?? ""
            if let i = circle.log.firstIndex(where: { $0.id == messageID }) {
                let m = circle.log[i]
                guard m.payload == body, m.atHead == atHead, m.sender == member else { return Self.problem(409, "circlepost.message_id_conflict") }
                return Self.receipt(200, messageID, UInt64(i + 1), body)
            }
            if circle.closedAt != nil { return Self.problem(410, "circlepost.circle_closed") }
            if let hold = holdAppends, hold > 0 {
                holdAppends = hold - 1
                return Self.problem(503, "circlepost.delivery_service_unavailable")
            }
            guard atHead == head else { return Self.problem(409, "circlepost.head_changed") }
            var c = circle
            c.log.append((messageID, member, atHead, body))
            circles[id] = c
            return Self.receipt(201, messageID, head + 1, body)
        default:
            return Self.problem(404, "circlepost.resource_not_found")
        }
    }

    /// CP-FP-001 §6 under `/v1/formations/{formationID}`.
    private func formation(_ request: SignedRequest, fid: String, action: String?, json: [String: Any], member: String) -> HTTPResponse {
        switch (request.method, action) {
        case ("PUT", nil):
            if let id = formations[fid], let existing = circles[id] {
                return Self.status(200, id, existing)
            }
            XCTAssertEqual(json.count, 9, "seven-field D plus C and R")
            XCTAssertNil(json["circleID"], "a client never proposes a CircleID")
            XCTAssertEqual(json["formationID"] as? String, fid)
            XCTAssertEqual(json["creatorMemberID"] as? String, member, "only the creator provisions")
            let id = Identifier16.random().text
            formations[fid] = id
            circles[id] = Circle(descriptor: json)
            return Self.status(201, id, circles[id]!)
        case ("POST", "activation"), ("POST", "formation-abort"):
            guard let id = formations[fid], var circle = circles[id] else { return Self.problem(401, "circlepost.authentication_failed") }
            XCTAssertEqual(json.count, 2)
            guard json["formationID"] as? String == circle.descriptor["formationID"] as? String,
                  json["rosterCommitment"] as? String == circle.descriptor["rosterCommitment"] as? String
            else { return Self.problem(409, "circlepost.roster_commitment_conflict") }
            if action == "formation-abort" {
                guard circle.confirmed.count < Self.size(circle) else { return Self.problem(409, "circlepost.formation_already_active") }
                circle.aborted = true
                circles[id] = circle
                return Self.status(200, id, circle)
            }
            if circle.aborted { return Self.problem(410, "circlepost.formation_aborted") }
            circle.confirmed.insert(member)
            circles[id] = circle
            return Self.status(circle.confirmed.count == Self.size(circle) ? 200 : 202, id, circle)
        default:
            return Self.problem(404, "circlepost.resource_not_found")
        }
    }

    /// The CircleID the provider assigned to a formation.
    func circleID(formation fid: String) -> String? { lock.withLock { formations[fid] } }

    /// CP-KL-001, without expiry: Phase 1 signed by the active key
    /// registers, the confirmation signed by the new key retires the old.
    private func rotation(_ circle: inout Circle, id: String, member: String, newKey: String, confirm: Bool,
                          signingKey: String) -> HTTPResponse {
        defer { circles[id] = circle }
        let status = { (r: (member: String, old: String, confirmed: Bool), http: Int) -> HTTPResponse in
            var object: [String: Any] = ["memberID": r.member, "oldKeyID": r.old, "newKeyID": newKey,
                                         "state": r.confirmed ? "confirmed" : "pending",
                                         "createdAt": "2026-12-10T10:00:00Z", "expiresAt": "2026-12-10T11:00:00Z"]
            if r.confirmed { object["confirmedAt"] = "2026-12-10T10:00:01Z" }
            return Self.json(http, object)
        }
        if !confirm {
            if let active = circle.activeKeys[member], active != signingKey {
                return Self.problem(403, "circlepost.authorization_key_inactive")
            }
            if circle.rotations[newKey] != nil { return Self.problem(409, "circlepost.authorization_key_rotation_conflict") }
            let r = (member: member, old: signingKey, confirmed: false)
            circle.rotations[newKey] = r
            return status(r, 201)
        }
        guard var r = circle.rotations[newKey], r.member == member, signingKey == newKey else {
            return Self.problem(404, "circlepost.resource_not_found")
        }
        r.confirmed = true
        circle.rotations[newKey] = r
        circle.activeKeys[member] = newKey
        return status(r, 200)
    }

    static func keyID(_ request: SignedRequest) -> String {
        let input = request.headers.first { $0.name == "Signature-Input" }?.value ?? ""
        guard let range = input.range(of: "keyid=\"") else { return "" }
        return String(input[range.upperBound...].prefix { $0 != "\"" })
    }

    /// Rotations seen for a Circle, by new keyID.
    func rotations(_ circleID: String) -> [String: Bool] {
        lock.withLock { circles[circleID]?.rotations.mapValues(\.confirmed) ?? [:] }
    }

    /// Number of fresh Appends answered with 503 before they are stored.
    var holdAppends: Int?

    /// Retention: every record before `floor` has expired.
    func expire(_ circleID: String, before floor: UInt64) {
        lock.withLock { circles[circleID]?.floor = floor }
    }

    static func roster(_ c: Circle) -> [String] {
        ((c.descriptor["roster"] as? [[String: Any]]) ?? []).compactMap { $0["memberID"] as? String }
    }

    static func json(_ http: Int, _ object: [String: Any]) -> HTTPResponse {
        HTTPResponse(status: http, headers: ["Cache-Control": "no-store", "Content-Type": "application/json"],
                     body: try! JSONSerialization.data(withJSONObject: object))
    }

    static func receipt(_ http: Int, _ id: String, _ sequence: UInt64, _ payload: Data) -> HTTPResponse {
        json(http, ["messageID": id, "sequence": String(sequence), "storedAt": "2026-12-10T10:00:00Z",
                    "payloadDigest": ["algorithm": "sha-256", "value": Data(SHA256.hash(data: payload)).base64URL]])
    }

    static func size(_ c: Circle) -> Int { (c.descriptor["roster"] as? [Any])?.count ?? 0 }

    static func status(_ http: Int, _ id: String, _ c: Circle) -> HTTPResponse {
        let active = c.confirmed.count == size(c) && !c.aborted
        let object: [String: Any] = [
            "circleID": id,
            "state": c.aborted ? "closed" : active ? "active" : "pending",
            "rosterCommitment": c.descriptor["rosterCommitment"]!,
            "rosterSize": size(c),
            "confirmationsReceived": c.confirmed.count,
            "formationID": c.descriptor["formationID"]!,
            "expiresAt": c.descriptor["expiresAt"]!,
            "formationOutcome": c.aborted ? "aborted" : active ? "activated" : "pending",
        ]
        return HTTPResponse(
            status: http,
            headers: ["Cache-Control": "no-store", "Content-Type": "application/json"],
            body: try! JSONSerialization.data(withJSONObject: object))
    }

    static func problem(_ http: Int, _ code: String, retryAfter: UInt64? = nil) -> HTTPResponse {
        var headers = ["Cache-Control": "no-store", "Content-Type": "application/problem+json"]
        if http == 401 { headers["WWW-Authenticate"] = "CirclePost-Signature realm=\"circlepost-v1\"" }
        if let retryAfter { headers["Retry-After"] = String(retryAfter) }
        let object: [String: Any] = ["type": "about:blank", "title": "problem", "status": http, "code": code]
        return HTTPResponse(status: http, headers: headers, body: try! JSONSerialization.data(withJSONObject: object))
    }
}

final class FormationDeliveryDriverTests: XCTestCase {
    struct Device {
        let engine: CircleMls
        let formationID: String
        let credential: MemberCredential
    }

    /// Pairs, binds and finalizes a two-member formation up to G03.
    func formed(at h: UInt64) throws -> (Device, Device) {
        let (creatorKey, creatorSigning) = try key(0)
        let (inviteeKey, inviteeSigning) = try key(1)
        let a = try CircleMls.openInMemory()
        let b = try CircleMls.openInMemory()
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
        let f = h + 600
        let start = try a.formationFinalize(formationId: created.formationId, now: f)
        let offer = try b.formationReceive(envelope: XCTUnwrap(start.outbound.first), now: f + 10)
        let group = try a.formationReceive(envelope: XCTUnwrap(offer.outbound.first), now: f + 20)
        let joined = try b.formationReceive(envelope: group.outbound[0], now: f + 30)
        XCTAssertEqual(try b.formationReceive(envelope: group.outbound[1], now: f + 31).status.stage, .readinessComplete)
        XCTAssertEqual(try a.formationReceive(envelope: XCTUnwrap(joined.outbound.first), now: f + 40).status.stage, .readinessComplete)
        func device(_ engine: CircleMls, _ fid: String, _ signing: AuthorizationKey) throws -> Device {
            let member = try engine.formationStatus(formationId: fid).memberId
            return Device(engine: engine, formationID: fid,
                          credential: MemberCredential(memberID: try MemberID(member), key: signing))
        }
        XCTAssertNil(created.circleId, "no CircleID before the provider assigns one")
        return (try device(a, created.formationId, creatorSigning),
                try device(b, scan.status.formationId, inviteeSigning))
    }

    func driver(_ d: Device, _ provider: FakeProvider, _ clock: TestClock, maxWait: UInt64 = 60) throws -> FormationDeliveryDriver {
        FormationDeliveryDriver(
            engine: d.engine,
            client: CirclePostClient(origin: try DeliveryOrigin(origin), transport: provider),
            credential: d.credential,
            maxWait: maxWait,
            clock: { clock.now },
            sleep: { clock.sleep($0) })
    }

    func testDriverProvisionsAndActivatesBothMembersOverTheWire() async throws {
        // OpenMLS checks KeyPackage lifetimes against the system clock.
        let h = UInt64(Date().timeIntervalSince1970) - 7200
        let (a, b) = try formed(at: h)
        XCTAssertEqual(a.formationID, b.formationID)
        let clock = TestClock(h + 700)
        let provider = FakeProvider()

        // The invitee before the creator provisioned: an early rendezvous 401
        // is retried, then the run defers instead of spinning.
        let early = try await driver(b, provider, clock, maxWait: 0).run(formationID: b.formationID)
        guard case let .deferred(notBefore, _) = early else { return XCTFail("\(early)") }
        XCTAssertGreaterThan(notBefore, clock.now)
        XCTAssertEqual(provider.seen.last?.path, "/v1/formations/\(b.formationID)/activation")
        XCTAssertNil(try b.engine.formationStatus(formationId: b.formationID).circleId, "a 401 pins nothing")

        // The first provision meets a 503 with Retry-After: the run waits it out.
        provider.script = [FakeProvider.problem(503, "circlepost.delivery_service_unavailable", retryAfter: 7)]
        let creatorRun = try await driver(a, provider, clock, maxWait: 10).run(formationID: a.formationID)
        XCTAssertTrue(clock.sleeps.contains(7), "Retry-After is honoured: \(clock.sleeps)")
        let provisions = provider.seen.filter { $0.method == "PUT" }
        XCTAssertEqual(provisions.count, 2, "the 503 provision is sent again unchanged")
        XCTAssertEqual(provisions[0].body, provisions[1].body)
        let activation = try a.engine.formationActivation(formationId: a.formationID)
        XCTAssertEqual(provisions[0].body, activation.provisionBody)
        XCTAssertEqual(provisions[0].path, "/v1/formations/\(a.formationID)")
        // The creator pinned the CircleID from the provision answer.
        let circle = try XCTUnwrap(provider.circleID(formation: a.formationID))
        XCTAssertEqual(try a.engine.formationStatus(formationId: a.formationID).circleId, circle)
        // After 202 pending the creator backs off; the run defers past maxWait.
        guard case let .deferred(_, pending) = creatorRun else { return XCTFail("\(creatorRun)") }
        XCTAssertNotEqual(pending.stage, .activated)
        XCTAssertEqual(pending.delivery?.observation, .pending)
        XCTAssertTrue(pending.delivery?.confirmationExposed ?? false)
        XCTAssertThrowsError(try a.engine.prepareApplication(
            circleId: circle, atHead: 0, messageId: "m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA",
            plaintext: Data("x".utf8), intentRef: nil))

        clock.sleep(notBefore > clock.now ? notBefore - clock.now : 0)
        let inviteeRun = try await driver(b, provider, clock).run(formationID: b.formationID)
        guard case let .idle(_, inviteeStatus) = inviteeRun else { return XCTFail("\(inviteeRun)") }
        XCTAssertEqual(inviteeStatus.stage, .activated)
        XCTAssertEqual(inviteeStatus.delivery?.observation, .active)
        XCTAssertEqual(inviteeStatus.circleId, circle, "the invitee pins it from its activation answer")

        let creatorAgain = try await driver(a, provider, clock).run(formationID: a.formationID)
        guard case let .idle(_, creatorStatus) = creatorAgain else { return XCTFail("\(creatorAgain)") }
        XCTAssertEqual(creatorStatus.stage, .activated)
        XCTAssertTrue(creatorStatus.keysErased, "temporary formation keys are erased once active")
        for request in provider.seen where request.method == "POST" {
            let json = try XCTUnwrap(JSONSerialization.jsonObject(with: request.body) as? [String: String])
            XCTAssertEqual(Set(json.keys), ["formationID", "rosterCommitment"])
        }
        _ = try a.engine.prepareApplication(
            circleId: circle, atHead: 0, messageId: "m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA",
            plaintext: Data("x".utf8), intentRef: nil)
    }

    func testDriverRefusesAForeignCredentialAndAbortsOverTheWire() async throws {
        let h = UInt64(Date().timeIntervalSince1970) - 7200
        let (a, b) = try formed(at: h)
        let clock = TestClock(h + 700)
        let provider = FakeProvider()
        let foreign = Device(engine: a.engine, formationID: a.formationID, credential: b.credential)
        do {
            _ = try await driver(foreign, provider, clock).run(formationID: a.formationID)
            XCTFail("sent with a foreign credential")
        } catch {
            XCTAssertEqual(error as? FormationDeliveryError, .credentialMismatch)
        }
        XCTAssertTrue(provider.seen.isEmpty)

        // The creator provisions, then aborts at the provider before activation.
        clock.sleep(120)
        _ = try await driver(a, provider, clock, maxWait: 0).run(formationID: a.formationID)
        XCTAssertEqual(provider.seen.first?.method, "PUT")
        let stop = try a.engine.formationAbort(formationId: a.formationID, reason: "changed my mind", providerAbort: true, now: clock.now)
        XCTAssertNotNil(stop.status.stopped)
        clock.sleep(120)
        let run = try await driver(a, provider, clock).run(formationID: a.formationID)
        guard case let .idle(_, status) = run else { return XCTFail("\(run)") }
        XCTAssertEqual(provider.seen.last?.path, "/v1/formations/\(a.formationID)/formation-abort")
        XCTAssertEqual(status.delivery?.observation, .aborted)
        XCTAssertTrue(status.mlsStateErased, "an aborted formation discards keys and MLS state")
    }
}
