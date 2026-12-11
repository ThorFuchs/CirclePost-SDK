import Crypto
import Foundation
import JSON
import SQLiteSwift
import Synchronization
import Testing
@testable import CircleProvider

// MARK: - Test client

/// A member with its own Ed25519 authorization key, signing requests as the
/// CDA request proof profile asks (RFC 9421 + RFC 9530).
struct TestMember {
    let memberID = randomID()
    let keyID = randomID()
    let key = Curve25519.Signing.PrivateKey()
    var publicKey: String { Base64.url(Array(key.publicKey.rawRepresentation)) }
}

func randomID(_ count: Int = 16) -> String {
    Base64.url((0..<count).map { _ in UInt8.random(in: 0...255) })
}

let origin = "https://provider.example:8443"

func signed(_ member: TestMember, keyID: String? = nil, key: Curve25519.Signing.PrivateKey? = nil, now: Int64,
            _ method: String, _ target: String, json: [UInt8]? = nil, octets: [UInt8]? = nil,
            messageID: String? = nil, nonce: String = randomID()) throws -> ProviderRequest {
    let keyID = keyID ?? member.keyID, key = key ?? member.key
    let body = json ?? octets
    let contentType = json != nil ? "application/json" : "application/octet-stream"
    var components = ["\"@method\"", "\"@target-uri\"", "\"cda-member-id\""]
    var base = ["\"@method\": \(method)", "\"@target-uri\": \(origin)\(target)", "\"cda-member-id\": \(member.memberID)"]
    var headers = [ProviderHeader("Host", "provider.example:8443"), ProviderHeader("CDA-Member-ID", member.memberID)]
    if let body {
        let digest = "sha-256=:" + Data(SHA256.hash(data: body)).base64EncodedString() + ":"
        components += ["\"content-digest\";sf", "\"content-type\""]
        base += ["\"content-digest\";sf: \(digest)", "\"content-type\": \(contentType)"]
        headers += [ProviderHeader("Content-Type", contentType), ProviderHeader("Content-Digest", digest),
                    ProviderHeader("Content-Length", String(body.count))]
    }
    if let messageID {
        components.append("\"cda-message-id\"")
        base.append("\"cda-message-id\": \(messageID)")
        headers.append(ProviderHeader("CDA-Message-ID", messageID))
    }
    let params = "(" + components.joined(separator: " ") + ");created=\(now);expires=\(now + 60);keyid=\"\(keyID)\";nonce=\"\(nonce)\";tag=\"cda-v1\""
    base.append("\"@signature-params\": \(params)")
    let signature = try key.signature(for: Array(base.joined(separator: "\n").utf8))
    headers += [ProviderHeader("Signature-Input", "sig=" + params),
                ProviderHeader("Signature", "sig=:" + Data(signature).base64EncodedString() + ":")]
    return ProviderRequest(method: method, target: target, headers: headers, body: body)
}

/// A formation descriptor for `members` (the first one creates), with its
/// commitments, as the canonical flattened provision body: the seven-field
/// D of draft.22, without a CircleID (the provider assigns it).
func provisionBody(members: [TestMember], issuedAt: Int64, formationID: String = randomID(),
                   extra: [(String, JSON)] = []) throws -> (body: [UInt8], formationID: String, commitment: String) {
    let roster = members.sorted { $0.memberID < $1.memberID }.map { m in
        JSON.object(try! JSONObject(members: [
            JSONMember("memberID", value: .string(m.memberID)),
            JSONMember("authorizationKey", value: .object(try! JSONObject(members: [
                JSONMember("algorithm", value: "ed25519"), JSONMember("keyID", value: .string(m.keyID)),
                JSONMember("publicKey", value: .string(m.publicKey)),
            ]))),
        ]))
    }
    let d: [(String, JSON)] = [
        ("creatorMemberID", .string(members[0].memberID)),
        ("expiresAt", .number(JSONNumber(integer: issuedAt + 86400))), ("formationID", .string(formationID)),
        ("formationProfile", "cda-formation-async-v1"), ("issuedAt", .number(JSONNumber(integer: issuedAt))),
        ("providerOrigin", .string(origin)), ("roster", .array(roster)),
    ]
    let c = randomID(32)
    let preimage = Array("CDA/1/roster-commitment\0".utf8) + (try StrictJSON.canonical(StrictJSON.object([
        ("descriptor", try StrictJSON.object(d)), ("formationContextCommitment", .string(c)),
    ])))
    let r = Base64.url(Array(SHA256.hash(data: preimage)))
    let body = try StrictJSON.canonical(StrictJSON.object(
        d + extra + [("formationContextCommitment", .string(c)), ("rosterCommitment", .string(r))]))
    return (body, formationID, r)
}

func object(_ response: ProviderResponse) throws -> JSONObject {
    guard case .object(let o) = try JSON.parse(response.body) else { throw ProviderFault("not an object") }
    return o
}

/// The SDK's copy of the discovery fixture (the same bytes as CDA's
/// protocol/fixtures/capabilities-core.json); CIRCLE_CAPABILITIES_FIXTURE
/// names another file, such as the one of a CDA checkout.
func fixtureBytes() throws -> [UInt8] {
    let fixture = ProcessInfo.processInfo.environment["CIRCLE_CAPABILITIES_FIXTURE"].map(URL.init(fileURLWithPath:))
        ?? URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../Tests/CircleSDKTests/Fixtures/capabilities-core.json").standardized
    return [UInt8](try Data(contentsOf: fixture))
}

func fixtureText(_ edit: (String) -> String) throws -> [UInt8] {
    Array(edit(String(decoding: try fixtureBytes(), as: UTF8.self)).utf8)
}

func makeProvider(_ clock: ProviderClock, fixture: [UInt8]? = nil,
                  directory: String = NSTemporaryDirectory() + "circle-provider-test-" + UUID().uuidString) async throws -> CircleProvider {
    let capabilities = try Capabilities(fixture: try fixture ?? fixtureBytes(), origin: origin)
    return try await CircleProvider(capabilities: capabilities, directory: directory, clock: { clock.now })
}

/// Provisions a Circle for `members` and returns the Provider-assigned CircleID.
func provision(_ provider: CircleProvider, _ p: (body: [UInt8], formationID: String, commitment: String),
               creator: TestMember, now: Int64) async throws -> String {
    let r = await provider.handle(try signed(creator, now: now, "PUT", "/v1/formations/\(p.formationID)", json: p.body))
    #expect(r.status == 201)
    return try #require(try object(r)["circleID"]?.stringValue)
}

// MARK: - Tests

@Suite struct Ed25519StrictTests {
    @Test func freshKeysAreValid() {
        for _ in 0..<8 {
            #expect(Ed25519Strict.isValidPublicKey(Array(Curve25519.Signing.PrivateKey().publicKey.rawRepresentation)))
        }
    }

    /// The eight points of small order (the identity, order 2, 4 and 8), in
    /// their canonical encodings, and the non-canonical negative zeros.
    static let smallOrder = [
        "0100000000000000000000000000000000000000000000000000000000000000",
        "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "0000000000000000000000000000000000000000000000000000000000000080",
        "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
        "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
        "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
        "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
        "0100000000000000000000000000000000000000000000000000000000000080",
    ]

    static func bytes(_ hex: String) -> [UInt8] {
        stride(from: 0, to: hex.count, by: 2).map { i in
            UInt8(hex[hex.index(hex.startIndex, offsetBy: i)..<hex.index(hex.startIndex, offsetBy: i + 2)], radix: 16)!
        }
    }

    @Test func smallOrderPointsAreRejected() {
        for hex in Self.smallOrder { #expect(!Ed25519Strict.isValidPublicKey(Self.bytes(hex)), "\(hex)") }
    }

    @Test func aKeyWithATorsionComponentIsRejected() throws {
        let key = Array(Curve25519.Signing.PrivateKey().publicKey.rawRepresentation)
        let p = try #require(Ed25519Strict.Point.decode(key))
        let t = try #require(Ed25519Strict.Point.decode(Self.bytes(Self.smallOrder[4])))
        let mixed = (p + t).encoded()
        #expect(Ed25519Strict.Point.decode(mixed) != nil)  // a curve point,
        #expect(!Ed25519Strict.isValidPublicKey(mixed))     // but outside the prime-order subgroup
        #expect(Ed25519Strict.isValidPublicKey((p + p).encoded()))
    }

    @Test func aNonCanonicalYIsRejected() {
        // y = p + 1 (encodes 1 + p): not canonical.
        #expect(!Ed25519Strict.isValidPublicKey(Self.bytes("eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f")))
        #expect(!Ed25519Strict.isValidPublicKey([UInt8](repeating: 0xFF, count: 32)))
    }
}

@Suite struct RoutingTests {
    func code(_ method: String, _ target: String) -> String {
        do { return try Routing.classify(method: method, target: target).kind.rawValue } catch { return "\(error.status) \(error.code)" }
    }

    @Test func targets() {
        let id = randomID()
        #expect(code("GET", "/v1/capabilities") == "discovery")
        #expect(code("GET", "/v1/circles/\(id)/messages?after=0&limit=5") == "fetch")
        #expect(code("GET", "/v1/circles/\(id)/messages?after=01") == "400 cda.invalid_request")
        #expect(code("GET", "/v1/circles/\(id)/messages?after=0&limit=0") == "400 cda.invalid_request")
        #expect(code("POST", "/v1/circles/\(id)/messages?atHead=18446744073709551615") == "400 cda.invalid_request")
        #expect(code("POST", "/v1/circles/\(id)/messages?atHead=18446744073709551614") == "append")
        #expect(code("GET", "/v1/circles/\(id)/head?x=1") == "400 cda.invalid_request")
        #expect(code("GET", "/v1/circles/\(id)/welcomes") == "404 cda.resource_not_found")
        #expect(code("GET", "/v1/circles/\(id)/read-markers/x") == "404 cda.resource_not_found")
        #expect(code("GET", "/v1/circles/abc/head") == "400 cda.invalid_request")
        #expect(code("PATCH", "/v1/circles/\(id)") == "404 cda.resource_not_found")
        // Draft.22 (CDA-E04): the formation operations live under the
        // FormationID; their draft.20 paths are unassigned.
        #expect(code("PUT", "/v1/formations/\(id)") == "provision")
        #expect(code("POST", "/v1/formations/\(id)/activation") == "activate")
        #expect(code("POST", "/v1/formations/\(id)/formation-abort") == "abort")
        #expect(code("PUT", "/v1/circles/\(id)") == "404 cda.resource_not_found")
        #expect(code("POST", "/v1/circles/\(id)/activation") == "404 cda.resource_not_found")
        #expect(code("POST", "/v1/circles/\(id)/formation-abort") == "404 cda.resource_not_found")
        #expect(code("GET", "/v1/formations/\(id)/head") == "404 cda.resource_not_found")
        #expect(code("PUT", "/v1/formations/abc") == "400 cda.invalid_request")
        let route = try? Routing.classify(method: "POST", target: "/v1/formations/\(id)/activation")
        #expect(route?.formationID == id && route?.circleID == "")
        #expect(code("GET", "/" + String(repeating: "a", count: 4096)) == "414 cda.invalid_request")
        #expect(code("GET", "/v1//capabilities") == "400 cda.invalid_request")
    }

    @Test func wireJSONSpellsLikeJSONStringify() {
        let s = WireJSON.object([("a", .string("q\"\\\u{1}\n\u{7f}é/")), ("n", .int(7_776_000)), ("b", .bool(false))])
        #expect(String(decoding: s.bytes, as: UTF8.self) == "{\"a\":\"q\\\"\\\\\\u0001\\n\u{7f}é/\",\"n\":7776000,\"b\":false}")
        #expect(Syntax.isoSecond(0) == "1970-01-01T00:00:00Z")
        #expect(Syntax.isoSecond(1_796_944_336) == "2026-12-10T23:12:16Z")
    }

    @Test func strictJSONProfile() {
        #expect((try? StrictJSON.parse(Array("{\"a\":1}".utf8))) != nil)
        for bad in ["{\"a\":1.0}", "{\"a\":-1}", "{\"a\":1e2}", "{\"a\":01}", "{\"a\":1,\"a\":2}", "\u{FEFF}{}",
                    "{\"a\":12345678901234567}", "{\"a\":\"\\ud800\"}", "{\"a\":\"\u{1}\"}", "[" + String(repeating: "[", count: 16) + String(repeating: "]", count: 17)] {
            #expect((try? StrictJSON.parse(Array(bad.utf8))) == nil, "\(bad)")
        }
    }
}

@Suite struct ProviderFlowTests {
    @Test func twoMembersFormTalkRestartAndClose() async throws {
        let clock = ProviderClock()
        let provider = try await makeProvider(clock)
        let alice = TestMember(), bob = TestMember()
        let now = clock.now
        let p = try provisionBody(members: [alice, bob], issuedAt: now)
        let formation = "/v1/formations/\(p.formationID)"

        // First provision, then a replay of the same proof.
        let nonce = randomID()
        let provision = try signed(alice, now: now, "PUT", formation, json: p.body, nonce: nonce)
        var r = await provider.handle(provision)
        #expect(r.status == 201)
        let created = try object(r)
        #expect(created["state"]?.stringValue == "pending")
        #expect(created["formationID"]?.stringValue == p.formationID)
        // The provider generated the CircleID: 16 octets, canonical base64url.
        let circleID = try #require(created["circleID"]?.stringValue)
        #expect(Base64.canonicalURL(circleID, count: 16) != nil && circleID != p.formationID)
        let circle = "/v1/circles/\(circleID)"
        r = await provider.handle(provision)
        #expect(r.status == 401 && r.problemCode == "cda.nonce_replayed")
        // The creator's retry with a fresh proof answers the formation status
        // with the same CircleID.
        r = await provider.handle(try signed(alice, now: now, "PUT", formation, json: p.body))
        #expect(r.status == 200)
        #expect(try object(r)["circleID"]?.stringValue == circleID)
        // The CircleID is not a FormationID, and the FormationID is not a Circle.
        r = await provider.handle(try signed(alice, now: now, "PUT", "/v1/formations/\(circleID)", json: p.body))
        #expect(r.status == 401 && r.problemCode == "cda.authentication_failed")
        r = await provider.handle(try signed(alice, now: now, "GET", "/v1/circles/\(p.formationID)/head"))
        #expect(r.status == 401 && r.problemCode == "cda.authentication_failed")

        // Before activation only formation operations are open.
        r = await provider.handle(try signed(bob, now: now, "GET", circle + "/head"))
        #expect(r.status == 403 && r.problemCode == "cda.authorization_key_inactive")

        let confirmation = Array("{\"formationID\":\"\(p.formationID)\",\"rosterCommitment\":\"\(p.commitment)\"}".utf8)
        r = await provider.handle(try signed(alice, now: now, "POST", formation + "/activation", json: confirmation))
        #expect(r.status == 202)
        #expect(try object(r)["confirmationsReceived"]?.safeInteger == 1)
        #expect(try object(r)["circleID"]?.stringValue == circleID)
        // Every member learns the CircleID from its own activation response.
        r = await provider.handle(try signed(bob, now: now, "POST", formation + "/activation", json: confirmation))
        #expect(r.status == 200)
        #expect(try object(r)["state"]?.stringValue == "active")
        #expect(try object(r)["circleID"]?.stringValue == circleID)

        // Append, retry, conflict, fetch.
        let messageID = "m1.\(now).\(randomID())"
        let append = { (m: TestMember, payload: String, atHead: Int, id: String) throws -> ProviderRequest in
            try signed(m, now: now, "POST", circle + "/messages?atHead=\(atHead)", octets: Array(payload.utf8), messageID: id)
        }
        r = await provider.handle(try append(alice, "hello", 0, messageID))
        #expect(r.status == 201)
        #expect(try object(r)["sequence"]?.stringValue == "1")
        r = await provider.handle(try append(alice, "hello", 0, messageID))
        #expect(r.status == 200)
        r = await provider.handle(try append(alice, "other", 0, messageID))
        #expect(r.status == 409 && r.problemCode == "cda.message_id_conflict")
        r = await provider.handle(try append(bob, "late", 0, "m1.\(now).\(randomID())"))
        #expect(r.status == 409 && r.problemCode == "cda.head_changed")
        r = await provider.handle(try signed(bob, now: now, "GET", circle + "/messages?after=0"))
        #expect(r.status == 200)
        let fetched = try object(r)
        #expect(fetched["headAtRead"]?.stringValue == "1")
        #expect(fetched["messages"]?.arrayValue?.first?.objectValue?["payload"]?.stringValue == Base64.url(Array("hello".utf8)))
        r = await provider.handle(try signed(bob, now: now, "GET", circle + "/messages?after=2"))
        #expect(r.status == 400 && r.problemCode == "cda.cursor_ahead")

        // A restart keeps everything: the store is the only state.
        try await provider.restart()
        r = await provider.handle(try signed(bob, now: now, "GET", circle + "/head"))
        #expect(r.status == 200)
        #expect(try object(r)["head"]?.stringValue == "1")

        // The first Leave closes the Circle; appends stop, reads go on.
        r = await provider.handle(try signed(alice, now: now, "POST", circle + "/leave"))
        #expect(r.status == 200)
        #expect(try object(r)["finalHead"]?.stringValue == "1")
        r = await provider.handle(try append(bob, "after", 1, "m1.\(now).\(randomID())"))
        #expect(r.status == 410 && r.problemCode == "cda.circle_closed")
        r = await provider.handle(try signed(bob, now: now, "GET", circle + "/head"))
        #expect(try object(r)["state"]?.stringValue == "closed")
        await provider.close()
    }

    @Test func aStaleProofAndAForeignKeyAreRefused() async throws {
        let clock = ProviderClock()
        let provider = try await makeProvider(clock)
        let alice = TestMember(), bob = TestMember()
        let now = clock.now
        let p = try provisionBody(members: [alice, bob], issuedAt: now)
        let formation = "/v1/formations/\(p.formationID)"
        // A proof created more than 300 s ago.
        var r = await provider.handle(try signed(alice, now: now - 400, "PUT", formation, json: p.body))
        #expect(r.status == 401 && r.problemCode == "cda.signature_expired")
        // A key that is not the one the descriptor names.
        r = await provider.handle(try signed(alice, key: Curve25519.Signing.PrivateKey(), now: now, "PUT",
                                             formation, json: p.body))
        #expect(r.status == 401 && r.problemCode == "cda.authentication_failed")
        // A path FormationID other than the descriptor's.
        r = await provider.handle(try signed(alice, now: now, "PUT", "/v1/formations/\(randomID())", json: p.body))
        #expect(r.status == 401 && r.problemCode == "cda.authentication_failed")
        // Nothing of these denials reserved anything.
        #expect(try await provider.overview().circles.isEmpty)
        let circleID = try await provision(provider, p, creator: alice, now: now)
        // An outsider cannot read the Circle.
        r = await provider.handle(try signed(TestMember(), now: now, "GET", "/v1/circles/\(circleID)/head"))
        #expect(r.status == 401 && r.problemCode == "cda.authentication_failed")
        // The formation expires after 24 hours; then the Circle is gone for its members.
        clock.advance(86400 + 301)
        r = await provider.handle(try signed(bob, now: clock.now, "GET", "/v1/circles/\(circleID)/head"))
        #expect(r.status == 404 && r.problemCode == "cda.resource_not_found")
        await provider.close()
    }
}

/// Draft.22 (CDA-E04): Provider-assigned CircleIDs, the FormationID record,
/// the live ceiling, retirement without tombstones and fresh stores only.
@Suite struct FormationAdmissionTests {
    @Test func aClientNeverProposesACircleID() async throws {
        let clock = ProviderClock()
        let provider = try await makeProvider(clock)
        let alice = TestMember(), bob = TestMember()
        let now = clock.now
        // A body with a circleID names no creator key: generic 401.
        let p = try provisionBody(members: [alice, bob], issuedAt: now, extra: [("circleID", .string(randomID()))])
        let r = await provider.handle(try signed(alice, now: now, "PUT", "/v1/formations/\(p.formationID)", json: p.body))
        #expect(r.status == 401 && r.problemCode == "cda.authentication_failed")
        #expect(try await provider.overview().circles.isEmpty)
        await provider.close()
    }

    @Test func aSecondProvisionOfALiveFormationIsAConflictOrUnauthenticated() async throws {
        let clock = ProviderClock()
        let provider = try await makeProvider(clock)
        let alice = TestMember(), bob = TestMember()
        let now = clock.now
        let p = try provisionBody(members: [alice, bob], issuedAt: now)
        let circleID = try await provision(provider, p, creator: alice, now: now)
        // Same creator key, different descriptor for the same FormationID.
        let other = try provisionBody(members: [alice, bob], issuedAt: now - 1, formationID: p.formationID)
        var r = await provider.handle(try signed(alice, now: now, "PUT", "/v1/formations/\(p.formationID)", json: other.body))
        #expect(r.status == 409 && r.problemCode == "cda.circle_conflict")
        // Another key: the stored creator key decides, generic 401.
        let mallory = TestMember()
        let foreign = try provisionBody(members: [mallory, bob], issuedAt: now, formationID: p.formationID)
        r = await provider.handle(try signed(mallory, now: now, "PUT", "/v1/formations/\(p.formationID)", json: foreign.body))
        #expect(r.status == 401 && r.problemCode == "cda.authentication_failed")
        // The record is unchanged.
        let circles = try await provider.overview().circles
        #expect(circles.map(\.circleID) == [circleID] && circles.map(\.formationID) == [p.formationID])
        await provider.close()
    }

    @Test func theLiveCeilingRefusesNewAdmission() async throws {
        let clock = ProviderClock()
        let fixture = try fixtureText { $0.replacingOccurrences(of: "\"maxLiveCircles\": 100", with: "\"maxLiveCircles\": 1") }
        let provider = try await makeProvider(clock, fixture: fixture)
        #expect(provider.capabilities.offer.maxLiveCircles == 1)
        let alice = TestMember(), bob = TestMember()
        let now = clock.now
        _ = try await provision(provider, try provisionBody(members: [alice, bob], issuedAt: now), creator: alice, now: now)
        let second = try provisionBody(members: [alice, bob], issuedAt: now)
        let r = await provider.handle(try signed(alice, now: now, "PUT", "/v1/formations/\(second.formationID)", json: second.body))
        #expect(r.status == 503 && r.problemCode == "cda.provider_unavailable")
        #expect(try await provider.overview().circles.count == 1)
        await provider.close()
    }

    @Test func aCollidingCircleIDIsDrawnAgain() async throws {
        let clock = ProviderClock()
        let provider = try await makeProvider(clock)
        let alice = TestMember(), bob = TestMember()
        let now = clock.now
        let first = try provisionBody(members: [alice, bob], issuedAt: now)
        let taken = try await provision(provider, first, creator: alice, now: now)
        let second = try provisionBody(members: [alice, bob], issuedAt: now)
        let fresh = randomID()
        // The generator first repeats the FormationID, then a current CircleID.
        let draws = Mutex([second.formationID, taken, fresh])
        await provider.useCircleIDGenerator { draws.withLock { $0.removeFirst() } }
        #expect(try await provision(provider, second, creator: alice, now: now) == fresh)
        // A generator that keeps colliding is a fault, never a reused ID.
        await provider.useCircleIDGenerator { taken }
        let third = try provisionBody(members: [alice, bob], issuedAt: now)
        let r = await provider.handle(try signed(alice, now: now, "PUT", "/v1/formations/\(third.formationID)", json: third.body))
        #expect(r.status == 503)
        #expect(try await provider.overview().circles.count == 2)
        await provider.close()
    }

    @Test func retirementDeletesTheRecordAndTheFormationIDStartsAfresh() async throws {
        let clock = ProviderClock()
        let provider = try await makeProvider(clock)
        let alice = TestMember(), bob = TestMember()
        let now = clock.now
        let p = try provisionBody(members: [alice, bob], issuedAt: now)
        let circleID = try await provision(provider, p, creator: alice, now: now)
        #expect(try await provider.retire(circleID: circleID) == .deferred("pending"))
        let binding = Array("{\"formationID\":\"\(p.formationID)\",\"rosterCommitment\":\"\(p.commitment)\"}".utf8)
        var r = await provider.handle(try signed(bob, now: now, "POST", "/v1/formations/\(p.formationID)/formation-abort", json: binding))
        #expect(r.status == 200)
        #expect(try object(r)["formationOutcome"]?.stringValue == "aborted")
        #expect(try object(r)["circleID"]?.stringValue == circleID)
        #expect(try await provider.retire(circleID: circleID) == .deferred("formation-grace"))

        // After E+300 every window of the aborted formation has ended.
        clock.advance(86400 + 301)
        #expect(try await provider.retire(circleID: circleID) == .retired)
        #expect(try await provider.overview().circles.isEmpty)
        #expect(try await provider.retire(circleID: circleID) == .retired)
        let later = clock.now
        r = await provider.handle(try signed(bob, now: later, "GET", "/v1/circles/\(circleID)/head"))
        #expect(r.status == 401 && r.problemCode == "cda.authentication_failed")
        r = await provider.handle(try signed(bob, now: later, "POST", "/v1/formations/\(p.formationID)/activation", json: binding))
        #expect(r.status == 401 && r.problemCode == "cda.authentication_failed")

        // The same FormationID now provisions an unrelated Circle with a new CircleID.
        let again = try provisionBody(members: [alice, bob], issuedAt: later, formationID: p.formationID)
        let next = try await provision(provider, again, creator: alice, now: later)
        #expect(next != circleID)
        // A stale abort of the former formation carries the old R.
        r = await provider.handle(try signed(bob, now: later, "POST", "/v1/formations/\(p.formationID)/formation-abort", json: binding))
        #expect(r.status == 409 && r.problemCode == "cda.roster_commitment_conflict")
        await provider.close()
    }

    @Test func anActiveCircleIsRetiredOnlyAfterRetentionAndReceipts() async throws {
        let clock = ProviderClock()
        let provider = try await makeProvider(clock)
        let alice = TestMember(), bob = TestMember()
        let now = clock.now
        let p = try provisionBody(members: [alice, bob], issuedAt: now)
        let circleID = try await provision(provider, p, creator: alice, now: now)
        let binding = Array("{\"formationID\":\"\(p.formationID)\",\"rosterCommitment\":\"\(p.commitment)\"}".utf8)
        for m in [alice, bob] {
            _ = await provider.handle(try signed(m, now: now, "POST", "/v1/formations/\(p.formationID)/activation", json: binding))
        }
        #expect(try await provider.retire(circleID: circleID) == .deferred("active"))
        var r = await provider.handle(try signed(alice, now: now, "POST", "/v1/circles/\(circleID)/messages?atHead=0",
                                                 octets: Array("hi".utf8), messageID: "m1.\(now).\(randomID())"))
        #expect(r.status == 201)
        r = await provider.handle(try signed(alice, now: now, "POST", "/v1/circles/\(circleID)/leave"))
        #expect(r.status == 200)
        #expect(try await provider.retire(circleID: circleID) == .deferred("ordinary-access"))
        clock.advance(provider.capabilities.offer.retentionSeconds + 1)
        #expect(try await provider.retire(circleID: circleID) == .retired)
        #expect(try await provider.overview().circles.isEmpty)
        await provider.close()
    }

    @Test func anEarlierStoreIsRefusedNotMigrated() async throws {
        let directory = NSTemporaryDirectory() + "circle-provider-test-" + UUID().uuidString
        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        // A draft.20 store: schema version 1 with its custody table.
        let old = try await SQLiteDatabase.open(SQLiteConfiguration(path: directory + "/circle-provider.sqlite"), migrations: [
            SQLiteMigration(version: 1, name: "cda-local-provider-v1",
                            sql: "CREATE TABLE custody(circle_id TEXT PRIMARY KEY NOT NULL, phase TEXT NOT NULL) STRICT;"),
        ])
        await old.close()
        await #expect(throws: StoreError.self) { try await makeProvider(ProviderClock(), directory: directory) }
        do {
            _ = try await makeProvider(ProviderClock(), directory: directory)
        } catch {
            #expect(String(describing: error).contains("earlier schema"))
        }
        // A fresh store reopens fine.
        let fresh = NSTemporaryDirectory() + "circle-provider-test-" + UUID().uuidString
        let provider = try await makeProvider(ProviderClock(), directory: fresh)
        await provider.close()
        try await makeProvider(ProviderClock(), directory: fresh).close()
    }

    @Test func theFixtureMustBeDraft22WithTheLiveCeilingOnly() throws {
        let capabilities = try Capabilities(fixture: try fixtureBytes(), origin: origin)
        #expect(Capabilities.edition == "0.1.0-draft.22" && capabilities.offer.maxLiveCircles == 100)
        #expect(throws: ServiceOffer.Invalid.self) {
            try Capabilities(fixture: try fixtureText { $0.replacingOccurrences(of: "0.1.0-draft.22", with: "0.1.0-draft.20") },
                             origin: origin)
        }
        #expect(throws: ServiceOffer.Invalid.self) {
            try Capabilities(fixture: try fixtureText {
                $0.replacingOccurrences(of: "\"maxLiveCircles\": 100", with: "\"maxLiveCircles\": 100,\n    \"maxLifetimeCircleIDs\": 10000")
            }, origin: origin)
        }
    }
}

@Suite struct Ed25519NobleAgreementTests {
    /// The strict key check agrees with noble-curves (the Node provider's
    /// library) on every recorded vector.
    @Test func agreesWithNoble() throws {
        let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("Vectors/ed25519-strict-noble.txt")
        let lines = try String(contentsOf: file, encoding: .utf8).split(separator: "\n").filter { !$0.hasPrefix("#") }
        #expect(lines.count == 640)
        var valid = 0
        for line in lines {
            let parts = line.split(separator: " ")
            let expected = parts[1] == "1"
            if expected { valid += 1 }
            #expect(Ed25519Strict.isValidPublicKey(Ed25519StrictTests.bytes(String(parts[0]))) == expected, "\(parts[0])")
        }
        #expect(valid > 100)
    }
}

@Suite struct OverviewTests {
    @Test func theOverviewFollowsTheCircleAndShowsMetadataOnly() async throws {
        let clock = ProviderClock()
        let provider = try await makeProvider(clock)
        #expect(try await provider.overview().circles.isEmpty)
        let alice = TestMember(), bob = TestMember()
        let now = clock.now
        let p = try provisionBody(members: [alice, bob], issuedAt: now)
        let formation = "/v1/formations/\(p.formationID)"
        let circleID = try await provision(provider, p, creator: alice, now: now)
        let circle = "/v1/circles/\(circleID)"

        var r: ProviderResponse
        var c = try #require(try await provider.overview().circles.first)
        #expect(c.circleID == circleID && c.formationID == p.formationID)
        #expect(c.state == "pending" && c.formationOutcome == "pending")
        #expect(c.members.map(\.memberID) == [alice.memberID] + [bob.memberID])
        #expect(c.members[0].isCreator && !c.members[1].isCreator)
        #expect(c.members.allSatisfy { $0.state == "pending" })

        let confirmation = Array("{\"formationID\":\"\(p.formationID)\",\"rosterCommitment\":\"\(p.commitment)\"}".utf8)
        r = await provider.handle(try signed(alice, now: now, "POST", formation + "/activation", json: confirmation))
        #expect(r.status == 202)
        c = try #require(try await provider.overview().circles.first)
        #expect(c.members.map(\.confirmedFormation) == [true, false])
        r = await provider.handle(try signed(bob, now: now, "POST", formation + "/activation", json: confirmation))
        #expect(r.status == 200)

        let payload = "a private payload that must never reach a monitor"
        for (i, m) in [alice, bob, alice].enumerated() {
            r = await provider.handle(try signed(m, now: now, "POST", circle + "/messages?atHead=\(i)",
                                                 octets: Array(payload.utf8), messageID: "m1.\(now).\(randomID())"))
            #expect(r.status == 201)
        }

        // Bob starts a key rotation (still pending).
        let newKey = TestMember()
        let rotation = Array("{\"algorithm\":\"ed25519\",\"publicKey\":\"\(newKey.publicKey)\"}".utf8)
        r = await provider.handle(try signed(bob, now: now, "PUT",
                                             circle + "/members/\(bob.memberID)/authorization-key-rotations/\(newKey.keyID)",
                                             json: rotation))
        #expect(r.status == 201)

        c = try #require(try await provider.overview().circles.first)
        #expect(c.state == "active" && c.formationOutcome == "activated")
        #expect(c.headSequence == 3 && c.retainedMessages == 3)
        #expect(c.retainedPayloadBytes == Int64(3 * payload.utf8.count))
        #expect(c.members.map(\.retainedMessages) == [2, 1])
        #expect(c.members.map(\.state) == ["active", "active"])
        #expect(c.members.map(\.activeKeyID) == [alice.keyID, bob.keyID])
        #expect(c.members.map(\.keyCount) == [1, 2])
        #expect(c.members[0].pendingRotationExpiresAt == nil)
        // The provider stamps its own wall clock, which may have passed a
        // second boundary since `now` was read.
        let rotationExpiry = try #require(c.members[1].pendingRotationExpiresAt)
        #expect((now + 3600...clock.now + 3600).contains(rotationExpiry))

        // Metadata only: nothing in the overview carries a payload, a public
        // key or a commitment.
        let dump = String(describing: try await provider.overview())
        for secret in [payload, Base64.url(Array(payload.utf8)), alice.publicKey, bob.publicKey, newKey.publicKey, p.commitment] {
            #expect(!dump.contains(secret))
        }

        r = await provider.handle(try signed(alice, now: now, "POST", circle + "/leave"))
        #expect(r.status == 200)
        c = try #require(try await provider.overview().circles.first)
        #expect(c.state == "closed" && c.finalHead == 3)
        #expect((now...clock.now).contains(try #require(c.closedAt)))
        #expect(c.members[0].state == "departed")
        await provider.close()
    }
}
