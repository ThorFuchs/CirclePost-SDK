// Core/Pull through the Rust core (SDK-D21 §3, S16b-2): the core's session
// machine prepares, signs and checks every request; this driver only sends
// each prepared request once over a CirclePostTransport and hands the raw
// answer back. Signing stays on the platform: the core calls the
// `AuthorizationSigner` callback with the RFC 9421 signature base, so the
// private key never enters Rust memory (owner decision 2026-12-14).
//
// Until the interop suite shows identical request tables for both paths
// (SDK-D21 §3 item 3), this driver exists next to `CircleSession`.
import CircleMLS
import CircleSDK
import Crypto
import Foundation

/// An `AuthorizationKey` (Keychain or in-memory store) as the core's signer.
public final class AuthorizationKeySigner: AuthorizationSigner, @unchecked Sendable {
    public let key: CircleSDK.AuthorizationKey

    public init(_ key: CircleSDK.AuthorizationKey) {
        self.key = key
    }

    public func keyId() -> String { key.keyID.text }

    public func sign(message: Data) throws -> Data {
        do {
            return Data(try key.privateKey.signature(for: message))
        } catch {
            throw SignerError.KeyStore(message: "\(error)")
        }
    }
}

/// One Member's Core/Pull session for one Circle, run by the Rust core.
public struct CoreSessionDriver: Sendable {
    public let session: CoreSession
    public let transport: CirclePostTransport
    let clock: @Sendable () -> UInt64

    public init(
        engine: CircleMls,
        origin: DeliveryOrigin,
        circleID: CircleID,
        memberID: MemberID,
        transport: CirclePostTransport,
        clock: @escaping @Sendable () -> UInt64 = { UInt64(Date().timeIntervalSince1970) }
    ) throws {
        session = try CoreSession(engine: engine, deliveryOrigin: origin.text, circleId: circleID.text, memberId: memberID.text)
        self.transport = transport
        self.clock = clock
    }

    /// Runs `command` to its completion. `signer` is the active key; `next`
    /// the retained new key of a rotation. Throws `SessionException`.
    public func run(
        _ command: SessionCommand,
        signer: AuthorizationSigner,
        next: AuthorizationSigner? = nil
    ) async throws -> SessionCompletion {
        var step = try session.start(command: command, signer: signer, next: next, now: clock())
        while true {
            switch step {
            case let .done(completion):
                return completion
            case .ignored:
                // Only an answer to a request not in flight is ignored; the
                // driver passes exactly one answer per request.
                preconditionFailure("the core ignored the answer to its own request")
            case let .send(id, request):
                let result = await exchange(request)
                step = try session.onResponse(id: id, result: result, signer: signer, next: next, now: clock())
            }
        }
    }

    /// Sends one prepared request exactly once.
    func exchange(_ request: CoreHttpRequest) async -> CoreHttpResult {
        let signed = SignedRequest(
            method: request.method,
            targetURI: request.targetUri,
            headers: request.headers.map { (name: $0.name, value: $0.value) },
            body: request.body)
        let limit = Int(clamping: request.responseLimit)
        do {
            let response = try await transport.send(signed, responseLimit: limit)
            let headers = response.headers.sorted { $0.key < $1.key }.map { CoreHttpHeader(name: $0.key, value: $0.value) }
            return .response(response: CoreHttpResponse(status: UInt16(clamping: response.status), headers: headers, body: response.body))
        } catch let error as TransportError {
            let failure: CoreTransportFailure = switch error {
            case let .network(message): .network(message: message)
            case let .responseTooLarge(limit): .responseTooLarge(limit: UInt64(limit))
            case .responseHeadersTooLarge: .responseHeadersTooLarge
            case let .invalidRequest(message): .invalidRequest(message: message)
            }
            return .failure(failure: failure)
        } catch {
            return .failure(failure: .network(message: "\(error)"))
        }
    }
}
