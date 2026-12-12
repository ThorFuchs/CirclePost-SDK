import Foundation
import XCTest
@testable import CircleSDK

/// End-to-end URLSession behaviour against a loopback HTTP server. Plain HTTP
/// is used only here; `DeliveryOrigin` admits https origins exclusively.
final class URLSessionTransportTests: XCTestCase {
    let transport = URLSessionTransport(timeout: 10)

    func request(_ server: TestHTTPServer, path: String = "/v1/capabilities", method: String = "GET",
                 headers: [(name: String, value: String)] = [("Cache-Control", "no-store, no-cache")], body: Data? = nil) -> SignedRequest {
        SignedRequest(method: method, targetURI: server.baseURL + path, headers: headers, body: body, signatureBase: "")
    }

    func testRoundTripAndRequestHeaders() async throws {
        let server = try TestHTTPServer { _ in
            TestHTTPServer.response(status: 201, headers: [("Cache-Control", "no-store"), ("Content-Type", "application/json")],
                                    body: Data("{\"ok\":1}".utf8))
        }
        let payload = Data("payload".utf8)
        let headers: [(name: String, value: String)] = [
            ("CirclePost-Member-ID", "EBESExQVFhcYGRobHB0eHw"), ("Content-Type", "application/octet-stream"),
            ("CirclePost-Message-ID", "m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA"), ("Cache-Control", "no-store, no-cache"),
        ]
        let response = try await transport.send(
            request(server, path: "/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?atHead=41", method: "POST", headers: headers, body: payload),
            responseLimit: 16_384
        )
        XCTAssertEqual(response.status, 201)
        XCTAssertEqual(response.header("cache-control"), "no-store")
        XCTAssertEqual(response.body, Data("{\"ok\":1}".utf8))

        let seen = try XCTUnwrap(server.requests.first)
        XCTAssertEqual(seen.requestLine, "POST /v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?atHead=41 HTTP/1.1")
        XCTAssertEqual(seen.header("Cache-Control"), "no-store, no-cache")
        XCTAssertEqual(seen.header("Accept-Encoding"), "identity")
        XCTAssertEqual(seen.header("CirclePost-Message-ID"), "m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA")
        XCTAssertEqual(seen.header("Content-Type"), "application/octet-stream")
        XCTAssertNil(seen.header("Cookie"))
        XCTAssertNil(seen.header("Authorization"))
        XCTAssertEqual(seen.body, payload)
    }

    func testRedirectIsNotFollowed() async throws {
        let server = try TestHTTPServer { req in
            req.requestLine.hasPrefix("GET /v1/capabilities ")
                ? TestHTTPServer.response(status: 307, headers: [("Location", "/elsewhere"), ("Cache-Control", "no-store")])
                : TestHTTPServer.response(status: 200, headers: [("Cache-Control", "no-store")])
        }
        let response = try await transport.send(request(server), responseLimit: 16_384)
        XCTAssertEqual(response.status, 307)
        XCTAssertEqual(server.requests.count, 1, "redirect target must never be requested")
        XCTAssertThrowsError(try ResponseValidator.validate(response, for: .getCapabilities)) { error in
            XCTAssertEqual(error as? CirclePostError, .untrustedResponse("getCapabilities 307: redirect refused"))
        }
    }

    func testDeclaredOversizeBodyIsRefused() async throws {
        let server = try TestHTTPServer { _ in
            TestHTTPServer.response(status: 200, headers: [("Cache-Control", "no-store")], body: Data(count: 20_000))
        }
        do {
            _ = try await transport.send(request(server), responseLimit: 16_384)
            XCTFail("oversize body accepted")
        } catch let error as TransportError {
            XCTAssertEqual(error, .responseTooLarge(limit: 16_384))
        }
    }

    func testStreamedOversizeBodyIsRefused() async throws {
        // No Content-Length: the bound is enforced while streaming.
        let server = try TestHTTPServer { _ in
            Data("HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n".utf8) + Data(count: 40_000)
        }
        do {
            _ = try await transport.send(request(server), responseLimit: 16_384)
            XCTFail("oversize streamed body accepted")
        } catch let error as TransportError {
            XCTAssertEqual(error, .responseTooLarge(limit: 16_384))
        }
    }

    func testCookiesAreNeitherStoredNorSent() async throws {
        let server = try TestHTTPServer { _ in
            TestHTTPServer.response(status: 200, headers: [("Cache-Control", "no-store"), ("Set-Cookie", "session=abc; Path=/")])
        }
        _ = try await transport.send(request(server), responseLimit: 16_384)
        _ = try await transport.send(request(server), responseLimit: 16_384)
        XCTAssertEqual(server.requests.count, 2)
        XCTAssertNil(server.requests[1].header("Cookie"))
    }

    func testConnectionFailureIsNetworkError() async throws {
        let server = try TestHTTPServer { _ in Data() }
        let url = server.baseURL
        server.stop()
        let req = SignedRequest(method: "GET", targetURI: url + "/v1/capabilities", headers: [], body: nil, signatureBase: "")
        do {
            _ = try await transport.send(req, responseLimit: 16_384)
            XCTFail("expected failure")
        } catch let error as TransportError {
            guard case .network = error else { return XCTFail("\(error)") }
        }
    }

    func testLoopbackSendsTheExactTargetToTheLocalListenerOnly() async throws {
        let server = try TestHTTPServer { _ in
            TestHTTPServer.response(status: 200, headers: [("Cache-Control", "no-store"), ("Content-Type", "application/json")],
                                    body: Data("{}".utf8))
        }
        let port = try XCTUnwrap(UInt16(server.baseURL.split(separator: ":").last ?? ""))
        let loopback = try XCTUnwrap(URLSessionTransport(loopbackPort: port))
        let signed = SignedRequest(
            method: "GET", targetURI: "https://delivery.example:8443/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?after=7",
            headers: [("Cache-Control", "no-store, no-cache")], body: nil, signatureBase: "")
        _ = try await loopback.send(signed, responseLimit: 16_384)
        XCTAssertEqual(server.requests.first?.requestLine, "GET /v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?after=7 HTTP/1.1")
        XCTAssertNil(URLSessionTransport(loopbackPort: port, host: "delivery.example"), "loopback hosts only")
        XCTAssertNil(URLSessionTransport(loopbackPort: 0))
        // The ordinary transport never rewrites.
        XCTAssertEqual(try URLSessionTransport.urlRequest(for: signed).url?.absoluteString, signed.targetURI)
    }
}
