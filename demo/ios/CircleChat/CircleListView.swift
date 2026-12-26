import CircleChatKit
import SwiftUI

struct CircleListView: View {
    @EnvironmentObject private var model: AppModel
    @EnvironmentObject private var carrier: DeviceCarrier
    @State private var showNew = false
    @State private var showJoin = false
    @State private var showSettings = false

    var body: some View {
        NavigationStack {
            List {
                if model.records.isEmpty {
                    ContentUnavailableView("Noch keine Circles", systemImage: "circle.dashed",
                                           description: Text("Starte einen neuen Circle oder tritt mit QR-Code oder Code bei."))
                }
                ForEach(model.records) { record in
                    NavigationLink(value: record.formationID) {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(record.title).font(.headline)
                            Text(subtitle(record)).font(.subheadline).foregroundStyle(.secondary)
                        }
                        .accessibilityElement(children: .combine)
                        .accessibilityIdentifier("circle-row")
                    }
                }
            }
            .navigationTitle("Circle Chat")
            .navigationDestination(for: String.self) { id in
                if let record = model.records.first(where: { $0.formationID == id }) {
                    if record.activated { ChatView(record: record) } else { FormationView(formationID: id) }
                }
            }
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button { showSettings = true } label: { Image(systemName: "gearshape") }
                }
                ToolbarItemGroup(placement: .topBarTrailing) {
                    Button { showJoin = true } label: { Label("Beitreten", systemImage: "qrcode.viewfinder") }
                        .accessibilityIdentifier("join")
                    Button { showNew = true } label: { Label("Neu", systemImage: "plus") }
                        .accessibilityIdentifier("new")
                }
            }
            .safeAreaInset(edge: .bottom) {
                if !carrier.connectedPeers.isEmpty {
                    Label("\(carrier.connectedPeers.count) Gerät(e) in der Nähe verbunden", systemImage: "antenna.radiowaves.left.and.right")
                        .font(.footnote).padding(8).background(.thinMaterial, in: Capsule())
                }
            }
            .sheet(isPresented: $showNew) { NewCircleView() }
            .sheet(isPresented: $showJoin) { JoinView() }
            .sheet(isPresented: $showSettings) { SettingsView() }
            .alert("Fehler", isPresented: Binding(get: { model.error != nil }, set: { if !$0 { model.error = nil } })) {
                Button("OK") { model.error = nil }
            } message: { Text(model.error ?? "") }
            .refreshable { await model.reload() }
        }
    }

    private func subtitle(_ record: CircleRecord) -> String {
        if record.closed { return "Geschlossen" }
        if let stopped = record.stopped { return "Gestoppt (\(stopped))" }
        if record.activated { return "Aktiv · du bist \(record.ownLabel ?? "?")" }
        if let note = model.activation[record.formationID] { return note }
        return model.statuses[record.formationID]?.stage.title ?? "Formation"
    }
}

struct NewCircleView: View {
    @EnvironmentObject private var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @State private var ownLabel = ""
    @State private var others: [String] = [""]

    var body: some View {
        NavigationStack {
            Form {
                Section("Du") { TextField("Dein Name im Circle", text: $ownLabel).accessibilityIdentifier("own-label") }
                Section {
                    ForEach(others.indices, id: \.self) { i in
                        TextField("Person \(i + 1)", text: $others[i]).accessibilityIdentifier("other-\(i)")
                    }
                    if others.count < 7 {
                        Button("Person hinzufügen") { others.append("") }
                    }
                } header: { Text("Weitere Personen (1 bis 7)") } footer: {
                    Text("Du paarst danach jede Person direkt, mit gegenseitig gescannten QR-Codes oder einem kurzen Code. Anbieter: \(model.deliveryOrigin)")
                }
            }
            .navigationTitle("Neuer Circle")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Anlegen") {
                        Task {
                            let labels = others.map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
                            if await model.createCircle(ownLabel: ownLabel.trimmingCharacters(in: .whitespaces), otherLabels: labels) != nil { dismiss() }
                        }
                    }
                    .disabled(ownLabel.trimmingCharacters(in: .whitespaces).isEmpty || others.allSatisfy { $0.trimmingCharacters(in: .whitespaces).isEmpty })
                }
            }
        }
    }
}

struct SettingsView: View {
    @EnvironmentObject private var model: AppModel
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("HTTPS-Origin", text: $model.deliveryOrigin)
                        .textInputAutocapitalization(.never).autocorrectionDisabled()
                    Toggle("Server auf diesem Mac", isOn: $model.usesLoopback)
                    if model.usesLoopback {
                        Stepper("Loopback-Port \(model.loopbackPort)", value: $model.loopbackPort, in: 1...65535)
                    }
                } header: { Text("Anbieter (lokale Entwicklung)") } footer: {
                    Text("Neue Circles pinnen diese Origin. Im Simulator können die Anfragen an 127.0.0.1 auf diesem Mac gehen, etwa an den Circle Monitor oder `circle-provider`. Auf einem iPhone schalte das aus, dann gehen sie über HTTPS an die Origin. Beides gilt nach dem Neustart der App.")
                }
            }
            .navigationTitle("Einstellungen")
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Fertig") { dismiss() } } }
        }
    }
}
