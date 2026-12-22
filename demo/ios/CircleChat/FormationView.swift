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

                // The next step comes before the roster, so it is on screen at once.
                if status.stopped == nil {
                    if record.creator && status.stage == .allBound {
                        Section {
                            Button("Circle starten") { Task { await model.finalize(record) } }
                                .buttonStyle(.borderedProminent).accessibilityIdentifier("start")
                        }
                    }
                    if !record.creator && status.stage == .awaitingConsent {
                        Section { consent(status, record) }
                    }
                }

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

                if status.stopped == nil, status.stage != .activated {
                    Section { Button("Abbrechen", role: .destructive) { confirmCancel = true } }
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

    /// CP-PC-001 PC-15: after a code the four digits stand next to the consent.
    /// They are not stored, so a restart in between ends this attempt.
    @ViewBuilder private func consent(_ status: FormationStatus, _ record: CircleRecord) -> some View {
        if let sas = model.sas[record.formationID] {
            Text("Zeigt das Gerät von \(creatorLabel(status)) dieselben vier Ziffern? Tritt nur dann bei.")
            SASView(sas: sas)
        }
        if model.sas[record.formationID] == nil, model.pairedByCode(record) {
            Text("Die vier Ziffern dieser Paarung sind nach dem Neustart der App nicht mehr da. Ohne den Vergleich ist kein Beitritt möglich. Brich ab und lass dich zu einem neuen Circle einladen.")
                .foregroundStyle(.red)
        } else {
            Text("Die gegenseitige Prüfung mit \(creatorLabel(status)) ist abgeschlossen. Möchtest du diesem Circle beitreten?")
            Button("Beitreten") { Task { await model.consent(record) } }
                .buttonStyle(.borderedProminent).accessibilityIdentifier("consent")
        }
    }

    private func creatorLabel(_ status: FormationStatus) -> String {
        status.slots.first(where: \.creator)?.displayLabel ?? "der erstellenden Person"
    }
}

extension FormationSlot: @retroactive Identifiable {
    public var id: String { slotId }
}

/// How two people pair: two QR scans (CP-FP-001) or one typed code (CP-PC-001).
enum PairingMethod: String, CaseIterable, Identifiable {
    case qr = "QR-Code"
    case code = "Code"
    var id: Self { self }
}

/// The creator pairs one person, by QR (shows Q1, scans Q2) or by code. Each
/// method starts only when chosen: a slot has one live session, so the other
/// method's session ends (PC-13).
struct PairSlotView: View {
    let record: CircleRecord
    let slot: FormationSlot
    @EnvironmentObject private var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @State private var method: PairingMethod?

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 20) {
                    // A code run that goes on in the background is shown again.
                    switch method ?? (model.codeOffers[slot.slotId] == nil ? nil : .code) {
                    case nil:
                        Text("\(slot.displayLabel) muss direkt bei dir sein. Wie möchtet ihr euch paaren?").multilineTextAlignment(.center)
                        Button { method = .qr } label: { Label("QR-Codes scannen", systemImage: "qrcode").frame(maxWidth: .infinity) }
                            .buttonStyle(.borderedProminent).accessibilityIdentifier("pair-qr")
                        Button { method = .code } label: { Label("Code zeigen", systemImage: "number").frame(maxWidth: .infinity) }
                            .buttonStyle(.bordered).accessibilityIdentifier("pair-by-code")
                    case .qr:
                        PairByQRView(record: record, slot: slot) { dismiss() }
                        Button("Stattdessen Code zeigen") { method = .code }.font(.footnote)
                    case .code:
                        OfferCodeView(record: record, slot: slot) { dismiss() }
                        Button("Stattdessen QR-Codes scannen") { method = .qr }.font(.footnote)
                    }
                }
                .padding()
            }
            .navigationTitle("\(slot.displayLabel) paaren")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Schließen") { dismiss() } } }
        }
    }
}

/// Shows Q1, then scans that person's Q2.
private struct PairByQRView: View {
    let record: CircleRecord
    let slot: FormationSlot
    let onScanned: () -> Void
    @EnvironmentObject private var model: AppModel
    @State private var q1: String?
    @State private var scanning = false

    var body: some View {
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
                        onScanned()
                    }
                }
            }
        }
        .task { q1 = await model.pairingQR(record, slotID: slot.slotId) }
    }
}

/// The invitee scans Q1 and shows Q2, or types a code; the consent follows in
/// the formation view.
struct JoinView: View {
    @EnvironmentObject private var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @State private var method = PairingMethod.qr
    @State private var joined: (record: CircleRecord, q2: String)?

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 20) {
                    if joined == nil, model.codeEntry == nil {
                        Picker("Paarung", selection: $method) {
                            ForEach(PairingMethod.allCases) { Text($0.rawValue).tag($0) }
                        }
                        .pickerStyle(.segmented)
                    }
                    if let joined {
                        Text("Zeige diesen Code der Person, die dich einlädt.").multilineTextAlignment(.center)
                        QRCodeView(text: joined.q2)
                        let stage = model.statuses[joined.record.formationID]?.stage
                        Text(stage?.title ?? "").font(.footnote).foregroundStyle(.secondary)
                        if stage == .awaitingConsent {
                            Button("Weiter zur Bestätigung") { dismiss() }.buttonStyle(.borderedProminent).accessibilityIdentifier("continue")
                        }
                    } else if method == .code {
                        EnterCodeView { dismiss() }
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
                    if joined != nil || model.codeEntry != nil { await model.reload() }
                    try? await Task.sleep(for: .seconds(1))
                }
            }
            // Leaving the sheet gives up a code that has not paired yet.
            .onDisappear { Task { await model.cancelCodeEntry() } }
        }
    }
}
