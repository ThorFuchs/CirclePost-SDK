// The app's state: the device (engine, hub, store, keys), the carrier and the
// settings. Formation and activation run here; each open chat has its own
// ChatModel. Counterpart of demo/ios/CircleChat/AppModel.swift.
package org.circlepost.demo.chat

import android.app.Application
import android.content.Context
import androidx.core.content.edit
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.circlepost.CirclePostClient
import org.circlepost.CirclePostTransport
import org.circlepost.DeliveryOrigin
import org.circlepost.OkHttpTransport
import org.circlepost.android.AndroidCircleStorage
import org.circlepost.android.AndroidKeystoreAuthorizationKeyStore
import org.circlepost.chat.ActivationProgress
import org.circlepost.chat.ChatDevice
import org.circlepost.chat.CircleChat
import org.circlepost.chat.CircleRecord
import org.circlepost.chat.CodeEvent
import org.circlepost.chat.CodeOffer
import org.circlepost.chat.CodePairingStoppedException
import org.circlepost.chat.EnvelopeDisposition
import org.circlepost.chat.FileChatStore
import org.circlepost.chat.LanCarrier
import org.circlepost.chat.Rendezvous
import org.circlepost.ffi.CodeMessageKind
import org.circlepost.ffi.codeMessageInfo
import org.circlepost.ffi.codeNameplate
import org.circlepost.mls.CircleMlsException
import org.circlepost.mls.FormationStage
import org.circlepost.mls.FormationStatus

/** Holds the transport for all provider requests; a test sets its own before the activity starts. */
class CircleChatApplication : Application() {
    /** With a port, every request goes to 127.0.0.1 on this device, signed for the pinned HTTPS origin; without, to the origin. */
    var transport: (port: Int?) -> CirclePostTransport = { port ->
        if (port == null) OkHttpTransport() else requireNotNull(OkHttpTransport.loopback(port)) { "Port $port" }
    }
}

/** Creator: where the code run of one slot stands. In memory only (CP-PC-001 PC-3). */
sealed class CodeOfferState {
    /** The code is on this screen; with [answered] someone typed it and the other device's proof is outstanding. */
    data class Shown(val offer: CodeOffer, val answered: Boolean = false) : CodeOfferState()

    /** The code was proven: compare the four digits. */
    data class Verified(val sas: String) : CodeOfferState()

    /** The code is used up; a new one is needed (PC-4). */
    data class Failed(val failures: Int) : CodeOfferState()

    /** Three failed runs: only the person may go on (PC-5). */
    data object Stopped : CodeOfferState()
}

/** Invitee: where the typed code stands. */
sealed class CodeEntryState {
    /** [checking]: a device with this code was found. */
    data class Running(val nameplate: String, val checking: Boolean = false) : CodeEntryState()
    data class Joined(val formationId: String) : CodeEntryState()
    data object WrongCode : CodeEntryState()
    data class Failed(val reason: String) : CodeEntryState()
}

data class AppState(
    val ready: Boolean = false,
    val records: List<CircleRecord> = emptyList(),
    val statuses: Map<String, FormationStatus> = emptyMap(),
    val activation: Map<String, String> = emptyMap(),
    val codeOffers: Map<String, CodeOfferState> = emptyMap(),
    val codeEntry: CodeEntryState? = null,
    /** Invitee: the four digits by FormationID until the consent (PC-9, PC-15). */
    val sas: Map<String, String> = emptyMap(),
    /** Invitee: attempts paired by code. Only the fact is stored, never the code or the digits. */
    val pairedByCode: Set<String> = emptySet(),
    val peers: Int = 0,
    val error: String? = null,
)

class AppModel(private val app: Application) : AndroidViewModel(app) {
    private val mutable = MutableStateFlow(AppState())
    val state: StateFlow<AppState> = mutable
    private val settings = app.getSharedPreferences("settings", Context.MODE_PRIVATE)
    private val codePaired = app.getSharedPreferences("code-paired", Context.MODE_PRIVATE)

    var deliveryOrigin: String
        get() = settings.getString("deliveryOrigin", null) ?: "https://delivery.example:8443"
        set(value) = settings.edit { putString("deliveryOrigin", value) }
    /** The provider is reached through `adb reverse`; off, the requests go to the origin over HTTPS. */
    var usesLoopback: Boolean
        get() = settings.getBoolean("usesLoopback", true)
        set(value) = settings.edit { putBoolean("usesLoopback", value) }
    var loopbackPort: Int
        get() = settings.getInt("loopbackPort", 8787)
        set(value) = settings.edit { putInt("loopbackPort", value) }

    private var device: ChatDevice? = null
    private val carrier = LanCarrier(
        NsdDiscovery(app),
        onEnvelope = ::received,
        onConnected = { device?.let { it.hub.retransmit(it.formingIds()) } },
        onPeers = { peers -> mutable.update { it.copy(peers = peers.size) } },
        keepAlive = ::shortKeepAlive,
    )
    private val reloading = Mutex()
    private val activations = HashMap<String, Job>()

    init {
        viewModelScope.launch(Dispatchers.IO) { guarded(::open) }
    }

    private suspend fun open() {
        val transport = (app as CircleChatApplication).transport(loopbackPort.takeIf { usesLoopback })
        val opened = ChatDevice(
            AndroidCircleStorage.openEngine(app), FileChatStore(File(AndroidCircleStorage.directory(app), "chat")),
            AndroidKeystoreAuthorizationKeyStore(app), { origin -> CirclePostClient(DeliveryOrigin(origin), transport) },
        )
        opened.hub.connect(carrier::send)
        device = opened
        mutable.update { it.copy(ready = true, pairedByCode = codePaired.all.keys.toSet()) }
        reload(opened)
    }

    override fun onCleared() {
        // Closing sockets is network work: not on the main thread.
        Thread(carrier::close).start()
    }

    // Formation

    fun createCircle(ownLabel: String, otherLabels: List<String>, done: () -> Unit) = launch {
        it.createCircle(ownLabel, otherLabels, deliveryOrigin)
        onMain(done)
    }

    /** Q1 for one slot. A code shown for it ends. */
    fun pairingQr(record: CircleRecord, slotId: String, show: (String) -> Unit) = launch {
        val qr = it.hub.pairingQr(record.formationId, slotId)
        offer(slotId, null)
        onMain { show(qr) }
    }

    fun scanResponse(record: CircleRecord, qrText: String) = launch { it.hub.scanResponse(record.formationId, qrText) }

    fun scanInvitation(qrText: String, show: (formationId: String, q2: String) -> Unit) = launch {
        val (record, q2) = it.scanInvitation(qrText)
        onMain { show(record.formationId, q2) }
    }

    fun consent(record: CircleRecord) = launch { it.hub.consent(record.formationId) }

    fun finalizeFormation(record: CircleRecord) = launch { it.hub.finalizeFormation(record.formationId) }

    fun cancel(record: CircleRecord) = launch { it.stop(record.formationId) }

    /** The chat of an activated Circle; blocks on storage. */
    fun chat(formationId: String): CircleChat? = device?.chat(formationId)

    fun markClosed(formationId: String) = launch { it.markClosed(formationId) }

    // Code pairing (CP-PC-001)

    /** Creator: a new code for one slot; the previous one ends. */
    fun offerCode(record: CircleRecord, slotId: String) = launch { offerCode(it, record, slotId) }

    private fun offerCode(device: ChatDevice, record: CircleRecord, slotId: String) {
        val next = try {
            CodeOfferState.Shown(device.hub.offerCode(record.formationId, slotId))
        } catch (_: CodePairingStoppedException) {
            CodeOfferState.Stopped
        }
        offer(slotId, next)
    }

    /** Creator: both screens show the same four digits. */
    fun confirmCode(slotId: String, done: () -> Unit) = launch {
        offer(slotId, null)
        it.hub.confirmCode(slotId)
        onMain(done)
    }

    /** Creator: the digits differ; the code is used up. */
    fun rejectCode(slotId: String) = launch { offer(slotId, failed(it.hub.rejectCode(slotId))) }

    /** Creator: the person goes on after three failed runs (PC-5). */
    fun continueCodePairing(record: CircleRecord, slotId: String) = launch {
        it.hub.continueCodePairing(record.formationId, slotId)
        offerCode(it, record, slotId)
    }

    /** Invitee: runs the typed code. */
    fun enterCode(code: String) = launch { device ->
        try {
            val nameplate = codeNameplate(code)
            // Set first: events of this run may arrive before enterCode returns.
            entry { CodeEntryState.Running(nameplate) }
            if (device.enterCode(code)) checking(nameplate)
        } catch (_: CircleMlsException) {
            entry { null }
            fail("Das ist kein gültiger Code. Er hat die Form NNN-PPPP-PPPP.")
        }
    }

    /** Invitee: gives up on the typed code, or leaves the finished run's screen. */
    fun cancelCodeEntry() = launch {
        if (state.value.codeEntry is CodeEntryState.Running) it.cancelCodeEntry()
        entry { null }
    }

    private fun received(device: ChatDevice, event: CodeEvent) {
        when (event) {
            is CodeEvent.Started -> checking(event.nameplate)
            is CodeEvent.Answered ->
                (state.value.codeOffers[event.slotId] as? CodeOfferState.Shown)?.let { offer(event.slotId, it.copy(answered = true)) }
            is CodeEvent.Joined -> try {
                // Before the record exists: a restart must not lose that the
                // digits still have to be compared.
                codePaired.edit(commit = true) { putBoolean(event.formationId, true) }
                device.codeJoined(event.formationId)
                mutable.update {
                    it.copy(
                        sas = it.sas + (event.formationId to event.sas), pairedByCode = it.pairedByCode + event.formationId,
                        codeEntry = CodeEntryState.Joined(event.formationId),
                    )
                }
            } catch (e: Exception) {
                entry { CodeEntryState.Failed(describe(e)) }
            }
            is CodeEvent.Verified -> offer(event.slotId, CodeOfferState.Verified(event.sas))
            is CodeEvent.WrongCode -> {
                val slot = event.slotId
                if (slot != null) offer(slot, failed(event.failures ?: 0)) else entry { CodeEntryState.WrongCode }
            }
        }
    }

    private fun failed(failures: Int) = if (failures >= 3) CodeOfferState.Stopped else CodeOfferState.Failed(failures)

    private fun offer(slotId: String, next: CodeOfferState?) =
        mutable.update { it.copy(codeOffers = if (next == null) it.codeOffers - slotId else it.codeOffers + (slotId to next)) }

    private fun entry(next: (CodeEntryState?) -> CodeEntryState?) = mutable.update { it.copy(codeEntry = next(it.codeEntry)) }

    private fun checking(nameplate: String) =
        entry { if (it == CodeEntryState.Running(nameplate)) CodeEntryState.Running(nameplate, checking = true) else it }

    // Carrier

    /** Runs on a connection thread of the carrier. */
    private fun received(envelope: ByteArray, peer: String) {
        val device = device ?: return
        when (val disposition = device.hub.receive(envelope)) {
            EnvelopeDisposition.NotForThisDevice -> carrier.forward(envelope, peer)
            is EnvelopeDisposition.Code -> received(device, disposition.event)
            is EnvelopeDisposition.Rejected -> {
                // The core refused the creator's answer: this run is over.
                val answer = try {
                    codeMessageInfo(envelope).kind == CodeMessageKind.TWO
                } catch (_: CircleMlsException) {
                    false
                }
                if (answer) entry { if (it is CodeEntryState.Running) CodeEntryState.Failed(disposition.reason) else it }
            }
            else -> {}
        }
        reload()
    }

    /**
     * Reads records and statuses, updates the carrier's attempts and starts
     * activation where readiness is complete.
     */
    fun reload() = launch {}

    private suspend fun reload(device: ChatDevice) = reloading.withLock {
        val known = state.value.statuses
        val fresh = device.records().filter { !it.activated || known[it.formationId]?.stage != FormationStage.ACTIVATED }
            .associate { it.formationId to device.status(it.formationId) }
        // The digits are compared before the consent; after it they are not needed.
        val settled = fresh.filterValues { it.stopped != null || it.stage.isPastConsent }.keys
        if (settled.any(codePaired::contains)) codePaired.edit { settled.forEach(::remove) }
        val records = device.records().sortedByDescending { it.createdAt }
        mutable.update {
            it.copy(records = records, statuses = it.statuses + fresh, sas = it.sas - settled, pairedByCode = it.pairedByCode - settled)
        }
        // Before a code run the invitee knows only the code's nameplate.
        val now = state.value
        val codes = now.codeOffers.values.mapNotNull { (it as? CodeOfferState.Shown)?.offer?.nameplate } +
            listOfNotNull((now.codeEntry as? CodeEntryState.Running)?.nameplate)
        carrier.setTags((device.formingIds().map(Rendezvous::tagOfFormation) + codes.map(Rendezvous::tagOfNameplate)).toSet())
        for ((id, status) in fresh) {
            if (status.stage == FormationStage.READINESS_COMPLETE && status.stopped == null && activations[id]?.isActive != true) {
                activations[id] = activate(device, id)
            }
        }
    }

    private fun activate(device: ChatDevice, id: String): Job {
        fun note(text: String?) = mutable.update { it.copy(activation = if (text == null) it.activation - id else it.activation + (id to text)) }
        note("Anbieter wird bestätigt …")
        return viewModelScope.launch(Dispatchers.IO) {
            try {
                when (val result = device.activateUntilSettled(id)) {
                    ActivationProgress.Activated -> note(null)
                    is ActivationProgress.Stopped -> note("Gestoppt: ${result.reason}")
                    is ActivationProgress.Waiting -> note("Wartet: ${result.reason}")
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // The next reload tries again.
                note("Fehler: ${describe(e)}")
            }
            reload(device)
        }
    }

    // Errors

    fun fail(message: String) = mutable.update { it.copy(error = message) }

    fun errorSeen() = mutable.update { it.copy(error = null) }

    /** Runs [body] off the main thread, shows its error, and reloads. */
    private fun launch(body: suspend (ChatDevice) -> Unit): Job = viewModelScope.launch(Dispatchers.IO) {
        val device = device ?: return@launch
        guarded { body(device) }
        guarded { reload(device) }
    }

    /** Callbacks of the screens change Compose state: only on the main thread. */
    private suspend fun onMain(body: () -> Unit) = withContext(Dispatchers.Main) { body() }

    private suspend fun guarded(body: suspend () -> Unit) {
        try {
            body()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            fail(describe(e))
        }
    }
}

fun describe(error: Throwable): String = when (error) {
    is CircleMlsException.InvalidInput -> "Ungültig: ${error.message}"
    is CircleMlsException.NotPermitted -> "Nicht erlaubt: ${error.message}"
    else -> error.message ?: error.toString()
}
