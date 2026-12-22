// One formation attempt, as creator or invitee, and pairing by two QR scans
// (CP-FP-001) or one typed code (CP-PC-001). The core runs the protocol;
// these screens only show its state. The code and the four digits live in
// memory only: never logged, stored or offered for copying (PC-3, PC-9, PC-16).
package org.circlepost.demo.chat

import android.content.pm.ApplicationInfo
import android.view.WindowManager
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import org.circlepost.chat.CircleRecord
import org.circlepost.chat.CodeOffer
import org.circlepost.mls.FormationStage
import org.circlepost.mls.FormationStatus
import org.circlepost.mls.SlotState

@Composable
fun FormationScreen(model: AppModel, state: AppState, record: CircleRecord, back: () -> Unit, pair: (String) -> Unit) =
    Screen(record.title, back) {
        val status = state.statuses[record.formationId] ?: return@Screen
        var confirmCancel by remember { mutableStateOf(false) }
        Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(12.dp)) {
            Text(status.stage.title, Modifier.testTag("stage"), style = MaterialTheme.typography.titleMedium)
            status.stopped?.let { Text("Gestoppt: $it", color = MaterialTheme.colorScheme.error) }
            state.activation[record.formationId]?.let { Text(it) }
            if (status.memberCount > 0u) Text("Bereitschaft: ${status.readinessCount} von ${status.memberCount}")
            Text("Verbundene Geräte im selben WLAN: ${state.peers}")

            if (status.stopped == null) {
                if (record.creator && status.stage == FormationStage.ALL_BOUND) {
                    Button({ model.finalizeFormation(record) }, Modifier.fillMaxWidth().testTag("start")) { Text("Circle starten") }
                }
                if (!record.creator && status.stage == FormationStage.AWAITING_CONSENT) Consent(model, state, record, status)
            }

            Text("Personen", style = MaterialTheme.typography.titleSmall)
            for (slot in status.slots) Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(slot.displayLabel + if (slot.own) " (du)" else "")
                    Text(if (slot.creator) "erstellt den Circle" else slot.state.title, style = MaterialTheme.typography.bodySmall)
                }
                if (record.creator && !slot.own && slot.state != SlotState.BOUND && status.stopped == null) {
                    OutlinedButton({ pair(slot.slotId) }, Modifier.testTag("pair")) { Text("Paaren") }
                }
            }
            Text(
                if (record.creator) "Du paarst jede Person selbst."
                else "Die anderen Personen hat die erstellende Person gepaart und bestätigt; du hast sie nicht selbst geprüft.",
                style = MaterialTheme.typography.bodySmall,
            )
            if (status.stopped == null && status.stage != FormationStage.ACTIVATED) {
                TextButton({ confirmCancel = true }) { Text("Abbrechen", color = MaterialTheme.colorScheme.error) }
            }
        }
        if (confirmCancel) {
            Confirm("Formation abbrechen?", "Der Versuch wird endgültig gestoppt.", "Abbrechen", { confirmCancel = false }) { model.cancel(record) }
        }
    }

/**
 * CP-PC-001 PC-15: after a code the four digits stand next to the consent.
 * They are not stored, so a restart in between ends this attempt.
 */
@Composable
private fun Consent(model: AppModel, state: AppState, record: CircleRecord, status: FormationStatus) {
    val creator = status.slots.firstOrNull { it.creator }?.displayLabel ?: "der erstellenden Person"
    val sas = state.sas[record.formationId]
    if (sas == null && record.formationId in state.pairedByCode) {
        Text(
            "Die vier Ziffern dieser Paarung sind nach dem Neustart der App nicht mehr da. Ohne den Vergleich ist kein Beitritt möglich. Brich ab und lass dich zu einem neuen Circle einladen.",
            color = MaterialTheme.colorScheme.error,
        )
        return
    }
    if (sas != null) {
        Text("Zeigt das Gerät von $creator dieselben vier Ziffern? Tritt nur dann bei.")
        Sas(sas)
    }
    Text("Die gegenseitige Prüfung mit $creator ist abgeschlossen. Möchtest du diesem Circle beitreten?")
    Button({ model.consent(record) }, Modifier.fillMaxWidth().testTag("consent")) { Text("Beitreten") }
}

/** The four digits both people compare (PC-15). */
@Composable
private fun Sas(sas: String) {
    Secret()
    Text(sas, Modifier.testTag("sas"), fontSize = 56.sp, fontWeight = FontWeight.Bold, fontFamily = FontFamily.Monospace)
}

/** No screenshots or screen recording while a code or the digits are shown (not in debug builds). */
@Composable
private fun Secret() {
    val activity = LocalActivity.current ?: return
    if (activity.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0) return
    DisposableEffect(activity) {
        activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        onDispose { activity.window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE) }
    }
}

/**
 * The creator pairs one person. Each method starts only when chosen: a slot
 * has one live session, so the other method's session ends (PC-13).
 */
@Composable
fun PairSlotScreen(model: AppModel, state: AppState, record: CircleRecord, slotId: String, back: () -> Unit) {
    val name = state.statuses[record.formationId]?.slots?.firstOrNull { it.slotId == slotId }?.displayLabel ?: "Person"
    Screen("$name paaren", back) {
        // A code run that goes on in the background is shown again.
        var code by remember { mutableStateOf(if (slotId in state.codeOffers) true else null) }
        Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(16.dp)) {
            when (code) {
                null -> {
                    Text("$name muss direkt bei dir sein. Wie möchtet ihr euch paaren?")
                    Button({ code = false }, Modifier.fillMaxWidth().testTag("pair-qr")) { Text("QR-Codes scannen") }
                    OutlinedButton({ code = true }, Modifier.fillMaxWidth().testTag("pair-by-code")) { Text("Code zeigen") }
                }
                false -> {
                    var q1 by remember { mutableStateOf<String?>(null) }
                    LaunchedEffect(slotId) { model.pairingQr(record, slotId) { q1 = it } }
                    Text("1. $name scannt diesen Code mit „Beitreten“.")
                    q1?.let { QrCode(it) }
                    ScanButton("2. Antwort-Code von $name scannen") {
                        model.scanResponse(record, it)
                        back()
                    }
                    TextButton({ code = true }) { Text("Stattdessen Code zeigen") }
                }
                true -> {
                    LaunchedEffect(slotId) { if (slotId !in state.codeOffers) model.offerCode(record, slotId) }
                    OfferCode(model, state.codeOffers[slotId], record, slotId, name, back)
                    TextButton({ code = false }) { Text("Stattdessen QR-Codes scannen") }
                }
            }
        }
    }
}

/** The creator's side for one slot: show the code, then compare the digits. */
@Composable
private fun OfferCode(model: AppModel, offer: CodeOfferState?, record: CircleRecord, slotId: String, name: String, paired: () -> Unit) {
    val small = MaterialTheme.typography.bodySmall
    val error = MaterialTheme.colorScheme.error

    @Composable
    fun newCode() = OutlinedButton({ model.offerCode(record, slotId) }) { Text("Neuen Code zeigen") }

    when (offer) {
        null -> {}
        is CodeOfferState.Shown -> {
            Text("$name wählt „Beitreten“, dann „Code“, und tippt diesen Code ein.")
            Code(offer.offer)
            Text("Zeige den Code direkt oder lies ihn persönlich vor. Schicke ihn nie per Messenger, E-Mail oder Screenshot.", style = small, color = error)
            Text(if (offer.answered) "Ein Gerät prüft den Code …" else "Warte auf die Eingabe …")
            if (offer.answered) Text("Meldet das andere Gerät einen falschen Code, zeige einen neuen. Jeder Code gilt nur einmal.", style = small)
            newCode()
        }
        is CodeOfferState.Verified -> {
            Text("Zeigt das Gerät von $name dieselben vier Ziffern?", style = MaterialTheme.typography.titleMedium)
            Sas(offer.sas)
            Button({ model.confirmCode(slotId, paired) }, Modifier.fillMaxWidth().testTag("sas-confirm")) { Text("Ja, dieselben Ziffern") }
            OutlinedButton({ model.rejectCode(slotId) }, Modifier.fillMaxWidth().testTag("sas-reject")) { Text("Nein, andere Ziffern", color = error) }
            Text("Vergleicht die Ziffern direkt auf beiden Bildschirmen. Unterscheiden sie sich, hat womöglich ein anderes Gerät den Code benutzt.", style = small)
        }
        is CodeOfferState.Failed -> {
            Text("Diese Paarung ist fehlgeschlagen (${offer.failures} von 3 Versuchen). Der Code ist verbraucht.", color = error)
            newCode()
        }
        CodeOfferState.Stopped -> {
            Text("Nach drei Fehlversuchen gestoppt", style = MaterialTheme.typography.titleMedium, color = error)
            Text("Möglicherweise hat jemand versucht, sich mit einem falschen oder mitgehörten Code zu paaren. Mach nur weiter, wenn $name direkt bei dir ist.")
            OutlinedButton({ model.continueCodePairing(record, slotId) }) { Text("Trotzdem weitermachen") }
        }
    }
}

@Composable
private fun Code(offer: CodeOffer) {
    val left by produceState(offer.expiresAt.toLong() - System.currentTimeMillis() / 1000, offer) {
        while (value > 0) {
            delay(1000)
            value = offer.expiresAt.toLong() - System.currentTimeMillis() / 1000
        }
    }
    if (left <= 0) {
        Text("Der Code ist abgelaufen.", color = MaterialTheme.colorScheme.error)
        return
    }
    Secret()
    Text(offer.code, Modifier.testTag("pair-code"), fontSize = 32.sp, fontWeight = FontWeight.Bold, fontFamily = FontFamily.Monospace)
    Text("Gültig noch ${left / 60}:${(left % 60).toString().padStart(2, '0')}", style = MaterialTheme.typography.bodySmall)
}

/** The invitee scans Q1 and shows Q2, or types a code; the consent follows in the formation screen. */
@Composable
fun JoinScreen(model: AppModel, state: AppState, back: () -> Unit, open: (formationId: String) -> Unit) = Screen("Beitreten", back) {
    var byCode by remember { mutableStateOf(false) }
    var answer by remember { mutableStateOf<Pair<String, String>?>(null) }
    val next = { id: String ->
        model.cancelCodeEntry()
        open(id)
    }
    Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(16.dp)) {
        val shown = answer
        when {
            shown != null -> {
                Text("Zeige diesen Code der Person, die dich einlädt.")
                QrCode(shown.second)
                val status = state.statuses[shown.first]
                Text(status?.stage?.title.orEmpty())
                if (status?.stage == FormationStage.AWAITING_CONSENT) {
                    Button({ next(shown.first) }, Modifier.fillMaxWidth().testTag("continue")) { Text("Weiter zur Bestätigung") }
                }
            }
            byCode || state.codeEntry != null -> EnterCode(model, state, next)
            else -> {
                Text("Scanne den QR-Code auf dem Gerät der Person, die dich einlädt, oder tippe ihren Code ein.")
                ScanButton("QR-Code scannen") { text -> model.scanInvitation(text) { id, q2 -> answer = id to q2 } }
                OutlinedButton({ byCode = true }, Modifier.fillMaxWidth().testTag("join-by-code")) { Text("Code eingeben") }
            }
        }
    }
}

/** The invitee's side: type the code, then compare the digits. */
@Composable
private fun EnterCode(model: AppModel, state: AppState, next: (String) -> Unit) {
    val error = MaterialTheme.colorScheme.error
    when (val entry = state.codeEntry) {
        is CodeEntryState.Running -> {
            Text(if (entry.checking) "Der Code wird geprüft …" else "Suche das Gerät mit diesem Code im selben WLAN …")
            TextButton(model::cancelCodeEntry) { Text("Anderen Code eingeben") }
        }
        is CodeEntryState.Joined -> {
            val status = state.statuses[entry.formationId]
            state.sas[entry.formationId]?.let {
                Text("Vergleicht diese vier Ziffern auf beiden Bildschirmen.", style = MaterialTheme.typography.titleMedium)
                Sas(it)
            }
            when {
                status?.stopped != null -> Text("Gestoppt: ${status.stopped}", color = error)
                status?.stage == FormationStage.AWAITING_CONSENT ->
                    Button({ next(entry.formationId) }, Modifier.fillMaxWidth().testTag("continue")) { Text("Weiter zur Bestätigung") }
                else -> Text("Die einladende Person bestätigt die Ziffern jetzt auf ihrem Gerät.")
            }
        }
        CodeEntryState.WrongCode -> {
            Text("Falscher Code. Jeder Code gilt nur einmal: Lass dir einen neuen zeigen.", color = error)
            CodeField(model)
        }
        is CodeEntryState.Failed -> {
            Text("Paarung fehlgeschlagen: ${entry.reason}", color = error)
            CodeField(model)
        }
        null -> {
            Text("Tippe den Code vom Bildschirm der Person ein, die dich einlädt.")
            CodeField(model)
        }
    }
}

@Composable
private fun CodeField(model: AppModel) {
    var code by remember { mutableStateOf("") }
    OutlinedTextField(
        code, { code = it }, Modifier.fillMaxWidth().testTag("code-text"), label = { Text("NNN-PPPP-PPPP") }, singleLine = true,
        // The password type keeps the code out of the keyboard's suggestions and learning.
        keyboardOptions = KeyboardOptions(KeyboardCapitalization.Characters, autoCorrectEnabled = false, keyboardType = KeyboardType.Password),
    )
    Button({ model.enterCode(code) }, Modifier.fillMaxWidth().testTag("code-apply"), enabled = code.isNotBlank()) { Text("Code prüfen") }
    Text(
        "Nimm nur einen Code, den du direkt siehst oder persönlich hörst, nie einen aus einer Nachricht.",
        Modifier.padding(bottom = 16.dp), style = MaterialTheme.typography.bodySmall,
    )
}
