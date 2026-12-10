import CircleProvider
import Foundation
import HTTPTypes
import Hummingbird
import Logging
import NIOCore
import Synchronization

/// One answered CDA request as the wire saw it: method, raw target, status
/// and problem code. Never a header value or a body.
public struct RequestLogEntry: Sendable {
    public var method: String
    public var target: String
    public var status: Int
    public var code: String?
}

/// The listener in front of a `CircleProvider`: plain HTTP/1.1 that stands
/// in for a TLS edge whose verifier view is the configured external origin
/// (as the Node provider's loopback listener does). A Host naming the
/// listener itself is rewritten to the origin's authority.
public enum ProviderServer {
    /// The largest body the edge reads before answering 413.
    static let maxBody = 65536 + 16384

    public static func application(
        provider: CircleProvider, host: String = "127.0.0.1", port: Int = 0,
        log: @escaping @Sendable (RequestLogEntry) -> Void = { _ in },
        onRunning: @escaping @Sendable (Int) async -> Void = { _ in }
    ) -> some ApplicationProtocol {
        let listenAuthorities = ListenAuthorities()
        let authority = provider.capabilities.offer.authority
        let responder = CallbackResponder<BasicRequestContext> { request, _ in
            let response = await answer(request, provider: provider, authority: authority,
                                        listenAuthorities: listenAuthorities)
            log(RequestLogEntry(method: request.method.rawValue, target: request.head.path ?? "",
                                status: response.status, code: response.problemCode))
            return httpResponse(response)
        }
        return Application(
            responder: responder,
            configuration: ApplicationConfiguration(address: .hostname(host, port: port), serverName: nil),
            onServerRunning: { channel in
                let actual = channel.localAddress?.port ?? port
                listenAuthorities.add(["\(host):\(actual)", "localhost:\(actual)", "127.0.0.1:\(actual)"])
                await onRunning(actual)
            },
            logger: quietLogger)
    }

    static let quietLogger = Logger(label: "circle-provider", factory: { _ in SwiftLogNoOpLogHandler() })

    static func answer(_ request: Request, provider: CircleProvider, authority: String,
                       listenAuthorities: ListenAuthorities) async -> ProviderResponse {
        var request = request
        var headers: [ProviderHeader] = []
        // HTTP/1.1 Host arrives as the :authority pseudo field.
        if let value = request.head.authority {
            let own = listenAuthorities.contains(value)
            headers.append(ProviderHeader("Host", own ? authority : value))
        }
        for field in request.headers { headers.append(ProviderHeader(field.name.rawName, field.value)) }
        let bytes: [UInt8]
        do {
            let buffer = try await request.collectBody(upTo: maxBody)
            bytes = Array(buffer.readableBytesView)
        } catch {
            return provider.problem(status: 413, code: "payload_too_large")
        }
        let framed = !bytes.isEmpty || request.headers[.contentLength] != nil
        return await provider.handle(ProviderRequest(
            method: request.method.rawValue, target: request.head.path ?? "", headers: headers,
            body: framed ? bytes : nil))
    }

    static func httpResponse(_ response: ProviderResponse) -> Response {
        var fields = HTTPFields()
        for header in response.headers {
            if let name = HTTPField.Name(header.name) { fields.append(HTTPField(name: name, value: header.value)) }
        }
        return Response(status: .init(code: response.status), headers: fields,
                        body: ResponseBody(byteBuffer: ByteBuffer(bytes: response.body)))
    }
}

/// The authorities (`host:port`) of the listener itself.
final class ListenAuthorities: Sendable {
    private let names = Mutex<Set<String>>([])
    func add(_ new: [String]) { names.withLock { $0.formUnion(new) } }
    func contains(_ name: String) -> Bool { names.withLock { $0.contains(name) } }
}

/// Test control on a separate loopback listener; never part of the CDA
/// surface. POST /clock {"advanceSeconds":n} moves the provider clock
/// forward; POST /restart closes and reopens the database; GET /clock reads
/// the clock. Callers quiesce CDA traffic first.
public enum ControlServer {
    public static func application(
        provider: CircleProvider, clock: ProviderClock, port: Int = 0,
        log: @escaping @Sendable (String, Int, [(String, String)]) -> Void = { _, _, _ in },
        onRunning: @escaping @Sendable (Int) async -> Void = { _ in }
    ) -> some ApplicationProtocol {
        let responder = CallbackResponder<BasicRequestContext> { request, _ in
            var request = request
            let route = request.method.rawValue + " " + (request.head.path ?? "")
            var status = 200
            var body: [(String, String)]
            do {
                switch route {
                case "POST /clock":
                    let buffer = try await request.collectBody(upTo: 4096)
                    let text = String(buffer: buffer)
                    struct Advance: Decodable { var advanceSeconds: Int64 }
                    guard let n = try? JSONDecoder().decode(Advance.self, from: Data((text.isEmpty ? "{}" : text).utf8)).advanceSeconds,
                          n >= 0, n <= 9_007_199_254_740_991 else {
                        throw ControlError("advanceSeconds must be a non-negative integer")
                    }
                    let offset = clock.advance(n)
                    body = [("offset", String(offset)), ("now", String(clock.now))]
                case "POST /restart":
                    try await provider.restart()
                    body = [("restarted", "true"), ("now", String(clock.now))]
                case "GET /clock":
                    body = [("now", String(clock.now))]
                default:
                    status = 404
                    body = [("error", "\"unknown control route\"")]
                }
            } catch {
                status = 400
                body = [("error", "\"" + String(describing: error).replacingOccurrences(of: "\"", with: "'") + "\"")]
            }
            log(route, status, body)
            let json = "{" + body.map { "\"\($0.0)\":\($0.1)" }.joined(separator: ",") + "}"
            var fields = HTTPFields()
            fields[.contentType] = "application/json"
            fields[.cacheControl] = "no-store"
            return Response(status: .init(code: status), headers: fields,
                            body: ResponseBody(byteBuffer: ByteBuffer(string: json)))
        }
        return Application(
            responder: responder,
            configuration: ApplicationConfiguration(address: .hostname("127.0.0.1", port: port), serverName: nil),
            onServerRunning: { channel in await onRunning(channel.localAddress?.port ?? port) },
            logger: ProviderServer.quietLogger)
    }

    struct ControlError: Error, CustomStringConvertible {
        var description: String
        init(_ description: String) { self.description = description }
    }
}
