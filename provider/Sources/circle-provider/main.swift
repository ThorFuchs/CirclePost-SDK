// circle-provider: the local CDA development provider in Swift.
//
//   circle-provider --capabilities <capabilities-core.json> [--origin https://...]
//     [--host 127.0.0.1] [--port N] [--dir path] [--control-port N]
//
// Command-line compatible with the Node S04 local provider harness
// (server.mjs): it prints the same machine-readable start line and one
// request log line per answered request, so scripts/circle-s04-interop.sh can
// run against either provider. --control-port enables the loopback test
// control listener (clock offset, restart). Local development only: no
// conformance claim, nothing is deployed.
import CircleProvider
import CircleProviderServer
import Foundation
import Hummingbird
import Logging
import ServiceLifecycle
import Synchronization

func emit(_ line: String) {
    FileHandle.standardOutput.write(Data((line + "\n").utf8))
}

func jsonString(_ s: String) -> String {
    var out = "\""
    for scalar in s.unicodeScalars {
        switch scalar {
        case "\"": out += "\\\""
        case "\\": out += "\\\\"
        case "\n": out += "\\n"
        case "\r": out += "\\r"
        case "\t": out += "\\t"
        default:
            if scalar.value < 0x20 { out += String(format: "\\u%04x", scalar.value) } else { out.unicodeScalars.append(scalar) }
        }
    }
    return out + "\""
}

let arguments = CommandLine.arguments
func argument(_ name: String) -> String? {
    guard let i = arguments.firstIndex(of: "--" + name), i + 1 < arguments.count else { return nil }
    return arguments[i + 1]
}

guard let capabilitiesPath = argument("capabilities") else {
    FileHandle.standardError.write(Data("usage: circle-provider --capabilities <capabilities-core.json> [--origin https://…] [--host 127.0.0.1] [--port N] [--dir path] [--control-port N]\n".utf8))
    exit(64)
}
let origin = argument("origin") ?? "https://provider.example:8443"
let host = argument("host") ?? "127.0.0.1"
let port = Int(argument("port") ?? "0") ?? 0
let directory = argument("dir") ?? {
    let path = NSTemporaryDirectory() + "circle-provider-" + UUID().uuidString
    try? FileManager.default.createDirectory(atPath: path, withIntermediateDirectories: true)
    return path
}()
let controlPort = argument("control-port").flatMap { Int($0) }

let clock = ProviderClock()
let provider: CircleProvider
do {
    // The fixture must be edition 0.1.0-draft.22; a store of another schema
    // version (an earlier edition) is refused, never migrated.
    let capabilities = try Capabilities(fixture: [UInt8](try Data(contentsOf: URL(fileURLWithPath: capabilitiesPath))),
                                        origin: origin)
    provider = try await CircleProvider(capabilities: capabilities, directory: directory, clock: { clock.now })
} catch {
    FileHandle.standardError.write(Data("circle-provider: \(error)\n".utf8))
    exit(1)
}

/// Prints the start line once every listener is bound.
actor Startup {
    var listen: Int?
    var control: Int?
    var printed = false
    let wantsControl: Bool

    init(wantsControl: Bool) { self.wantsControl = wantsControl }

    func bound(listen: Int? = nil, control: Int? = nil) {
        if let listen { self.listen = listen }
        if let control { self.control = control }
        guard !printed, let l = self.listen, !wantsControl || self.control != nil else { return }
        printed = true
        var fields = [
            ("kind", jsonString("cda-s04-local-provider")), ("origin", jsonString(origin)),
            ("listen", jsonString("http://\(host):\(l)")),
        ]
        if let c = self.control { fields.append(("control", jsonString("http://127.0.0.1:\(c)"))) }
        fields += [
            ("dir", jsonString(directory)), ("conformance", jsonString("NOT_RUN")), ("deployment", jsonString("NONE")),
            ("implementation", jsonString("swift")),
        ]
        emit("{" + fields.map { "\"\($0.0)\":\($0.1)" }.joined(separator: ",") + "}")
    }
}

let startup = Startup(wantsControl: controlPort != nil)
var services: [any Service] = [
    ProviderServer.application(
        provider: provider, host: host, port: port,
        log: { entry in
            var line = "{\"kind\":\"request\",\"method\":\(jsonString(entry.method)),\"target\":\(jsonString(entry.target)),\"status\":\(entry.status)"
            if let code = entry.code { line += ",\"code\":\(jsonString(code))" }
            emit(line + "}")
        },
        onRunning: { await startup.bound(listen: $0) }),
]
if let controlPort {
    services.append(ControlServer.application(
        provider: provider, clock: clock, port: controlPort,
        log: { route, status, body in
            let fields = [("kind", jsonString("control")), ("control", jsonString(route)), ("status", String(status))] + body
            emit("{" + fields.map { "\"\($0.0)\":\($0.1)" }.joined(separator: ",") + "}")
        },
        onRunning: { await startup.bound(control: $0) }))
}

let group = ServiceGroup(configuration: .init(
    services: services.map { .init(service: $0) },
    gracefulShutdownSignals: [.sigterm, .sigint],
    logger: Logger(label: "circle-provider", factory: { _ in SwiftLogNoOpLogHandler() })))
try await group.run()
await provider.close()
