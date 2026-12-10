import AppKit
import CircleMonitorKit
import CircleProvider
import SwiftUI

enum SidebarItem: Hashable {
    case activity
    case circle(String)
}

struct ContentView: View {
    @Bindable var model: MonitorModel
    let options: LaunchOptions
    @State private var selection: SidebarItem? = .activity

    private var circles: [CircleOverview] { model.overview?.circles ?? [] }

    var body: some View {
        NavigationSplitView {
            sidebar
                .navigationSplitViewColumnWidth(min: 250, ideal: 290)
        } detail: {
            detail
        }
        .toolbar { toolbar }
        .safeAreaInset(edge: .bottom, spacing: 0) { footer }
        .alert("Aktion fehlgeschlagen", isPresented: Binding(
            get: { model.lastError != nil }, set: { if !$0 { model.lastError = nil } })) {
            Button("OK") { model.lastError = nil }
        } message: {
            Text(model.lastError ?? "")
        }
        .task(id: options.snapshot) { await snapshots() }
    }

    // MARK: Sidebar

    private var sidebar: some View {
        List(selection: $selection) {
            Section("Provider") {
                ProviderStatusView(model: model)
            }
            Section {
                Label("Alle Anfragen", systemImage: "list.bullet.rectangle")
                    .badge(model.log.totalRequests)
                    .tag(SidebarItem.activity)
            }
            Section("Circles (\(circles.count))") {
                if circles.isEmpty {
                    Text(model.phase.isRunning ? "Noch kein Circle" : "Provider gestoppt")
                        .foregroundStyle(.secondary)
                }
                ForEach(circles) { circle in
                    CircleRow(circle: circle, activity: model.log.circles[circle.circleID])
                        .tag(SidebarItem.circle(circle.circleID))
                }
            }
        }
        .listStyle(.sidebar)
    }

    // MARK: Detail

    @ViewBuilder private var detail: some View {
        switch selection {
        case .circle(let id):
            if let circle = circles.first(where: { $0.circleID == id }) {
                CircleDetailView(circle: circle, activity: model.log.circles[id],
                                 entries: model.log.entries(circleID: id))
            } else {
                ContentUnavailableView("Circle nicht mehr vorhanden", systemImage: "circle.dashed")
            }
        default:
            ActivityOverview(model: model)
        }
    }

    // MARK: Toolbar and footer

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        ToolbarItemGroup {
            Button {
                Task { model.phase.isRunning ? await model.stop() : await model.start() }
            } label: {
                model.phase.isRunning
                    ? Label("Stoppen", systemImage: "stop.fill") : Label("Starten", systemImage: "play.fill")
            }
            .help(model.phase.isRunning ? "Provider stoppen" : "Provider starten")
            .disabled(model.phase == .starting || model.phase == .stopping)

            Menu {
                ForEach(ClockStep.all) { step in
                    Button("Uhr \(step.title) vorstellen") { Task { await model.advanceClock(by: step.seconds) } }
                }
            } label: {
                Label("Uhr", systemImage: "clock.arrow.circlepath")
            }
            .help("Die Provider-Uhr vorstellen (nur vorwärts, für Ablauf und Aufbewahrung)")
            .disabled(!model.phase.isRunning)

            Button {
                Task { await model.restartStore() }
            } label: {
                Label("Datenbank neu öffnen", systemImage: "arrow.clockwise")
            }
            .help("Datenbank schließen und neu öffnen, wie ein Neustart des Providers")
            .disabled(!model.phase.isRunning)

            Button {
                model.clearLog()
            } label: {
                Label("Protokoll leeren", systemImage: "trash")
            }
            .help("Protokoll und Zähler leeren")
        }
    }

    private var footer: some View {
        HStack(spacing: 6) {
            Image(systemName: "eye.slash")
            Text("Nur Metadaten: Nachrichteninhalte, Schlüssel und Signaturen werden nie angezeigt.")
            Spacer()
            Text("Provider-Uhr: Versatz \(Labels.offset(model.clockOffset))")
            Text("·")
            Text("Lokale Entwicklung, keine Konformitätsaussage")
        }
        .font(.caption)
        .foregroundStyle(.secondary)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(.bar)
    }

    /// The --snapshot development option: every --snapshot-after seconds
    /// (or once with --quit-after-snapshot) writes the request overview to
    /// PATH and, with --select-circle, the newest Circle to PATH-circle.png.
    private func snapshots() async {
        guard let path = options.snapshot else { return }
        while !Task.isCancelled {
            try? await Task.sleep(for: .seconds(options.snapshotAfter))
            selection = .activity
            try? await Task.sleep(for: .milliseconds(400))
            print("snapshot \(WindowSnapshot.write(to: path) ? "written" : "FAILED"): \(path)")
            if options.selectCircle, let first = circles.first {
                selection = .circle(first.circleID)
                try? await Task.sleep(for: .milliseconds(400))
                let circlePath = (path as NSString).deletingPathExtension + "-circle.png"
                print("snapshot \(WindowSnapshot.write(to: circlePath) ? "written" : "FAILED"): \(circlePath)")
            }
            if options.quitAfterSnapshot {
                await model.stop()
                NSApp.terminate(nil)
            }
        }
    }
}

struct ProviderStatusView: View {
    var model: MonitorModel

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Circle().fill(color).frame(width: 9, height: 9)
                Text(title).fontWeight(.medium)
            }
            if let session = model.phase.session {
                LabeledContent("Lauscht", value: session.listen)
                if let control = session.control { LabeledContent("Steuerung", value: control) }
                LabeledContent("Origin", value: session.origin)
                LabeledContent("Daten", value: (session.directory as NSString).abbreviatingWithTildeInPath)
                    .help(session.directory)
            } else if case .failed(let reason) = model.phase {
                Text(reason).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
        }
        .font(.callout)
        .labeledContentStyle(CompactLabeledContentStyle())
        .textSelection(.enabled)
        .padding(.vertical, 2)
    }

    private var title: String {
        switch model.phase {
        case .stopped: "Gestoppt"
        case .starting: "Startet …"
        case .running: "Läuft"
        case .stopping: "Stoppt …"
        case .failed: "Start fehlgeschlagen"
        }
    }

    private var color: Color {
        switch model.phase {
        case .running: .green
        case .failed: .red
        case .starting, .stopping: .orange
        case .stopped: .gray
        }
    }
}

struct CompactLabeledContentStyle: LabeledContentStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            configuration.label.foregroundStyle(.secondary).frame(width: 70, alignment: .leading)
            configuration.content.lineLimit(1).truncationMode(.middle)
        }
        .font(.caption)
    }
}

struct CircleRow: View {
    let circle: CircleOverview
    let activity: CircleActivity?

    var body: some View {
        HStack {
            Image(systemName: "circle.hexagongrid")
                .foregroundStyle(StateBadge.color(circle.state))
            VStack(alignment: .leading, spacing: 2) {
                Text(Labels.shortID(circle.circleID)).font(.body.monospaced())
                Text("\(circle.members.count) Mitglieder · Head \(circle.headSequence)")
                    .font(.caption).foregroundStyle(.secondary)
            }
            Spacer()
            StateBadge(text: Labels.circleState(circle.state), color: StateBadge.color(circle.state))
        }
        .help(circle.circleID)
    }
}

struct StateBadge: View {
    let text: String
    let color: Color

    var body: some View {
        Text(text)
            .font(.caption2.weight(.semibold))
            .padding(.horizontal, 6).padding(.vertical, 2)
            .background(color.opacity(0.18), in: Capsule())
            .foregroundStyle(color)
    }

    static func color(_ state: String) -> Color {
        switch state {
        case "active": .green
        case "pending": .orange
        case "closed", "departed": .secondary
        default: .primary
        }
    }
}
