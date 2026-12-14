// CoreSessionDriver (SDK-D21 §3, S16b-2): the Rust core's session machine
// over the FFI, signing through the Swift key, against the same
// FakeProvider as CircleSession. The request table of one scripted run is
// compared with the Swift CircleSession's table for the same script: the
// retirement rule of SDK-D21 §3 item 3, here locally; the interop suite does
// the same against both servers.
import CircleCore
import CircleFormation
import CircleMLS
import CircleSDK
import Foundation
import XCTest

/// One member's session on either path, reduced to comparable outcomes.
private protocol Path {
    var member: String { get }
    func send(_ text: String) async throws -> String
    func pull() async throws -> String
    func resumePending() async throws -> String
    func selfUpdate() async throws -> String
    func leave() async throws -> String
}

private struct SwiftPath: Path {
    let session: CircleSession
    var member: String { session.credential.memberID.text }

    func outcome(_ o: CircleCore.SendOutcome?) -> String {
        switch o {
        case let .accepted(_, sequence): "accepted \(sequence)"
        case .notAccepted: "not accepted"
        case let .pending(_, reason, _): "pending \(reason)"
        case nil: "nothing pending"
        }
    }

    func send(_ text: String) async throws -> String { outcome(try await session.send(Data(text.utf8))) }
    func pull() async throws -> String {
        let p = try await session.pull()
        return "pulled \(p.integrated) cursor \(p.cursor) head \(p.headAtRead) blocked \(p.blocked ?? "-")"
    }
    func resumePending() async throws -> String { outcome(try await session.resumePending()) }
    func selfUpdate() async throws -> String { outcome(try await session.selfUpdate()) }
    func leave() async throws -> String {
        switch try await session.leave() {
        case let .left(receipt): "left final head \(receipt.finalHead)"
        case let .pending(reason, _): "leave pending \(reason)"
        }
    }
}

private struct FFIPath: Path {
    let driver: CoreSessionDriver
    let signer: AuthorizationKeySigner
    let member: String

    func run(_ command: SessionCommand) async throws -> String {
        switch try await driver.run(command, signer: signer) {
        case let .sent(.accepted(_, sequence)): "accepted \(sequence)"
        case .sent(.notAccepted): "not accepted"
        case let .sent(.pending(_, reason, _)): "pending \(reason)"
        case .nothingPending: "nothing pending"
        case let .pulled(integrated, cursor, head, blocked, _):
            "pulled \(integrated) cursor \(cursor) head \(head) blocked \(blocked ?? "-")"
        case let .left(_, finalHead, _, _): "left final head \(finalHead)"
        case let .leavePending(reason, _): "leave pending \(reason)"
        case let .rotated(newKeyId): "rotated \(newKeyId)"
        }
    }

    func send(_ text: String) async throws -> String { try await run(.send(plaintext: Data(text.utf8), intentRef: nil)) }
    func pull() async throws -> String { try await run(.pull) }
    func resumePending() async throws -> String { try await run(.resumePending) }
    func selfUpdate() async throws -> String { try await run(.selfUpdate) }
    func leave() async throws -> String { try await run(.leave) }
}

extension FormationDeliveryDriverTests {
    private func ffiPaths() async throws -> (FFIPath, FFIPath, FakeProvider) {
        let (sa, sb, _, _, provider) = try await activated()
        let paths = try [sa, sb].map { s in
            FFIPath(
                driver: try CoreSessionDriver(
                    engine: s.engine, origin: try DeliveryOrigin(origin), circleID: s.circleID,
                    memberID: s.credential.memberID, transport: provider),
                signer: AuthorizationKeySigner(s.credential.key),
                member: s.credential.memberID.text)
        }
        return (paths[0], paths[1], provider)
    }

    /// Sends, paged Pull, an outcome-unknown 503 with an exact resend, a
    /// self-update and a Leave; returns the outcomes and the request table.
    private func script(_ a: Path, _ b: Path, _ provider: FakeProvider) async throws -> (outcomes: [String], requests: [String]) {
        var outcomes: [String] = []
        outcomes.append(try await a.send("eins"))
        for text in ["zwei", "drei", "vier"] { outcomes.append(try await b.send(text)) }
        outcomes.append(try await a.pull())
        provider.holdAppends = 1
        outcomes.append(try await a.send("fünf"))
        outcomes.append(try await a.resumePending())
        outcomes.append(try await a.resumePending())
        outcomes.append(try await b.selfUpdate())
        outcomes.append(try await a.send("sieben"))
        outcomes.append(try await b.pull())
        outcomes.append(try await b.leave())
        outcomes.append(try await a.pull())
        let circle = provider.seen.first { $0.path.hasPrefix("/v1/circles/") }?.path.split(separator: "/")[2] ?? ""
        let requests = provider.seen.drop { !$0.path.hasPrefix("/v1/circles/") }.map {
            "\($0.method) \($0.path.replacingOccurrences(of: String(circle), with: "{circle}")) \($0.member == a.member ? "A" : "B")"
        }
        return (outcomes, requests)
    }

    func testCoreSessionDriverRunsCorePullThroughTheRustCore() async throws {
        let (a, b, provider) = try await ffiPaths()
        let (outcomes, _) = try await script(a, b, provider)
        XCTAssertEqual(outcomes, [
            "accepted 1", "accepted 2", "accepted 3", "accepted 4",
            "pulled 3 cursor 4 head 4 blocked -",
            "pending circlepost.delivery_service_unavailable", "accepted 5", "nothing pending",
            "accepted 6", "accepted 7",
            "pulled 1 cursor 7 head 7 blocked -",
            "left final head 7",
            "pulled 0 cursor 7 head 7 blocked -",
        ])
        for path in [a, b] {
            XCTAssertFalse(path.driver.session.inProgress())
        }
    }

    func testCoreSessionDriverSendsTheSameRequestTableAsCircleSession() async throws {
        let (sa, sb, _, _, swiftProvider) = try await activated()
        let swift = try await script(SwiftPath(session: sa), SwiftPath(session: sb), swiftProvider)
        let (a, b, ffiProvider) = try await ffiPaths()
        let ffi = try await script(a, b, ffiProvider)
        XCTAssertEqual(ffi.outcomes, swift.outcomes)
        XCTAssertEqual(ffi.requests, swift.requests)
    }

    func testARefusingKeyStoreSendsNothing() async throws {
        let (a, _, provider) = try await ffiPaths()
        final class Locked: AuthorizationSigner, @unchecked Sendable {
            let id: String
            init(_ id: String) { self.id = id }
            func keyId() -> String { id }
            func sign(message: Data) throws -> Data { throw SignerError.KeyStore(message: "device locked") }
        }
        let before = provider.seen.count
        do {
            _ = try await a.driver.run(.pull, signer: Locked(a.signer.keyId()))
            XCTFail("signed without a key")
        } catch let error as SessionException {
            XCTAssertTrue("\(error)".contains("device locked"), "\(error)")
        }
        XCTAssertEqual(provider.seen.count, before)
        XCTAssertFalse(a.driver.session.inProgress())
    }
}
