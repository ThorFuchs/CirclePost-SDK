// What the person sees of a formation (CP-FP-001 §5.6): the intended roster,
// who is personally paired, the verified group, readiness, provider pending
// and locally active stay distinct; a QR scan alone is never shown as done.
import CircleChatKit
import CirclePost

extension FormationStage {
    var title: String {
        switch self {
        case .pairing: "Paarung: Personen nacheinander paaren"
        case .allBound: "Alle Personen gepaart – Circle kann starten"
        case .awaitingChallenge: "Einladung geprüft – warte auf die Gegenseite"
        case .awaitingConfirm: "Gegenseitige Prüfung läuft"
        case .awaitingConsent: "Geprüft – bitte Beitritt bestätigen"
        case .awaitingAttestation: "Zugestimmt – warte auf Bestätigung"
        case .bound: "Gepaart – warte auf den Start"
        case .finalizing: "Gruppe wird gebildet"
        case .offerSent: "Schlüsselpaket gesendet"
        case .groupEstablished: "MLS-Gruppe geprüft – sammle Bereitschaft"
        case .readinessComplete: "Alle bereit – Anbieter wird bestätigt"
        case .activated: "Aktiv"
        }
    }

    /// Invitee: consent was given (or the attempt is further along).
    var isPastConsent: Bool {
        switch self {
        case .pairing, .allBound, .awaitingChallenge, .awaitingConfirm, .awaitingConsent: false
        default: true
        }
    }
}

extension SlotState {
    var title: String {
        switch self {
        case .open: "offen"
        case .pairing: "Paarung läuft"
        case .bound: "gepaart"
        case .unknown: "unbekannt"
        }
    }
}
