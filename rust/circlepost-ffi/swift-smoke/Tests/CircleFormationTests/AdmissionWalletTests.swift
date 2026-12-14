// CSDK-CA-001 (PROPOSED) on the Swift side: the AdmissionWallet asks an
// in-process issuer for type-2 tokens (blind signing with swift-crypto's
// `_RSA.BlindSigning` and the RFC 9578 A.2 issuer key), stores them per
// profile directory and origin, and FormationDeliveryDriver sends a bound
// token with every provision. Evidence for the SDK's own logic only; not a
// conformance run against a real provider.
import _CryptoExtras
import CircleFormation
import CircleMLS
import CircleSDK
import Crypto
import Foundation
import XCTest

/// An issuer and redeemer in front of a FakeProvider: answers
/// `POST /v1/admission/tokens`, checks the admission token on every provision
/// and keeps a spent set, and passes all other requests through.
final class AdmissionFront: CirclePostTransport, @unchecked Sendable {
    let inner: FakeProvider
    let key: _RSA.BlindSigning.PrivateKey<SHA384>
    let spki = Data(hex: rfc9578IssuerSPKIHex)
    let enrollment = Data(repeating: 0x5A, count: 32)
    private let lock = NSLock()
    /// Responses to issuance requests before normal handling.
    var issuanceScript: [HTTPResponse] = []
    /// `403 admission_required` answers to provisions before normal handling.
    var refuseProvisions = 0
    private(set) var issued = 0
    private(set) var issuanceRequests = 0
    private(set) var provisionTokens: [String?] = []
    private var spent: Set<String> = []

    init(_ inner: FakeProvider) throws {
        self.inner = inner
        key = try _RSA.BlindSigning.PrivateKey(
            pemRepresentation: rfc9578IssuerPEM, parameters: .RSABSSA_SHA384_PSS_Deterministic)
    }

    var tokenKeyID: Data { Data(SHA256.hash(data: spki)) }

    func capability(maxTokens: UInt64 = 3, required: [String] = ["provision"], attesters: [String] = ["enrollment-token"]) throws
        -> ClientAdmissionCapability
    {
        let list = { (items: [String]) in "[" + items.map { "\"\($0)\"" }.joined(separator: ",") + "]" }
        let json = """
        {"profile":"circlepost-client-admission-v1","required":\(list(required)),"attesters":\(list(attesters)),
         "tokenType":2,"issuerKeys":[{"tokenKeyID":"\(tokenKeyID.base64URL)","publicKey":"\(spki.base64URL)","notAfter":4102444800}],
         "issuance":{"maxTokensPerRequest":\(maxTokens),"tokensPerCredentialPerDay":100,"requestsPerMinute":10},
         "newCirclesPerHour":10}
        """
        return try ClientAdmissionCapability(json: StrictJSON.parse(Data(json.utf8)))
    }

    func send(_ request: SignedRequest, responseLimit: Int) async throws -> HTTPResponse {
        let path = String(request.targetURI.dropFirst(origin.count))
        if request.method == "POST", path == "/v1/admission/tokens" {
            return lock.withLock { issue(request) }
        }
        if request.method == "PUT", path.hasPrefix("/v1/formations/") {
            let token = request.headers.first { $0.name == "CirclePost-Admission-Token" }?.value
            let refusal: HTTPResponse? = lock.withLock {
                provisionTokens.append(token)
                if refuseProvisions > 0 {
                    refuseProvisions -= 1
                    return FakeProvider.problem(403, "circlepost.admission_required")
                }
                // An identical retry of an accepted provision is not evaluated.
                if token == nil, inner.circleID(formation: String(path.dropFirst("/v1/formations/".count))) != nil { return nil }
                guard let token, let raw = Base64URL.decodeCanonical(token, length: 354),
                      (try? admissionVerifyToken(publicKeySpki: spki, originAuthority: "delivery.example", token: raw)) != nil,
                      !spent.contains(token)
                else { return FakeProvider.problem(403, "circlepost.admission_required") }
                return nil
            }
            if let refusal { return refusal }
            // Spent only with the reservation: a 503 leaves it unspent.
            let response = try await inner.send(request, responseLimit: responseLimit)
            if let token, (200..<300).contains(response.status) { lock.withLock { _ = spent.insert(token) } }
            return response
        }
        return try await inner.send(request, responseLimit: responseLimit)
    }

    private func issue(_ request: SignedRequest) -> HTTPResponse {
        issuanceRequests += 1
        XCTAssertEqual(request.headers.first { $0.name == "Content-Type" }?.value, "application/json")
        XCTAssertNil(request.headers.first { $0.name == "Signature" }, "issuance carries no CirclePost proof")
        if !issuanceScript.isEmpty { return issuanceScript.removeFirst() }
        guard let body = request.body, let json = try? JSONSerialization.jsonObject(with: body) as? [String: Any],
              let evidence = json["evidence"] as? [String: Any], evidence["token"] as? String == enrollment.base64URL,
              let blinded = json["blindedMessages"] as? [String]
        else { return FakeProvider.problem(403, "circlepost.admission_rejected") }
        XCTAssertEqual(json["attester"] as? String, "enrollment-token")
        XCTAssertEqual(json["tokenKeyID"] as? String, tokenKeyID.base64URL)
        let signatures = blinded.map { b64 -> String in
            let message = Base64URL.decodeCanonical(b64, length: 256)!
            return Data(try! key.blindSignature(for: message).rawRepresentation).base64URL
        }
        issued += signatures.count
        return FakeProvider.json(200, ["tokenKeyID": tokenKeyID.base64URL, "blindSignatures": signatures])
    }
}

final class AdmissionWalletTests: XCTestCase {
    var directories: [URL] = []

    override func tearDown() {
        for d in directories { try? FileManager.default.removeItem(at: d) }
    }

    func profileDirectory() throws -> URL {
        let d = FileManager.default.temporaryDirectory.appendingPathComponent("admission-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
        directories.append(d)
        return d
    }

    func wallet(_ front: AdmissionFront, _ directory: URL, maxTokens: UInt64 = 3, clock: TestClock? = nil) throws -> AdmissionWallet {
        let now: @Sendable () -> UInt64
        if let clock { now = { clock.now } } else { now = { UInt64(Date().timeIntervalSince1970) } }
        return try AdmissionWallet(
            directory: directory,
            client: CirclePostClient(origin: try DeliveryOrigin(origin), transport: front),
            capability: try front.capability(maxTokens: maxTokens),
            attesters: [try EnrollmentTokenAttester(token: front.enrollment)],
            clock: now)
    }

    func testRefillBindingReleaseAndProfileSeparation() async throws {
        let front = try AdmissionFront(FakeProvider())
        let dir = try profileDirectory()
        let w = try wallet(front, dir)
        try await w.prepare()
        XCTAssertEqual(front.issued, 3, "one request for maxTokensPerRequest")
        let v1 = try await w.available()
        XCTAssertEqual(v1, 3)
        try await w.prepare()
        XCTAssertEqual(front.issuanceRequests, 1, "no refill while two or more are left")

        let firstToken = try await w.token(for: .provision(formationID: "f1"))
        let first = try XCTUnwrap(firstToken)
        XCTAssertEqual(first.utf8.count, 472)
        let v2 = try await w.token(for: .provision(formationID: "f1"))
        XCTAssertEqual(v2, first, "a retry gets the same token")
        let raw = try XCTUnwrap(Base64URL.decodeCanonical(first, length: 354))
        XCTAssertNoThrow(try admissionVerifyToken(publicKeySpki: front.spki, originAuthority: "delivery.example", token: raw))

        // Durable: a new wallet on the same profile directory sees the binding.
        let again = try wallet(front, dir)
        let v3 = try await again.token(for: .provision(formationID: "f1"))
        XCTAssertEqual(v3, first)
        let v4 = try await again.available()
        XCTAssertEqual(v4, 2)
        let file = dir.appendingPathComponent("admission-delivery.example.json")
        let mode = try FileManager.default.attributesOfItem(atPath: file.path)[.posixPermissions] as? Int
        XCTAssertEqual(mode, 0o600)

        try await again.release(.provision(formationID: "f1"))
        let admitted = try await again.token(for: .provision(formationID: "f1"))
        XCTAssertNil(admitted, "an admitted provision is retried without a token")
        let second = try await again.token(for: .provision(formationID: "f2"))
        XCTAssertNotNil(second)
        XCTAssertNotEqual(second, first, "a released token is never handed out again")
        let v5 = try await again.available()
        XCTAssertEqual(v5, 1)
        try await again.forget(formationID: "f1")
        let v7 = try await again.token(for: .activation(formationID: "f2", memberID: "m"))
        XCTAssertNotNil(v7)
        XCTAssertNotEqual(v7, second, "each binding has its own token")

        // Another profile shares nothing (CA-3).
        let other = try wallet(front, try profileDirectory())
        let v6 = try await other.available()
        XCTAssertEqual(v6, 0)
    }

    func testRateLimitIsHonouredAndNoAttesterIsUnavailable() async throws {
        let front = try AdmissionFront(FakeProvider())
        let clock = TestClock(1_800_000_000)
        let w = try wallet(front, try profileDirectory(), clock: clock)
        front.issuanceScript = [FakeProvider.problem(429, "circlepost.rate_limited", retryAfter: 40)]
        do {
            _ = try await w.token(for: .provision(formationID: "f1"))
            XCTFail("an empty wallet cannot bind a token while rate-limited")
        } catch let AdmissionError.rateLimited(notBefore) {
            XCTAssertEqual(notBefore, 1_800_000_040)
        }
        do {
            try await w.prepare()
            XCTFail("no issuance request before Retry-After")
        } catch AdmissionError.rateLimited {}
        XCTAssertEqual(front.issuanceRequests, 1)
        clock.sleep(40)
        let afterWait = try await w.token(for: .provision(formationID: "f1"))
        XCTAssertNotNil(afterWait)
        XCTAssertEqual(front.issuanceRequests, 2)

        XCTAssertThrowsError(try AdmissionWallet(
            directory: try profileDirectory(),
            client: CirclePostClient(origin: try DeliveryOrigin(origin), transport: front),
            capability: try front.capability(attesters: ["apple-app-attest"]),
            attesters: [try EnrollmentTokenAttester(token: front.enrollment)])) { error in
            XCTAssertEqual(error as? AdmissionError, .admissionUnavailable)
        }
        XCTAssertThrowsError(try EnrollmentTokenAttester(base64URL: "short"))
        XCTAssertFalse(String(describing: try EnrollmentTokenAttester(token: front.enrollment)).contains(front.enrollment.base64URL))
    }
}

extension FormationDeliveryDriverTests {
    func admittedDriver(_ d: Device, _ front: AdmissionFront, _ clock: TestClock, _ wallet: AdmissionWallet) -> FormationDeliveryDriver {
        FormationDeliveryDriver(
            engine: d.engine,
            client: CirclePostClient(origin: try! DeliveryOrigin(origin), transport: front),
            credential: d.credential,
            maxWait: 10,
            admission: wallet,
            clock: { clock.now },
            sleep: { clock.sleep($0) })
    }

    func testProvisionCarriesABoundTokenAndRetriesOnceAfterARefusal() async throws {
        let h = UInt64(Date().timeIntervalSince1970) - 7200
        let (a, _) = try formed(at: h)
        let clock = TestClock(h + 700)
        let provider = FakeProvider()
        let front = try AdmissionFront(provider)
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("admission-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let wallet = try AdmissionWallet(
            directory: dir, client: CirclePostClient(origin: try DeliveryOrigin(origin), transport: front),
            capability: try front.capability(), attesters: [try EnrollmentTokenAttester(token: front.enrollment)],
            clock: { clock.now })

        // A 503 first: the retry carries the same token.
        provider.script = [FakeProvider.problem(503, "circlepost.delivery_service_unavailable", retryAfter: 3)]
        _ = try await admittedDriver(a, front, clock, wallet).run(formationID: a.formationID)
        XCTAssertGreaterThanOrEqual(front.provisionTokens.count, 2)
        XCTAssertNotNil(front.provisionTokens[0])
        XCTAssertEqual(front.provisionTokens[0], front.provisionTokens[1], "a 503 retry sends the same token")
        XCTAssertTrue(front.provisionTokens.dropFirst(2).allSatisfy { $0 == nil },
                      "after acceptance, identical retries carry no token: \(front.provisionTokens.count)")
        XCTAssertNotNil(provider.circleID(formation: a.formationID))
        let v7 = try await wallet.available()
        XCTAssertEqual(v7, 2, "the spent token was released")
    }

    func testARefusedTokenIsReplacedOnceAndASecondRefusalPausesTheCore() async throws {
        let h = UInt64(Date().timeIntervalSince1970) - 7200
        let clock = TestClock(h + 700)
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("admission-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        // One refusal: replaced once, then provisioned.
        let (a, _) = try formed(at: h)
        let provider = FakeProvider()
        let front = try AdmissionFront(provider)
        let wallet = try AdmissionWallet(
            directory: dir, client: CirclePostClient(origin: try DeliveryOrigin(origin), transport: front),
            capability: try front.capability(), attesters: [try EnrollmentTokenAttester(token: front.enrollment)],
            clock: { clock.now })
        front.refuseProvisions = 1
        _ = try await admittedDriver(a, front, clock, wallet).run(formationID: a.formationID)
        XCTAssertGreaterThanOrEqual(front.provisionTokens.count, 2)
        XCTAssertNotNil(front.provisionTokens[1])
        XCTAssertNotEqual(front.provisionTokens[0], front.provisionTokens[1], "the refused token is not sent again")
        XCTAssertNotNil(provider.circleID(formation: a.formationID))

        // Two refusals: the second reaches the core, which pauses.
        let (c, _) = try formed(at: h)
        let provider2 = FakeProvider()
        let front2 = try AdmissionFront(provider2)
        front2.refuseProvisions = 2
        let wallet2 = try AdmissionWallet(
            directory: dir, client: CirclePostClient(origin: try DeliveryOrigin(origin), transport: front2),
            capability: try front2.capability(), attesters: [try EnrollmentTokenAttester(token: front2.enrollment)],
            clock: { clock.now })
        let run = try await admittedDriver(c, front2, clock, wallet2).run(formationID: c.formationID)
        guard case let .idle(reason, status) = run else { return XCTFail("\(run)") }
        XCTAssertEqual(front2.provisionTokens.count, 2, "exactly one retry with a fresh token: \(reason)")
        XCTAssertNotEqual(front2.provisionTokens[0], front2.provisionTokens[1])
        XCTAssertNil(status.circleId)
        XCTAssertNil(provider2.circleID(formation: c.formationID))
    }
}
