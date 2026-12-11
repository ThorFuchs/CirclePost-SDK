import CircleMonitorKit
import CircleProvider
import SwiftUI

/// Every request, with counters on top.
struct ActivityOverview: View {
    var model: MonitorModel

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 12) {
                StatTile(title: "Anfragen", value: "\(model.log.totalRequests)")
                StatTile(title: "Abgelehnt", value: "\(model.log.deniedRequests)")
                StatTile(title: "Circles", value: "\(model.overview?.circles.count ?? 0)")
                StatTile(title: "Aktive Circles",
                         value: "\(model.overview?.circles.filter { $0.state == "active" }.count ?? 0)")
                StatTile(title: "Gespeicherte Nachrichten",
                         value: "\(model.overview?.circles.reduce(0) { $0 + $1.retainedMessages } ?? 0)")
                Spacer()
            }
            .padding(12)
            StatusStrip(counts: model.log.statusCounts)
                .padding(.horizontal, 12).padding(.bottom, 8)
            Divider()
            ActivityTable(entries: model.log.entries())
        }
        .navigationTitle("Alle Anfragen")
    }
}

/// Requests per HTTP status, as small capsules.
struct StatusStrip: View {
    let counts: [Int: Int]

    var body: some View {
        HStack(spacing: 6) {
            ForEach(counts.keys.sorted(), id: \.self) { status in
                Text("\(status) × \(counts[status]!)")
                    .font(.caption.monospacedDigit())
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background(StatusText.color(status).opacity(0.15), in: Capsule())
                    .foregroundStyle(StatusText.color(status))
            }
        }
    }
}

struct StatTile: View {
    let title: String
    let value: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(value).font(.title2.weight(.semibold).monospacedDigit())
            Text(title).font(.caption).foregroundStyle(.secondary)
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
    }
}

/// The request log: time, Circle, member, operation, outcome and sizes.
struct ActivityTable: View {
    let entries: [ActivityEntry]
    @State private var selection: ActivityEntry.ID?

    var body: some View {
        Table(entries, selection: $selection) {
            TableColumn("Zeit") { e in Text(Labels.time(e.event.time)).monospacedDigit() }
                .width(min: 70, ideal: 80)
            TableColumn("Circle") { e in Text(Labels.shortID(e.event.circleID)).font(.body.monospaced()) }
                .width(min: 80, ideal: 95)
            TableColumn("Mitglied") { e in Text(Labels.shortID(e.event.memberID)).font(.body.monospaced()) }
                .width(min: 80, ideal: 95)
            TableColumn("Operation") { e in Text(Labels.operation(e.event.operation)) }
                .width(min: 100, ideal: 130)
            TableColumn("Status") { e in StatusText(status: e.event.status) }
                .width(min: 44, ideal: 50)
            TableColumn("Code") { e in Text(Labels.problem(e.event.problemCode)).foregroundStyle(.secondary) }
                .width(min: 100, ideal: 190)
            TableColumn("Seq.") { e in Text(e.event.sequence.map(String.init) ?? "").monospacedDigit() }
                .width(min: 36, ideal: 44)
            TableColumn("Größe") { e in
                Text(e.event.payloadBytes.map { Labels.bytes(Int64($0)) } ?? "").monospacedDigit()
            }
            .width(min: 50, ideal: 64)
            TableColumn("Circle-Zustand") { e in Text(e.event.circleState.map(Labels.circleState) ?? "") }
                .width(min: 70, ideal: 90)
        }
        .overlay {
            if entries.isEmpty {
                ContentUnavailableView("Noch keine Anfragen", systemImage: "antenna.radiowaves.left.and.right",
                                       description: Text("Anfragen der SDKs und Apps erscheinen hier, sobald sie den Provider erreichen."))
            }
        }
    }
}

struct StatusText: View {
    let status: Int

    var body: some View {
        Text(String(status)).monospacedDigit().fontWeight(.medium).foregroundStyle(Self.color(status))
    }

    static func color(_ status: Int) -> Color {
        switch status {
        case 200..<300: .green
        case 429: .orange
        case 400..<500: .orange
        default: .red
        }
    }
}

/// One Circle: its state, its members and its requests.
struct CircleDetailView: View {
    let circle: CircleOverview
    let activity: CircleActivity?
    let entries: [ActivityEntry]

    var body: some View {
        VSplitView {
            VStack(alignment: .leading, spacing: 12) {
                header
                facts
                MemberTable(circle: circle, activity: activity)
                    .frame(minHeight: 120)
            }
            .padding(12)
            .frame(minHeight: 280)
            ActivityTable(entries: entries)
                .frame(minHeight: 160)
        }
        .navigationTitle("Circle \(Labels.shortID(circle.circleID))")
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(circle.circleID).font(.title3.monospaced()).textSelection(.enabled)
            StateBadge(text: Labels.circleState(circle.state), color: StateBadge.color(circle.state))
            Spacer()
        }
    }

    private var facts: some View {
        Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 4) {
            GridRow {
                fact("Formation", Labels.formationOutcome(circle.formationOutcome))
                fact("Erstellt", Labels.time(circle.createdAt))
                fact("Formation läuft ab", circle.formationOutcome == "pending" ? Labels.time(circle.formationExpiresAt) : "—")
            }
            GridRow {
                fact("Head", "\(circle.headSequence)")
                fact("Aufbewahrt ab", "\(circle.retentionFloor)")
                fact("Gespeichert", "\(circle.retainedMessages) Nachrichten · \(Labels.bytes(circle.retainedPayloadBytes))")
            }
            GridRow {
                fact("Anfragen", "\(activity?.requests ?? 0) (\(activity?.denied ?? 0) abgelehnt)")
                fact("Neue Appends", "\(activity?.appends ?? 0)")
                fact("Geschlossen", circle.closedAt.map { "\(Labels.time($0)), letzter Head \(circle.finalHead ?? 0)" } ?? "—")
            }
        }
        .font(.callout)
    }

    private func fact(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title).font(.caption).foregroundStyle(.secondary)
            Text(value).monospacedDigit()
        }
    }
}

struct MemberRow: Identifiable {
    var id: String { member.memberID }
    let member: MemberOverview
    let activity: MemberActivity?
}

struct MemberTable: View {
    let rows: [MemberRow]

    init(circle: CircleOverview, activity: CircleActivity?) {
        rows = circle.members.map { MemberRow(member: $0, activity: activity?.members[$0.memberID]) }
    }

    var body: some View {
        Table(rows) {
            TableColumn("Mitglied") { r in
                HStack(spacing: 4) {
                    Text(Labels.shortID(r.member.memberID)).font(.body.monospaced())
                    if r.member.isCreator {
                        Image(systemName: "star.fill").foregroundStyle(.yellow).help("Hat den Circle angelegt")
                    }
                }
                .help(r.member.memberID)
            }
            .width(min: 90, ideal: 110)
            TableColumn("Zustand") { r in
                StateBadge(text: Labels.memberState(r.member.state), color: StateBadge.color(r.member.state))
            }
            .width(min: 76, ideal: 86)
            TableColumn("Bestätigt") { r in
                Image(systemName: r.member.confirmedFormation ? "checkmark.circle.fill" : "circle")
                    .foregroundStyle(r.member.confirmedFormation ? .green : .secondary)
            }
            .width(min: 56, ideal: 60)
            TableColumn("Schlüssel") { r in
                Text(r.member.activeKeyID.map { "\(Labels.shortID($0)) (\(r.member.keyCount))" }
                     ?? (r.member.keyCount > 0 ? "ausstehend (\(r.member.keyCount))" : "—"))
                    .font(.body.monospaced())
                    .help("Aktive Schlüssel-ID und Zahl der registrierten Schlüssel; der Schlüssel selbst wird nie angezeigt.")
            }
            .width(min: 96, ideal: 120)
            TableColumn("Rotation") { r in
                Text(r.member.pendingRotationExpiresAt.map { "offen bis \(Labels.time($0))" } ?? "—")
            }
            .width(min: 70, ideal: 110)
            TableColumn("Nachrichten") { r in Text("\(r.member.retainedMessages)").monospacedDigit() }
                .width(min: 50, ideal: 70)
            TableColumn("Anfragen") { r in
                Text("\(r.activity?.requests ?? 0) / \(r.activity?.denied ?? 0) abgel.").monospacedDigit()
            }
            .width(min: 80, ideal: 100)
            TableColumn("Zuletzt") { r in
                if let a = r.activity {
                    Text("\(Labels.time(a.lastActivity)) · \(Labels.operation(a.lastOperation))")
                } else {
                    Text("—").foregroundStyle(.secondary)
                }
            }
            .width(min: 120, ideal: 170)
        }
    }
}

struct SettingsView: View {
    @Bindable var model: MonitorModel

    var body: some View {
        Form {
            Section {
                TextField("Adresse", text: $model.settings.host)
                TextField("Port (0: beliebig)", value: $model.settings.port, format: .number.grouping(.never))
                TextField("Origin", text: $model.settings.origin)
                Toggle("Teststeuerung auf Loopback öffnen", isOn: $model.settings.controlEnabled)
                TextField("Steuerungs-Port", value: $model.settings.controlPort, format: .number.grouping(.never))
                    .disabled(!model.settings.controlEnabled)
                TextField("Datenverzeichnis (leer: temporär)", text: Binding(
                    get: { model.settings.directory ?? "" },
                    set: { model.settings.directory = $0.isEmpty ? nil : $0 }))
            } footer: {
                Text(model.phase.isRunning
                     ? "Änderungen gelten beim nächsten Start."
                     : "Der Provider bietet die Basis der Edition 0.1.0-draft.22 (capabilities-core.json) an.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .frame(width: 460)
        .padding()
    }
}
