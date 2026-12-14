import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// `CirclePostTransport` over URLSession (CP-AP-001 §14, CP-0001 G.2):
/// ephemeral session, no URL cache, cookies or credential storage, redirects
/// refused, `Accept-Encoding: identity`, and the response body is counted
/// while streaming and abandoned once it exceeds the CirclePost bound.
///
/// The transport never retries. Retrying a signed request would replay its
/// nonce; callers re-sign with a fresh nonce instead.
public final class URLSessionTransport: CirclePostTransport, @unchecked Sendable {
    /// CP-0001 G.2: name/value octets of one response header section.
    static let maxResponseHeaderBytes = 16_384
    private let session: URLSession
    private let hub: DelegateHub
    private let loopback: String?

    /// - Parameter timeout: idle timeout per request in seconds.
    public convenience init(timeout: TimeInterval = 30) {
        self.init(timeout: timeout, loopback: nil)
    }

    /// Local interop only: sends every request, signed for the pinned
    /// origin, unchanged to a plain-HTTP listener on this host's loopback
    /// interface (for example a local provider harness that stands in for
    /// the TLS edge of that origin). Only `127.0.0.1` and `localhost` are
    /// accepted; anything else returns `nil`.
    public convenience init?(loopbackPort port: UInt16, host: String = "127.0.0.1", timeout: TimeInterval = 30) {
        guard host == "127.0.0.1" || host == "localhost", port > 0 else { return nil }
        self.init(timeout: timeout, loopback: "http://\(host):\(port)")
    }

    private init(timeout: TimeInterval, loopback: String?) {
        self.loopback = loopback
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
        config.httpCookieStorage = nil
        config.httpShouldSetCookies = false
        config.httpCookieAcceptPolicy = .never
        config.urlCredentialStorage = nil
        config.timeoutIntervalForRequest = timeout
        config.timeoutIntervalForResource = timeout * 4
        let queue = OperationQueue()
        queue.maxConcurrentOperationCount = 1
        hub = DelegateHub()
        session = URLSession(configuration: config, delegate: hub, delegateQueue: queue)
    }

    deinit {
        session.invalidateAndCancel()
    }

    public func send(_ request: SignedRequest, responseLimit: Int) async throws -> HTTPResponse {
        let urlRequest = try Self.urlRequest(for: request, loopback: loopback)
        let task = session.dataTask(with: urlRequest)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                hub.register(task: task, limit: responseLimit, continuation: continuation)
                task.resume()
            }
        } onCancel: {
            task.cancel()
        }
    }

    static func urlRequest(for request: SignedRequest, loopback: String? = nil) throws -> URLRequest {
        var target = request.targetURI
        if let loopback {
            // Keep the exact origin-form target; replace only scheme and authority.
            guard let url = URL(string: target), let host = url.host else { throw TransportError.invalidRequest(target) }
            let authority = url.port.map { "\(host):\($0)" } ?? host
            guard let range = target.range(of: "https://" + authority), range.lowerBound == target.startIndex else {
                throw TransportError.invalidRequest(target)
            }
            target.replaceSubrange(range, with: loopback)
        }
        guard let url = URL(string: target), url.scheme == "https" || url.scheme == "http" else {
            throw TransportError.invalidRequest(request.targetURI)
        }
        var r = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalAndRemoteCacheData)
        r.httpMethod = request.method
        r.httpShouldHandleCookies = false
        for (name, value) in request.headers {
            r.setValue(value, forHTTPHeaderField: name)
        }
        r.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
        r.httpBody = request.body
        return r
    }
}

/// Session delegate that owns per-task state. Separate from the transport so
/// the session's strong delegate reference does not form a cycle.
final class DelegateHub: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private final class TaskState {
        let limit: Int
        let continuation: CheckedContinuation<HTTPResponse, Error>
        var response: HTTPURLResponse?
        var data = Data()
        var failure: TransportError?
        init(limit: Int, continuation: CheckedContinuation<HTTPResponse, Error>) {
            self.limit = limit
            self.continuation = continuation
        }
    }

    private let lock = NSLock()
    private var states: [Int: TaskState] = [:]

    func register(task: URLSessionTask, limit: Int, continuation: CheckedContinuation<HTTPResponse, Error>) {
        lock.withLock { states[task.taskIdentifier] = TaskState(limit: limit, continuation: continuation) }
    }

    private func state(_ task: URLSessionTask) -> TaskState? {
        lock.withLock { states[task.taskIdentifier] }
    }

    func urlSession(
        _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void
    ) {
        // Never follow: the 3xx itself is delivered and rejected by validation.
        completionHandler(nil)
    }

    func urlSession(
        _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        guard let s = state(dataTask) else { return completionHandler(.cancel) }
        guard let http = response as? HTTPURLResponse else {
            s.failure = .network("non-HTTP response")
            return completionHandler(.cancel)
        }
        let headerBytes = http.allHeaderFields.reduce(0) { sum, field in
            sum + "\(field.key)".utf8.count + "\(field.value)".utf8.count
        }
        if headerBytes > URLSessionTransport.maxResponseHeaderBytes {
            s.failure = .responseHeadersTooLarge
            return completionHandler(.cancel)
        }
        if http.expectedContentLength > Int64(s.limit) {
            s.failure = .responseTooLarge(limit: s.limit)
            return completionHandler(.cancel)
        }
        s.response = http
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard let s = state(dataTask), s.failure == nil else { return }
        if s.data.count + data.count > s.limit {
            s.failure = .responseTooLarge(limit: s.limit)
            dataTask.cancel()
            return
        }
        s.data.append(data)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard let s = lock.withLock({ states.removeValue(forKey: task.taskIdentifier) }) else { return }
        if let failure = s.failure {
            s.continuation.resume(throwing: failure)
        } else if let error {
            s.continuation.resume(throwing: TransportError.network(String(describing: error)))
        } else if let http = s.response {
            var headers: [String: String] = [:]
            for (name, value) in http.allHeaderFields {
                headers["\(name)"] = "\(value)"
            }
            s.continuation.resume(returning: HTTPResponse(status: http.statusCode, headers: headers, body: s.data))
        } else {
            s.continuation.resume(throwing: TransportError.network("no response"))
        }
    }
}
