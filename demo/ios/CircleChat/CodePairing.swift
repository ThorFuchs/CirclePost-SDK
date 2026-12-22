// Pairing one person by a short code instead of two QR scans (CP-PC-001,
// SDK-D21 §4): the creator shows a code, the other person types it, and both
// compare four digits (the sas) before anyone goes on. The core runs the
// protocol (FormationHub); these screens only show its state.
//
// The code and the four digits live in memory only: they are never logged,
// stored or offered for copying (PC-3, PC-9, PC-16).
import CircleChatKit
import CirclePost
import SwiftUI

/// Creator: where the code run of one slot stands.
enum CodeOfferState: Equatable {
    /// The code is on this screen.
    case shown(CodeOffer)
    /// Someone typed a code; the other device's proof is outstanding.
    case answered(CodeOffer)
    /// The code was proven: compare the four digits.
    case verified(sas: String)
    /// The code is used up; a new one is needed (PC-4).
    case failed(failures: UInt32)
    /// Three failed runs: only the person may go on (PC-5).
    case stopped

    var nameplate: String? {
        switch self {
        case let .shown(offer), let .answered(offer): offer.nameplate
        default: nil
        }
    }
}

/// Invitee: where the typed code stands.
enum CodeEntryState: Equatable {
    /// No device with this code nearby yet.
    case searching(nameplate: String)
    case checking(nameplate: String)
    case joined(formationID: String)
    case wrongCode
    case failed(String)

    var nameplate: String? {
        switch self {
        case let .searching(nameplate), let .checking(nameplate): nameplate
        default: nil
        }
    }
}

/// The four digits both people compare (PC-15).
struct SASView: View {
    let sas: String

    var body: some View {
        Text(sas)
            .font(.system(size: 56, weight: .bold, design: .monospaced))
            .frame(maxWidth: .infinity)
            .privacySensitive()
            .accessibilityLabel(sas.map(String.init).joined(separator: " "))
            #if DEBUG
            .accessibilityIdentifier("sas")
            .accessibilityValue(sas)
            #endif
    }
}

/// The creator's side for one slot: show the code, then compare the digits.
struct OfferCodeView: View {
    let record: CircleRecord
    let slot: FormationSlot
    let onPaired: () -> Void
    @EnvironmentObject private var model: AppModel

    var body: some View {
        VStack(spacing: 20) {
            switch model.codeOffers[slot.slotId] {
            case nil:
                newCode
            case let .shown(offer):
                code(offer)
                Label("Warte auf die Eingabe …", systemImage: "hourglass").foregroundStyle(.secondary)
            case let .answered(offer):
                code(offer)
                Label("Ein Gerät prüft den Code …", systemImage: "arrow.left.arrow.right").foregroundStyle(.secondary)
                Text("Meldet das andere Gerät einen falschen Code, zeige einen neuen. Jeder Code gilt nur einmal.")
                    .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            case let .verified(sas):
                Text("Zeigt das Gerät von \(slot.displayLabel) dieselben vier Ziffern?").font(.headline).multilineTextAlignment(.center)
                SASView(sas: sas)
                Button("Ja, dieselben Ziffern") { Task { if await model.confirmCode(slotID: slot.slotId) { onPaired() } } }
                    .buttonStyle(.borderedProminent).accessibilityIdentifier("sas-confirm")
                Button("Nein, andere Ziffern", role: .destructive) { Task { await model.rejectCode(slotID: slot.slotId) } }
                    .accessibilityIdentifier("sas-reject")
                Text("Vergleicht die Ziffern direkt auf beiden Bildschirmen. Unterscheiden sie sich, hat womöglich ein anderes Gerät den Code benutzt.")
                    .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            case let .failed(failures):
                Label("Diese Paarung ist fehlgeschlagen (\(failures) von 3 Versuchen). Der Code ist verbraucht.", systemImage: "xmark.octagon")
                    .foregroundStyle(.red)
                newCode
            case .stopped:
                Label("Nach drei Fehlversuchen gestoppt", systemImage: "exclamationmark.shield").font(.headline).foregroundStyle(.red)
                Text("Möglicherweise hat jemand versucht, sich mit einem falschen oder mitgehörten Code zu paaren. Mach nur weiter, wenn \(slot.displayLabel) direkt bei dir ist.")
                    .multilineTextAlignment(.center)
                Button("Trotzdem weitermachen") { Task { await model.continueCodePairing(record, slotID: slot.slotId) } }
                    .buttonStyle(.bordered).accessibilityIdentifier("code-continue")
            }
        }
        .task { if model.codeOffers[slot.slotId] == nil { await model.offerCode(record, slotID: slot.slotId) } }
    }

    @ViewBuilder private func code(_ offer: CodeOffer) -> some View {
        let expiry = Date(timeIntervalSince1970: TimeInterval(offer.expiresAt))
        Text("\(slot.displayLabel) wählt „Beitreten“, dann „Code“, und tippt diesen Code ein.").multilineTextAlignment(.center)
        TimelineView(.periodic(from: .now, by: 1)) { context in
            if context.date < expiry {
                VStack(spacing: 8) {
                    Text(offer.code)
                        .font(.system(.largeTitle, design: .monospaced, weight: .bold))
                        .minimumScaleFactor(0.6).lineLimit(1)
                        .privacySensitive()
                        .accessibilityLabel(offer.code.map(String.init).joined(separator: " "))
                        #if DEBUG
                        .accessibilityIdentifier("pair-code")
                        .accessibilityValue(offer.code)
                        #endif
                    Text("Gültig noch \(Text(timerInterval: context.date ... expiry, countsDown: true))")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            } else {
                Text("Der Code ist abgelaufen.").foregroundStyle(.red)
            }
        }
        Text("Zeige den Code direkt oder lies ihn persönlich vor. Schicke ihn nie per Messenger, E-Mail oder Screenshot.")
            .font(.footnote).foregroundStyle(.orange).multilineTextAlignment(.center)
        newCode
    }

    private var newCode: some View {
        Button("Neuen Code zeigen") { Task { await model.offerCode(record, slotID: slot.slotId) } }
            .buttonStyle(.bordered).accessibilityIdentifier("code-new")
    }
}

/// The invitee's side: type the code, then compare the digits.
struct EnterCodeView: View {
    let onContinue: () -> Void
    @EnvironmentObject private var model: AppModel
    @State private var code = ""

    var body: some View {
        VStack(spacing: 20) {
            switch model.codeEntry {
            case .searching:
                ProgressView()
                Text("Suche das Gerät mit diesem Code in der Nähe …").multilineTextAlignment(.center)
                retry
            case .checking:
                ProgressView()
                Text("Der Code wird geprüft …")
                retry
            case let .joined(formationID):
                joined(formationID)
            case .wrongCode:
                Label("Falscher Code", systemImage: "xmark.octagon").font(.headline).foregroundStyle(.red)
                Text("Jeder Code gilt nur einmal. Lass dir einen neuen Code zeigen.").multilineTextAlignment(.center)
                field
            case let .failed(reason):
                Label("Paarung fehlgeschlagen", systemImage: "xmark.octagon").font(.headline).foregroundStyle(.red)
                Text(reason).font(.footnote).foregroundStyle(.secondary)
                field
            case nil:
                Text("Tippe den Code vom Bildschirm der Person ein, die dich einlädt.").multilineTextAlignment(.center)
                field
            }
        }
    }

    private var field: some View {
        VStack(spacing: 12) {
            TextField("NNN-PPPP-PPPP", text: $code)
                .textInputAutocapitalization(.characters).autocorrectionDisabled()
                .keyboardType(.asciiCapable)
                .font(.system(.title2, design: .monospaced))
                .multilineTextAlignment(.center)
                .textFieldStyle(.roundedBorder)
                .accessibilityIdentifier("code-text")
                .onSubmit(submit)
            Button("Code prüfen", action: submit)
                .buttonStyle(.borderedProminent)
                .disabled(code.trimmingCharacters(in: .whitespaces).isEmpty)
                .accessibilityIdentifier("code-apply")
            Text("Nimm nur einen Code, den du direkt siehst oder persönlich hörst, nie einen aus einer Nachricht.")
                .font(.footnote).foregroundStyle(.orange).multilineTextAlignment(.center)
        }
    }

    private var retry: some View {
        Button("Anderen Code eingeben") { Task { await model.cancelCodeEntry() } }.accessibilityIdentifier("code-retry")
    }

    private func submit() {
        let typed = code
        Task { if await model.enterCode(typed) { code = "" } }
    }

    @ViewBuilder private func joined(_ formationID: String) -> some View {
        let status = model.statuses[formationID]
        if let sas = model.sas[formationID] {
            Text("Vergleicht diese vier Ziffern auf beiden Bildschirmen.").font(.headline).multilineTextAlignment(.center)
            SASView(sas: sas)
        }
        if let stopped = status?.stopped {
            Text("Gestoppt: \(stopped)").foregroundStyle(.red)
        } else if status?.stage == .awaitingConsent {
            Button("Weiter zur Bestätigung", action: onContinue)
                .buttonStyle(.borderedProminent).accessibilityIdentifier("continue")
        } else {
            Text("Die einladende Person bestätigt die Ziffern jetzt auf ihrem Gerät.")
                .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
        }
    }
}
