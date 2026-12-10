// Circle Monitor: runs the local CDA development provider and shows its
// Circles, members and requests. Metadata only.
//
// Development options (all optional):
//   --start                 start the provider at launch
//   --port N                CDA listen port (0: any free port)
//   --control-port N        also open the loopback test control listener
//   --origin URL            the external CDA origin the clients pin
//   --dir PATH              database directory (default: a new temporary one)
//   --snapshot PATH         write the window as a PNG every --snapshot-after
//                           seconds (default 5); --quit-after-snapshot quits
//                           after the first
//   --select-circle         also write the newest Circle to PATH-circle.png
//   --log-requests          print the start line and one line per answered
//                           request as circle-provider does, so that
//                           scripts/circle-s04-interop.sh can drive the app
//                           (CIRCLE_INTEROP_PROVIDER=monitor)
// Settings given on the command line are not saved.
import AppKit
import CircleMonitorKit
import SwiftUI

@main
struct CircleMonitorApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model: MonitorModel
    private let options = LaunchOptions(CommandLine.arguments)

    init() {
        var settings = SettingsStore.load()
        options.apply(to: &settings)
        let log = options.logRequests
        let model = MonitorModel(settings: settings, requestLog: { entry in
            guard log else { return }
            var fields: [String: Any] = ["kind": "request", "method": entry.method, "target": entry.target,
                                         "status": entry.status]
            if let code = entry.code { fields["code"] = code }
            JSONLine.print(fields)
        })
        _model = State(initialValue: model)
        // The provider starts with the app, not with the window, so that it
        // also runs while the window is closed or not yet shown.
        let start = options.start
        AppDelegate.didLaunch = {
            print("circle-monitor launched: windows \(NSApp.windows.count), screens \(NSScreen.screens.count)")
            guard start else { return }
            Task { @MainActor in
                await model.start()
                switch model.phase {
                case .running(let s) where log:
                    // The start line of circle-provider and the Node harness.
                    var fields: [String: Any] = [
                        "kind": "cda-s04-local-provider", "origin": s.origin, "listen": s.listen, "dir": s.directory,
                        "conformance": "NOT_RUN", "deployment": "NONE", "implementation": "swift-monitor",
                    ]
                    if let control = s.control { fields["control"] = control }
                    JSONLine.print(fields)
                case .running(let s): print("circle-monitor provider: listen \(s.listen), control \(s.control ?? "off")")
                default: print("circle-monitor provider: \(model.phase)")
                }
            }
        }
        // A bare executable (swift run) is no bundled app: give it a Dock
        // icon and a menu bar.
        NSApplication.shared.setActivationPolicy(.regular)
    }

    var body: some Scene {
        Window("Circle Monitor", id: "monitor") {
            ContentView(model: model, options: options)
                .frame(minWidth: 980, minHeight: 620)
                .task { NSApp.activate() }
                .onChange(of: model.settings) { _, settings in
                    if !options.overridesSettings { SettingsStore.save(settings) }
                }
        }
        .commands {
            CommandMenu("Provider") {
                Button(model.phase.isRunning ? "Stoppen" : "Starten") {
                    Task { model.phase.isRunning ? await model.stop() : await model.start() }
                }
                .keyboardShortcut("r", modifiers: [.command, .shift])
                Button("Datenbank neu öffnen") { Task { await model.restartStore() } }
                    .disabled(!model.phase.isRunning)
                Divider()
                ForEach(ClockStep.all) { step in
                    Button("Uhr \(step.title) vorstellen") { Task { await model.advanceClock(by: step.seconds) } }
                        .disabled(!model.phase.isRunning)
                }
                Divider()
                Button("Protokoll leeren") { model.clearLog() }
                    .keyboardShortcut("k", modifiers: .command)
            }
        }

        Settings {
            SettingsView(model: model)
        }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    static var didLaunch: (@MainActor () -> Void)?

    func applicationDidFinishLaunching(_ notification: Notification) {
        setvbuf(stdout, nil, _IOLBF, 0)
        Self.didLaunch?()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

/// Steps for the forward-only test clock.
struct ClockStep: Identifiable {
    var id: Int64 { seconds }
    var title: String
    var seconds: Int64

    static let all = [
        ClockStep(title: "um 1 Minute", seconds: 60),
        ClockStep(title: "um 1 Stunde", seconds: 3600),
        ClockStep(title: "um 1 Tag", seconds: 86400),
        ClockStep(title: "um 7 Tage", seconds: 7 * 86400),
        ClockStep(title: "um 31 Tage", seconds: 31 * 86400),
    ]
}

/// The settings survive a relaunch; the log and the overview do not.
enum SettingsStore {
    static let key = "monitorSettings.v1"

    static func load() -> MonitorSettings {
        guard let data = UserDefaults.standard.data(forKey: key),
              let settings = try? JSONDecoder().decode(MonitorSettings.self, from: data) else { return MonitorSettings() }
        return settings
    }

    static func save(_ settings: MonitorSettings) {
        if let data = try? JSONEncoder().encode(settings) { UserDefaults.standard.set(data, forKey: key) }
    }
}

struct LaunchOptions {
    var start = false
    var port: Int?
    var controlPort: Int?
    var origin: String?
    var directory: String?
    var snapshot: String?
    var snapshotAfter: Double = 5
    var quitAfterSnapshot = false
    var selectCircle = false
    var logRequests = false

    var overridesSettings: Bool { port != nil || controlPort != nil || origin != nil || directory != nil }

    init(_ arguments: [String]) {
        func value(_ name: String) -> String? {
            guard let i = arguments.firstIndex(of: name), i + 1 < arguments.count else { return nil }
            return arguments[i + 1]
        }
        start = arguments.contains("--start")
        port = value("--port").flatMap(Int.init)
        controlPort = value("--control-port").flatMap(Int.init)
        origin = value("--origin")
        directory = value("--dir")
        snapshot = value("--snapshot")
        snapshotAfter = value("--snapshot-after").flatMap(Double.init) ?? 5
        quitAfterSnapshot = arguments.contains("--quit-after-snapshot")
        selectCircle = arguments.contains("--select-circle")
        logRequests = arguments.contains("--log-requests")
    }

    func apply(to settings: inout MonitorSettings) {
        if let port { settings.port = port }
        if let controlPort {
            settings.controlEnabled = true
            settings.controlPort = controlPort
        }
        if let origin { settings.origin = origin }
        if let directory { settings.directory = directory }
    }
}

/// One compact JSON object per line on standard output.
enum JSONLine {
    static func print(_ fields: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys, .withoutEscapingSlashes])
        else { return }
        FileHandle.standardOutput.write(data + Data("\n".utf8))
    }
}

/// Writes the monitor window, title bar included, as a PNG. Renders the
/// app's own views, so it needs no screen recording permission.
@MainActor
enum WindowSnapshot {
    static func write(to path: String) -> Bool {
        guard let window = NSApp.windows.first(where: { $0.isVisible && $0.contentView != nil }),
              let view = window.contentView?.superview ?? window.contentView,
              let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return false }
        view.cacheDisplay(in: view.bounds, to: rep)
        guard let png = rep.representation(using: .png, properties: [:]) else { return false }
        return (try? png.write(to: URL(fileURLWithPath: path))) != nil
    }
}
