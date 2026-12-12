// CSDK-CA-001 (PROPOSED) over real loopback HTTP: the candidate optional
// profile CP-CA-001 with the enrollment-token attester against a local
// provider started by `CIRCLE_INTEROP_ADMISSION=provision|activation
// scripts/circle-s04-interop.sh`, which generates the issuer key and the
// enrollment token. Skipped without them. Local interop evidence only; no
// conformance claim (CP-CA-001 §9 stays NOT_RUN).
import CircleCore
import CircleFormation
import CircleMLS
import CircleSDK
import Foundation
import XCTest

final class AdmissionInteropTests: XCTestCase {
    func testEnrollmentTokensAdmitAFormationAndAMissingTokenIsRefused() async throws {
        let harness = try Harness.fromEnvironment()
        guard let enrollment = ProcessInfo.processInfo.environment["CIRCLEPOST_S04_ENROLLMENT"] else {
            throw XCTSkip("no admission configuration (CIRCLE_INTEROP_ADMISSION)")
        }
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let client = try harness.client
        let discovered = try await client.capabilities()
        let capability = try XCTUnwrap(discovered.clientAdmission, "the provider advertises clientAdmission")
        let attester = try EnrollmentTokenAttester(base64URL: enrollment)
        func profile(_ name: String) throws -> URL {
            let d = dir.appendingPathComponent("profile-\(name)")
            try FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
            return d
        }
        func wallet(_ name: String, _ attesters: [any AdmissionAttester] = [attester]) throws -> AdmissionWallet {
            try AdmissionWallet(directory: try profile(name), client: client, capability: capability, attesters: attesters,
                                clock: { harness.clock.now })
        }

        // A wrong enrollment token gets no tokens.
        let stranger = try wallet("stranger", [try EnrollmentTokenAttester(token: Data(repeating: 1, count: 32))])
        do {
            try await stranger.prepare()
            XCTFail("issuance for an unknown enrollment token")
        } catch let CirclePostError.problem(problem, _) {
            XCTAssertEqual(problem.status, 403)
            XCTAssertEqual(problem.code, "circlepost.admission_rejected")
        }
        let none = try await stranger.available()
        XCTAssertEqual(none, 0)

        // Without a token the provision is refused and the core pauses.
        let refused = try harness.formed(2, labels: ["Eve", "Finn"], dir: try profile("refused"))
        let run = try await harness.driver(refused[0], maxWait: 0).run(formationID: refused[0].formationID)
        guard case let .idle(_, paused) = run else { return XCTFail("\(run)") }
        XCTAssertNil(paused.circleId, "nothing was reserved")
        XCTAssertNotEqual(paused.stage, .activated)

        // With one wallet per member profile the formation activates. Each
        // wallet asks for maxTokensPerRequest tokens once.
        let members = try harness.formed(2, labels: ["Anna", "Ben"], dir: try profile("admitted"))
        let wallets = [try wallet("anna"), try wallet("ben")]
        let circle = try await harness.activate(members, admission: wallets)
        let max = Int(min(capability.maxTokensPerRequest, 64))
        let left = try await wallets[0].available()
        let activation = capability.requiredForActivation
        XCTAssertEqual(left, activation ? max - 2 : max - 1, "one token for provision, one more if activation requires it")
        let inviteeLeft = try await wallets[1].available()
        XCTAssertEqual(inviteeLeft, activation ? max - 1 : 0,
                       "the invitee spends a token only when activation requires one")

        // The admitted Circle serves Core as usual.
        let session = try harness.session(members[0], circle)
        _ = try await session.send(Data("admitted".utf8))
        let other = try harness.session(members[1], circle)
        _ = try await other.pull()
        XCTAssertEqual(try plaintexts(other), ["admitted"])
    }
}
