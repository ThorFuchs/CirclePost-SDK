// One device's formation side (CP-FP-001 §3, §5) for a chat app: it calls the
// core for every step, hands each envelope the core produces to a carrier,
// and every envelope a carrier brings back to the core. The core decides
// everything: admission, order, replay, deadlines. Counterpart of
// Sources/CircleChatKit/FormationHub.swift.
//
// The carrier only moves opaque bytes and may deliver an envelope to every
// device it reaches. An envelope that arrives before its prerequisites is
// held here, bounded, and offered again after the next accepted one.
//
// Direct code pairing (CP-PC-001) uses the same carrier. The code runs are
// not durable: a run lost with the process consumes its code (PC-4).
package org.circlepost.chat

import org.circlepost.AuthorizationKey
import org.circlepost.ffi.CodeMessageInfo
import org.circlepost.ffi.CodeMessageKind
import org.circlepost.ffi.codeMessageInfo
import org.circlepost.ffi.codeNameplate
import org.circlepost.mls.AuthorizationPublicKey
import org.circlepost.mls.CircleMls
import org.circlepost.mls.CircleMlsException
import org.circlepost.mls.CodeCheck
import org.circlepost.mls.CodeJoin
import org.circlepost.mls.FormationCodeEntry
import org.circlepost.mls.FormationCodeOffer
import org.circlepost.mls.FormationOutput
import org.circlepost.mls.FormationStatus
import org.circlepost.mls.InvitationScan
import org.circlepost.mls.TransferDisposition

/** What the core made of one received envelope. */
public sealed class EnvelopeDisposition {
    public data object Accepted : EnvelopeDisposition()

    /** The exact envelope was admitted before; any cached response went out again. */
    public data object Duplicate : EnvelopeDisposition()

    /** Same envelope ID, different bytes: the core halted this attempt. */
    public data object Conflict : EnvelopeDisposition()

    /** No formation on this device holds the recipient key. */
    public data object NotForThisDevice : EnvelopeDisposition()

    /** It came before its prerequisites; held and offered again later. */
    public data object Deferred : EnvelopeDisposition()

    /** The core refused it (invalid, expired, unauthorized or terminal). */
    public data class Rejected(val reason: String) : EnvelopeDisposition()

    /** A code-pairing message for a code run on this device. */
    public data class Code(val event: CodeEvent) : EnvelopeDisposition()
}

/** What a code-pairing message did on this device (CP-PC-001). */
public sealed class CodeEvent {
    /** Invitee: the typed code was waiting for this announce; C1 went out. */
    public data class Started(val nameplate: String) : CodeEvent()

    /** Creator: the first C1 for a code was answered with C2. */
    public data class Answered(val slotId: String) : CodeEvent()

    /** Invitee: right code; C3 went out. Show [sas] before consent (PC-15) and call [ChatDevice.codeJoined]. */
    public data class Joined(val formationId: String, val sas: String) : CodeEvent()

    /**
     * Creator: the invitee proved the code. Show [sas] and let the person
     * compare it with the other screen: `confirmCode` or `rejectCode`.
     */
    public data class Verified(val slotId: String, val sas: String) : CodeEvent()

    /**
     * Wrong code. The creator side counts the slot's failed runs; after three,
     * no code is offered until `continueCodePairing` (PC-5).
     */
    public data class WrongCode(val slotId: String?, val failures: Int?) : CodeEvent()
}

/**
 * Three runs for this slot failed: someone may have used a wrong or overheard
 * code. Tell the person; only their explicit `continueCodePairing` allows
 * another code (PC-5).
 */
public class CodePairingStoppedException : Exception("code pairing stopped after three failed runs")

/** A code the creator shows to one person. */
public data class CodeOffer(
    /** `NNN-PPPP-PPPP`. Show it only on this device's screen. */
    val code: String,
    val slotId: String,
    /** The code expires with its Q1 (PC-5). */
    val expiresAt: ULong,
    /** For [Rendezvous.tagOfNameplate]. */
    val nameplate: String,
)

/**
 * Thread-safe; every call blocks on the engine. The outbound function runs
 * inside a call: it must only queue the envelopes and return.
 *
 * `clock` must be close to the clock of the computer: the MLS engine checks
 * the lifetime of a KeyPackage against that one.
 */
public class FormationHub(
    public val engine: CircleMls,
    private val clock: () -> ULong = { (System.currentTimeMillis() / 1000).toULong() },
) {
    private class Announce(val nameplate: String, val message: ByteArray)

    private class Typed(val code: String, val nameplate: String, val key: AuthorizationPublicKey)

    private class Entry(val entry: FormationCodeEntry, val key: AuthorizationPublicKey)

    private val lock = Any()
    private var outbound: (List<ByteArray>) -> Unit = {}
    private var deferred = ArrayDeque<ByteArray>()

    /** Creator: live code offers by codeSessionID. */
    private val offers = LinkedHashMap<String, FormationCodeOffer>()

    /** Invitee: the typed code waiting for its announce. */
    private var typed: Typed? = null

    /** Invitee: running code entries by codeSessionID. */
    private val entries = LinkedHashMap<String, Entry>()

    /** Invitee: the latest announce per nameplate, oldest first. */
    private val announces = ArrayDeque<Announce>()

    /** Where the core's outbound envelopes go (the carrier). */
    public fun connect(outbound: (List<ByteArray>) -> Unit): Unit = synchronized(lock) { this.outbound = outbound }

    private fun emit(envelopes: List<ByteArray>) {
        if (envelopes.isNotEmpty()) outbound(envelopes)
    }

    private fun sent(out: FormationOutput): FormationStatus {
        emit(out.outbound)
        return out.status
    }

    // Creator

    /**
     * Starts a formation for the intended roster (own label first). The
     * caller stores [key] under the returned FormationID before anything else.
     */
    public fun create(deliveryOrigin: String, ownLabel: String, otherLabels: List<String>, key: AuthorizationKey): FormationStatus =
        synchronized(lock) { engine.formationCreate(deliveryOrigin, ownLabel, otherLabels, public(key), clock()) }

    /** Q1 for one open slot, to be shown to that person's device. A live code for the slot ends (PC-13). */
    public fun pairingQr(formationId: String, slotId: String): String = synchronized(lock) {
        val qr = engine.formationPairingQr(formationId, slotId, clock())
        offers.values.removeAll { it.slotId() == slotId }
        qr
    }

    /** The creator scanned the invitee's Q2: the encrypted challenge goes out. */
    public fun scanResponse(formationId: String, qrText: String): FormationStatus =
        synchronized(lock) { sent(engine.formationScanResponse(formationId, qrText, clock())) }

    /** Once every slot is bound: starts finalization over the carrier. */
    public fun finalizeFormation(formationId: String): FormationStatus =
        synchronized(lock) { sent(engine.formationFinalize(formationId, clock())) }

    /**
     * A new code for one open slot (CP-PC-001). The announce goes out on the
     * carrier; show the code to the person who joins. A new code for the same
     * slot replaces the previous one.
     */
    public fun offerCode(formationId: String, slotId: String): CodeOffer = synchronized(lock) {
        val offer = try {
            engine.formationOfferCode(formationId, slotId, clock())
        } catch (e: CircleMlsException.NotPermitted) {
            if (e.message.orEmpty().contains("code pairing stopped for this slot")) throw CodePairingStoppedException()
            throw e
        }
        val announce = offer.announce()
        val info = codeMessageInfo(announce)
        offers.values.removeAll { it.slotId() == slotId }
        offers[info.codeSessionId] = offer
        emit(listOf(announce))
        CodeOffer(offer.code(), slotId, offer.expiresAt(), info.nameplate.orEmpty())
    }

    /** Both screens show the same sas: the encrypted challenge goes out, and pairing continues as after [scanResponse]. */
    public fun confirmCode(slotId: String): FormationStatus =
        synchronized(lock) { sent(engine.formationConfirmCode(takeOffer(slotId), clock())) }

    /** The sas differs: the run counts as failed. Returns the slot's failed runs. */
    public fun rejectCode(slotId: String): Int = synchronized(lock) { engine.formationRejectCode(takeOffer(slotId)).toInt() }

    /** The person explicitly continues code pairing after three failed runs. */
    public fun continueCodePairing(formationId: String, slotId: String): FormationStatus =
        synchronized(lock) { engine.formationContinueCodePairing(formationId, slotId) }

    private fun takeOffer(slotId: String): FormationCodeOffer {
        val session = offers.entries.firstOrNull { it.value.slotId() == slotId }?.key
            ?: throw CircleMlsException.NotPermitted("no code run for this slot")
        return offers.remove(session)!!
    }

    // Invitee

    /**
     * The person typed a code. Starts at once if its announce has arrived,
     * otherwise when it arrives ([CodeEvent.Started]). Returns whether C1 went
     * out. One entry at a time: an earlier typed code or run on this device ends.
     */
    public fun enterCode(code: String, key: AuthorizationKey): Boolean = synchronized(lock) {
        val nameplate = codeNameplate(code)
        cancelCodeEntry()
        typed = Typed(code, nameplate, public(key))
        val announce = announces.lastOrNull { it.nameplate == nameplate } ?: return false
        start(announce.message)
        true
    }

    /** The person gave up on the typed code: nothing more is sent for it. */
    public fun cancelCodeEntry(): Unit = synchronized(lock) {
        typed = null
        entries.clear()
    }

    private fun start(announce: ByteArray) {
        val pending = typed ?: return
        typed = null
        val entry = FormationCodeEntry(pending.code, announce)
        entries[codeMessageInfo(announce).codeSessionId] = Entry(entry, pending.key)
        emit(listOf(entry.c1()))
    }

    /** The invitee scanned Q1; show `responseQr` to the creator's device. */
    public fun scanInvitation(qrText: String, key: AuthorizationKey): InvitationScan =
        synchronized(lock) { engine.formationScanInvitation(qrText, public(key), clock()) }

    /** The person agreed to join after the verified challenge exchange. */
    public fun consent(formationId: String): FormationStatus =
        synchronized(lock) { sent(engine.formationConsent(formationId, clock())) }

    // Both

    public fun status(formationId: String): FormationStatus = engine.formationStatus(formationId)

    /**
     * The person cancels: a bound attempt stops with signed advisory stops to
     * the bound counterparts; before the own binding the stop is local.
     */
    public fun stop(formationId: String, reason: String): FormationStatus = synchronized(lock) {
        try {
            sent(engine.formationAbort(formationId, reason, false, clock()))
        } catch (_: CircleMlsException.NotPermitted) {
            engine.formationStop(formationId, reason)
        }
    }

    /** Erases a stopped attempt's formation keys and unfinished MLS state. */
    public fun discard(formationId: String): FormationStatus = synchronized(lock) { engine.formationDiscard(formationId) }

    /**
     * Re-presents the exact prepared envelopes the core still may send, for a
     * peer that just (re)connected. Live codes are announced again; an
     * invitee's C1 is sent again unchanged.
     */
    public fun retransmit(formationIds: List<String>): Unit = synchronized(lock) {
        val now = clock()
        for (id in formationIds) {
            try {
                emit(engine.formationRetransmit(id, now))
            } catch (_: CircleMlsException) {
                continue // nothing to send for this attempt any more
            }
        }
        emit(offers.values.filter { it.expiresAt() > now }.map { it.announce() })
        emit(entries.values.map { it.entry.c1() })
    }

    /** Hands one envelope or code message from the carrier to the core. */
    public fun receive(envelope: ByteArray): EnvelopeDisposition = synchronized(lock) {
        val info = try {
            codeMessageInfo(envelope)
        } catch (_: CircleMlsException) {
            null
        }
        if (info != null) return code(envelope, info)
        val disposition = admit(envelope)
        if (disposition == EnvelopeDisposition.Accepted) retryDeferred()
        disposition
    }

    public val deferredCount: Int get() = synchronized(lock) { deferred.size }

    private fun admit(envelope: ByteArray): EnvelopeDisposition = try {
        val out = engine.formationReceive(envelope, clock())
        emit(out.outbound)
        when (out.disposition) {
            TransferDisposition.ACCEPTED -> EnvelopeDisposition.Accepted
            TransferDisposition.DUPLICATE -> EnvelopeDisposition.Duplicate
            TransferDisposition.CONFLICT -> EnvelopeDisposition.Conflict
        }
    } catch (e: CircleMlsException) {
        val message = e.message.orEmpty()
        when {
            e is CircleMlsException.InvalidInput && message.contains("no local formation key") -> EnvelopeDisposition.NotForThisDevice
            e is CircleMlsException.NotPermitted && message.contains("(deferred)") -> {
                if (deferred.none { it.contentEquals(envelope) }) {
                    if (deferred.size == MAX_DEFERRED) deferred.removeFirst()
                    deferred += envelope
                }
                EnvelopeDisposition.Deferred
            }
            else -> EnvelopeDisposition.Rejected(e.toString())
        }
    }

    /** One code message. A message for no run on this device is `NotForThisDevice`, so a mesh forwards it like an envelope. */
    private fun code(message: ByteArray, info: CodeMessageInfo): EnvelopeDisposition {
        val session = info.codeSessionId
        try {
            when (info.kind) {
                CodeMessageKind.ANNOUNCE -> {
                    val nameplate = info.nameplate.orEmpty()
                    announces.removeAll { it.nameplate == nameplate }
                    if (announces.size == MAX_ANNOUNCES) announces.removeFirst()
                    announces += Announce(nameplate, message)
                    if (typed?.nameplate != nameplate) return EnvelopeDisposition.NotForThisDevice
                    start(message)
                    return EnvelopeDisposition.Code(CodeEvent.Started(nameplate))
                }
                CodeMessageKind.ONE -> {
                    val offer = offers[session] ?: return EnvelopeDisposition.NotForThisDevice
                    val c2 = offer.onC1(message, clock()) ?: return EnvelopeDisposition.Duplicate
                    emit(listOf(c2))
                    return EnvelopeDisposition.Code(CodeEvent.Answered(offer.slotId()))
                }
                CodeMessageKind.TWO -> {
                    val run = entries.remove(session) ?: return EnvelopeDisposition.NotForThisDevice
                    return when (val joined = engine.formationCodeJoin(run.entry, message, run.key, clock())) {
                        is CodeJoin.Joined -> {
                            emit(listOf(joined.c3))
                            EnvelopeDisposition.Code(CodeEvent.Joined(joined.status.formationId, joined.sas))
                        }
                        is CodeJoin.WrongCode -> EnvelopeDisposition.Code(CodeEvent.WrongCode(null, null))
                    }
                }
                CodeMessageKind.THREE -> {
                    val offer = offers[session] ?: return EnvelopeDisposition.NotForThisDevice
                    val slotId = offer.slotId()
                    return when (val check = engine.formationCodeCheck(offer, message, clock())) {
                        is CodeCheck.Verified -> EnvelopeDisposition.Code(CodeEvent.Verified(slotId, check.sas))
                        is CodeCheck.WrongCode -> {
                            offers.remove(session)
                            EnvelopeDisposition.Code(CodeEvent.WrongCode(slotId, check.failures.toInt()))
                        }
                    }
                }
            }
        } catch (e: CircleMlsException) {
            return EnvelopeDisposition.Rejected(e.toString())
        }
    }

    /** Offers held envelopes again until none makes progress. */
    private fun retryDeferred() {
        var progress = true
        while (progress && deferred.isNotEmpty()) {
            progress = false
            val held = deferred
            deferred = ArrayDeque()
            for (envelope in held) if (admit(envelope) == EnvelopeDisposition.Accepted) progress = true
        }
    }

    public companion object {
        /** Most envelopes held for a later attempt. */
        public const val MAX_DEFERRED: Int = 64

        /** Most announces remembered for a code not typed yet. */
        public const val MAX_ANNOUNCES: Int = 16

        private fun public(key: AuthorizationKey) = AuthorizationPublicKey(key.keyId.text, key.publicKey.toByteArray())
    }
}
