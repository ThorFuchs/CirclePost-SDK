import Foundation

/// A raw HTTP response as received from the transport, before any CirclePost
/// interpretation. Header names are lowercased; repeated field lines may
/// arrive combined with ", " (a combined security field is then rejected).
public struct HTTPResponse: Sendable, Equatable {
    public let status: Int
    public let headers: [String: String]
    public let body: Data

    public init(status: Int, headers: [String: String], body: Data) {
        self.status = status
        var lowered: [String: String] = [:]
        for (name, value) in headers {
            let key = name.lowercased()
            lowered[key] = lowered[key].map { "\($0), \(value)" } ?? value
        }
        self.headers = lowered
        self.body = body
    }

    public func header(_ name: String) -> String? { headers[name.lowercased()] }
}

/// Failures below the CirclePost layer. None of them is evidence of acceptance or
/// non-acceptance: for a mutating operation the outcome is unknown.
public enum TransportError: Error, Equatable, Sendable {
    /// Connection, TLS, timeout or cancellation failure.
    case network(String)
    /// The response body exceeded the applicable CirclePost byte bound; it was not read.
    case responseTooLarge(limit: Int)
    /// The response header section exceeded 16384 name/value octets.
    case responseHeadersTooLarge
    /// The request could not be turned into a URL request.
    case invalidRequest(String)
}

/// Sends one prepared CirclePost request. Implementations MUST NOT follow redirects,
/// use caches or cookies, add credentials, retry, or decode content codings,
/// and MUST stop reading once `responseLimit` body octets are exceeded.
public protocol CirclePostTransport: Sendable {
    func send(_ request: SignedRequest, responseLimit: Int) async throws -> HTTPResponse
}
