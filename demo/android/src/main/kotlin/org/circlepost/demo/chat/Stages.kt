// What the person sees of a formation (CP-FP-001 §5.6): the intended roster,
// who is personally paired, the verified group, readiness, provider pending
// and locally active stay distinct; a QR scan alone is never shown as done.
package org.circlepost.demo.chat

import org.circlepost.mls.FormationStage
import org.circlepost.mls.SlotState

val FormationStage.title: String
    get() = when (this) {
        FormationStage.PAIRING -> "Paarung: Personen nacheinander paaren"
        FormationStage.ALL_BOUND -> "Alle Personen gepaart – Circle kann starten"
        FormationStage.AWAITING_CHALLENGE -> "Einladung geprüft – warte auf die Gegenseite"
        FormationStage.AWAITING_CONFIRM -> "Gegenseitige Prüfung läuft"
        FormationStage.AWAITING_CONSENT -> "Geprüft – bitte Beitritt bestätigen"
        FormationStage.AWAITING_ATTESTATION -> "Zugestimmt – warte auf Bestätigung"
        FormationStage.BOUND -> "Gepaart – warte auf den Start"
        FormationStage.FINALIZING -> "Gruppe wird gebildet"
        FormationStage.OFFER_SENT -> "Schlüsselpaket gesendet"
        FormationStage.GROUP_ESTABLISHED -> "MLS-Gruppe geprüft – sammle Bereitschaft"
        FormationStage.READINESS_COMPLETE -> "Alle bereit – Anbieter wird bestätigt"
        FormationStage.ACTIVATED -> "Aktiv"
    }

/** Invitee: consent was given (or the attempt is further along). */
val FormationStage.isPastConsent: Boolean
    get() = this !in setOf(
        FormationStage.PAIRING, FormationStage.ALL_BOUND, FormationStage.AWAITING_CHALLENGE,
        FormationStage.AWAITING_CONFIRM, FormationStage.AWAITING_CONSENT,
    )

val SlotState.title: String
    get() = when (this) {
        SlotState.OPEN -> "offen"
        SlotState.PAIRING -> "Paarung läuft"
        SlotState.BOUND -> "gepaart"
        SlotState.UNKNOWN -> "unbekannt"
    }
