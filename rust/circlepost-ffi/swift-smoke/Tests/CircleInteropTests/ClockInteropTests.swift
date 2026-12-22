// S05: time-dependent lifecycle against the CirclePost local reference provider
// harness, using its loopback test clock (POST /clock on the control
// listener; the clients follow the same offset): a retention gap is detected
// by Pull as `circlepost.cursor_expired` and blocks the lagging endpoint at its
// durable cursor (CP-MLS-001: no skip), while the reconciled endpoint keeps
// sending; after closure plus the retention period the provider answers a
// generic 404 (CP-CL-001). Needs a harness of its own: its clock only moves
// forward. Local interop evidence only; no conformance claim.
import CirclePost
import Foundation
import XCTest

/// Loses every Append before it reaches the Delivery Service.
private struct AppendLosingTransport: CirclePostTransport {
    let inner: any CirclePostTransport
    func send(_ request: SignedRequest, responseLimit: Int) async throws -> HTTPResponse {
        if request.method == "POST", request.targetURI.contains("/messages?") { throw TransportError.network("lost") }
        return try await inner.send(request, responseLimit: responseLimit)
    }
}

final class ClockInteropTests: XCTestCase {
    /// CP-MLS-001 §9 (CP-E06): in a quiet Circle a record that was never
    /// accepted is released once its admission window is over.
    func testAnExpiredRecordInAQuietCircleIsReleased() async throws {
        let harness = try Harness.fromEnvironment()
        guard harness.control != nil else { throw XCTSkip("harness started without --control-port") }
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let members = try harness.formed(2, labels: ["Anna", "Ben"], dir: dir)
        let (a, b) = (members[0], members[1])
        let circle = try await harness.activate(members)
        let clock = harness.clock
        let offline = CirclePostClient(
            origin: try DeliveryOrigin(harness.origin), transport: AppendLosingTransport(inner: harness.transport), clock: { Int64(clock.now) })
        let lossy = CircleSession(engine: a.engine, client: offline, credential: a.credential, circleID: circle, clock: { clock.now })
        guard case let .pending(id, _, _) = try await lossy.send(Data("verloren".utf8)) else { return XCTFail("send") }

        try await harness.advanceClock(by: 86_401)
        let sa = try harness.session(a, circle), sb = try harness.session(b, circle)
        let resumed = try await sa.resumePending()
        XCTAssertEqual(resumed, .notAccepted(messageID: id))
        guard case .accepted(_, 1) = try await sa.send(Data("neu".utf8)) else { return XCTFail("send after release") }
        let pulled = try await sb.pull()
        XCTAssertNil(pulled.blocked)
        XCTAssertEqual(try plaintexts(sb), ["neu"])
    }

    func testRetentionGapBlocksTheLaggingMemberAndClosureExpires() async throws {
        let harness = try Harness.fromEnvironment()
        guard harness.control != nil else { throw XCTSkip("harness started without --control-port") }
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let members = try harness.formed(2, labels: ["Anna", "Ben"], dir: dir)
        let (a, b) = (members[0], members[1])
        let circle = try await harness.activate(members)
        let client = try harness.client
        let sa = try harness.session(a, circle), sb = try harness.session(b, circle)
        let retention = try await client.head(circle, as: a.credential).minimumRetentionSeconds

        for text in ["eins", "zwei", "drei"] {
            guard case .accepted = try await sa.send(Data(text.utf8)) else { return XCTFail("send \(text)") }
        }
        // B never pulls; the three records outlive the retention period.
        try await harness.advanceClock(by: retention + 1)

        let gap = try await sb.pull()
        XCTAssertEqual(gap.cursor, 0)
        XCTAssertEqual(gap.integrated, 0)
        XCTAssertEqual(gap.blocked, "retention_gap: sequences 1..3 expired before integration")
        let blocked = try b.engine.status(circleId: circle.text)
        XCTAssertEqual(blocked.cursor, 0)
        XCTAssertNotNil(blocked.blocked)
        let head = try await client.head(circle, as: b.credential)
        XCTAssertEqual(head.head, 3)
        XCTAssertEqual(head.retentionFloor, 4)
        do {
            _ = try await sb.send(Data("Ben".utf8))
            XCTFail("send while blocked")
        } catch let error as CircleSessionError {
            guard case .blocked = error else { return XCTFail("\(error)") }
        }
        // Sticky: a later Pull does not skip or resume.
        let again = try await sb.pull()
        XCTAssertEqual(again.cursor, 0)
        XCTAssertNotNil(again.blocked)

        // A is reconciled at the head and keeps going.
        guard case .accepted(_, 4) = try await sa.send(Data("vier".utf8)) else { return XCTFail("send after gap") }

        // Recovery is abandonment (or a new Circle). B erases and leaves.
        try sb.erase(abandon: true)
        guard case let .left(receipt) = try await sa.leave() else { return XCTFail("leave") }
        XCTAssertEqual(receipt.finalHead, 4)
        try sa.erase()

        // After closedAt + R the Circle is a generic 404.
        try await harness.advanceClock(by: retention + 1)
        for m in [a, b] {
            do {
                _ = try await client.head(circle, as: m.credential)
                XCTFail("closed Circle still served after retention")
            } catch let CirclePostError.problem(problem, _) {
                XCTAssertEqual(problem.status, 404)
                XCTAssertEqual(problem.code, "circlepost.resource_not_found")
            }
        }
    }
}
