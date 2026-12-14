import Foundation
@testable import CirclePost

/// Records sent requests and answers from a queue of canned results.
final class MockTransport: CirclePostTransport, @unchecked Sendable {
    private let lock = NSLock()
    private var queue: [Result<HTTPResponse, TransportError>]
    private var sentRequests: [(SignedRequest, Int)] = []

    init(_ results: [Result<HTTPResponse, TransportError>]) {
        queue = results
    }

    var sent: [(request: SignedRequest, limit: Int)] { lock.withLock { sentRequests.map { ($0.0, $0.1) } } }

    func send(_ request: SignedRequest, responseLimit: Int) async throws -> HTTPResponse {
        let next: Result<HTTPResponse, TransportError> = lock.withLock {
            sentRequests.append((request, responseLimit))
            return queue.isEmpty ? .failure(.network("mock exhausted")) : queue.removeFirst()
        }
        return try next.get()
    }
}

extension HTTPResponse {
    /// A CirclePost-conforming JSON response with Cache-Control: no-store.
    static func json(_ status: Int, _ body: Data, media: String = "application/json", extra: [String: String] = [:]) -> HTTPResponse {
        var headers = ["Cache-Control": "no-store", "Content-Type": media]
        headers.merge(extra) { _, new in new }
        return HTTPResponse(status: status, headers: headers, body: body)
    }

    static func json(_ status: Int, _ text: String, media: String = "application/json", extra: [String: String] = [:]) -> HTTPResponse {
        json(status, Data(text.utf8), media: media, extra: extra)
    }

    static func problem(_ status: Int, code: String, extra: [String: String] = [:], fields: String = "") -> HTTPResponse {
        let body = #"{"type":"about:blank","title":"t","status":\#(status),"code":"\#(code)"\#(fields)}"#
        return json(status, body, media: "application/problem+json", extra: extra)
    }
}
