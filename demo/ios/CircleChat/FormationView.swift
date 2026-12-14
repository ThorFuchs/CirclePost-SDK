import CircleChatKit
import CirclePost
import SwiftUI

/// One formation attempt, as creator or invitee.
struct FormationView: View {
    let formationID: String
    @EnvironmentObject private var model: AppModel
    @EnvironmentObject private var carrier: NearbyCarrier
    @State private var pairing: FormationSlot?
    @State private var confirmCancel = false

    private var record: CircleRecord? { model.records.first { $0.formationID == formationID } }
    private var status: FormationStatus? { model.statuses[formationID] }

    var body: some View {
        List {
            if let status, let record {
                Section {
                    Label(status.stage.title, systemImage: status.stopped == nil ? "hourglass" : "xmark.octagon")
                        .accessibilityIdentifier("stage")
                    if let stopped = status.stopped { Text("Gestoppt: \(stopped)").foregroundStyle(.red) }
                    if let note = model.activation[formationID] { Text(note).foregroundStyle(.secondary) }
                    if status.memberCount > 0 {
                        LabeledContent("Bereitschaft", value: "\(status.readinessCount) von \(status.memberCount)")
                    }
                    LabeledContent("Geräte in der Nähe", value: "\(carrier.connectedPeers.count)")
                } header: { Text(record.creator ? "Dein Circle" : "Einladung") }

                Section {
                    ForEach(status.slots, id: \.slotId) { slot in
                        HStack {
                            VStack(alignment: .leading) {
                                Text(slot.displayLabel + (slot.own ? " (du)" : ""))
                                Text(slot.creator ? "erstellt den Circle" : slot.state.title).font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                            if record.creator, !slot.own, slot.state != .bound, status.stopped == nil {
                                Button("Paaren") { pairing = slot }.buttonStyle(.bordered).accessibilityIdentifier("pair")
                            }
                        }
                    }
                } header: { Text("Personen") } footer: {
                    Text(record.creator
                         ? "Du hast jede Person selbst gepaart."
                         : "Die anderen Personen hat die erstellende Person gepaart und bestätigt; du hast sie nicht selbst geprüft.")
                }

                if status.stopped == nil {
                    Section {
                        if record.creator && status.stage == .allBound {
                            Button("Circle starten") { Task { await model.finalize(record) } }
                                .buttonStyle(.borderedProminent).accessibilityIdentifier("start")
                        }
                        if !record.creator && status.stage == .awaitingConsent {
                            Text("Die gegenseitige Prüfung mit \(creatorLabel(status)) ist abgeschlossen. Möchtest du diesem Circle beitreten?")
                            Button("Beitreten") { Task { await model.consent(record) } }
                                .buttonStyle(.borderedProminent).accessibilityIdentifier("consent")
                        }
                        if status.stage != .activated {
                            Button("Abbrechen", role: .destructive) { confirmCancel = true }
                        }
                    }
                }
            } else {
                ProgressView()
            }
        }
        .navigationTitle(record?.title ?? "Formation")
        .sheet(item: $pairing) { slot in
            if let record { PairSlotView(record: record, slot: slot) }
        }
        .confirmationDialog("Formation abbrechen?", isPresented: $confirmCancel) {
            Button("Abbrechen", role: .destructive) { if let record { Task { await model.cancel(record) } } }
        } message: { Text("Der Versuch wird endgültig gestoppt.") }
        .task {
            while !Task.isCancelled {
                await model.reload()
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    private func creatorLabel(_ status: FormationStatus) -> String {
        status.slots.first(where: \.creator)?.displayLabel ?? "der erstellenden Person"
    }
}

extension FormationSlot: @retroactive Identifiable {
    public var id: String { slotId }
}

/// The creator pairs one person: shows Q1, then scans that person's Q2.
struct PairSlotView: View {
    let record: CircleRecord
    let slot: FormationSlot
    @EnvironmentObject private var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @State private var q1: String?
    @State private var scanning = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 20) {
                    if !scanning {
                        Text("1. \(slot.displayLabel) scannt diesen Code mit „Beitreten“.").multilineTextAlignment(.center)
                        if let q1 { QRCodeView(text: q1) } else { ProgressView() }
                        Button("2. Antwort-Code von \(slot.displayLabel) scannen") { scanning = true }
                            .buttonStyle(.borderedProminent).accessibilityIdentifier("scan-response")
                    } else {
                        Text("Scanne jetzt den Code auf dem Gerät von \(slot.displayLabel).").multilineTextAlignment(.center)
                        QRScanner { text in
                            Task {
                                await model.scanResponse(record, qrText: text)
                                dismiss()
                            }
                        }
                    }
                }
                .padding()
            }
            .navigationTitle("\(slot.displayLabel) paaren")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Schließen") { dismiss() } } }
            .task { q1 = await model.pairingQR(record, slotID: slot.slotId) }
        }
    }
}

/// The invitee scans Q1, shows Q2, then consents in the formation view.
struct JoinView: View {
    @EnvironmentObject private var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @State private var joined: (record: CircleRecord, q2: String)?

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 20) {
                    if let joined {
                        Text("Zeige diesen Code der Person, die dich einlädt.").multilineTextAlignment(.center)
                        QRCodeView(text: joined.q2)
                        let stage = model.statuses[joined.record.formationID]?.stage
                        Text(stage?.title ?? "").font(.footnote).foregroundStyle(.secondary)
                        if stage == .awaitingConsent {
                            Button("Weiter zur Bestätigung") { dismiss() }.buttonStyle(.borderedProminent).accessibilityIdentifier("continue")
                        }
                    } else {
                        Text("Scanne den QR-Code auf dem Gerät der Person, die dich einlädt.").multilineTextAlignment(.center)
                        QRScanner { text in
                            Task {
                                if let (record, q2) = await model.scanInvitation(text) { joined = (record, q2) }
                            }
                        }
                    }
                }
                .padding()
            }
            .navigationTitle("Beitreten")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Schließen") { dismiss() } } }
            .task {
                while !Task.isCancelled {
                    if joined != nil { await model.reload() }
                    try? await Task.sleep(for: .seconds(1))
                }
            }
        }
    }
}
