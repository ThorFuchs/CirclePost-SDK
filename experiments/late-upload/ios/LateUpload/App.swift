import SwiftUI
import UIKit

final class AppDelegate: NSObject, UIApplicationDelegate {
    func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        Uploader.shared.folder.log("launch", application.applicationState == .background ? "in the background" : "by the user")
        Uploader.shared.connect()
        return true
    }

    func application(_ application: UIApplication, handleEventsForBackgroundURLSession identifier: String,
                     completionHandler: @escaping () -> Void) {
        Uploader.shared.folder.log("woken for the session")
        Uploader.shared.finishEvents = completionHandler
        Uploader.shared.connect()
    }
}

@main
struct LateUploadApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate

    var body: some Scene { WindowGroup { ContentView() } }
}

struct ContentView: View {
    @Environment(\.scenePhase) private var phase
    @AppStorage("origin") private var origin = "http://192.168.0.2:8790"
    @AppStorage("label") private var label = "Run 1"
    @AppStorage("candidate") private var candidate = Candidate.handover
    @AppStorage("delay") private var delay = 60
    @AppStorage("kbit") private var kbit = 0
    @AppStorage("breakPart") private var breakPart = -1
    @AppStorage("discretionary") private var discretionary = false
    @AppStorage("wifiOnly") private var wifiOnly = false
    @State private var exitInBackground = false
    @State private var busy = false
    @State private var message = ""
    @State private var events: [Event] = []

    var body: some View {
        NavigationStack {
            Form {
                Section("Run") {
                    TextField("Server", text: $origin).keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
                    TextField("Name", text: $label)
                    Picker("Way", selection: $candidate) { ForEach(Candidate.allCases, id: \.self) { Text($0.rawValue) } }
                        .pickerStyle(.inline)
                    if candidate == .callback { number("Start after seconds", $delay) }
                    number("kbit/s for each part, 0 is free", $kbit)
                    number("Break in part, -1 is none", $breakPart)
                    Toggle("Let the system choose the time", isOn: $discretionary)
                    Toggle("Wi-Fi only", isOn: $wifiOnly)
                }
                Section {
                    Toggle("End the app when it goes to the background", isOn: $exitInBackground)
                    Button("Hand over 16 parts of 4 MiB") {
                        perform("Handed over. Lock the device now.") {
                            try await Uploader.shared.start(Run(
                                origin: origin, label: label, candidate: candidate, parts: 16, partBytes: 4_194_304,
                                kbit: kbit, breakPart: breakPart, delay: delay, discretionary: discretionary, wifiOnly: wifiOnly))
                        }
                    }
                    Button("Hand over missing parts again") { perform("Done.") { try await Uploader.shared.startMissing() } }
                    Button("Send the log to the server") { perform("Sent.") { try await Uploader.shared.sendEvents() } }
                    Button("Cancel all transfers", role: .destructive) { perform("Cancelled.") { await Uploader.shared.cancel() } }
                    if !message.isEmpty { Text(message) }
                }
                .disabled(busy)
                Section("Log") {
                    ForEach(Array(events.enumerated().reversed()), id: \.offset) { _, event in
                        VStack(alignment: .leading) {
                            Text("\(event.name) \(event.detail)")
                            Text(Date(timeIntervalSince1970: event.at), format: .dateTime.day().month().hour().minute().second())
                                .font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
            }
            .navigationTitle("Late Upload")
            .refreshable { events = Uploader.shared.folder.events }
        }
        .onAppear { events = Uploader.shared.folder.events }
        .onChange(of: phase) { _, phase in
            events = Uploader.shared.folder.events
            if phase == .background, exitInBackground {
                // Like an end by the system. Swiping the app away would cancel the transfers instead.
                Uploader.shared.folder.log("app ends itself")
                exit(0)
            }
        }
    }

    private func number(_ title: String, _ value: Binding<Int>) -> some View {
        LabeledContent(title) {
            TextField(title, value: value, format: .number.grouping(.never)).multilineTextAlignment(.trailing).keyboardType(.numbersAndPunctuation)
        }
    }

    private func perform(_ done: String, _ work: @escaping () async throws -> Void) {
        busy = true
        message = "Please wait."
        Task { @MainActor in
            do {
                try await work()
                message = done
            } catch {
                message = "Failed: \(error.localizedDescription)"
            }
            events = Uploader.shared.folder.events
            busy = false
        }
    }
}
