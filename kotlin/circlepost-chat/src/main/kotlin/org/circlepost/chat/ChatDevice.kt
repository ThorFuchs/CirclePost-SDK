// Everything one chat device holds: the engine database, the formation hub,
// the chat store and the authorization keys, with the order of steps that
// keeps them consistent:
// - a formation's authorization key is stored under its FormationID right
//   after the core created or joined the attempt, before any provider request;
// - activation runs the core's provider requests; the record takes the
//   CircleID from the core's status;
// - only a locally activated (hence pinned) formation becomes a chat;
// - labels come from the bound roster the core verified.
// Counterpart of Sources/CircleChatKit/ChatDevice.swift.
package org.circlepost.chat

import kotlinx.coroutines.delay
import org.circlepost.AuthorizationKey
import org.circlepost.AuthorizationKeySlot
import org.circlepost.AuthorizationKeyStore
import org.circlepost.CircleId
import org.circlepost.CircleMember
import org.circlepost.CirclePostClient
import org.circlepost.FormationDeliveryDriver
import org.circlepost.FormationDeliveryRun
import org.circlepost.FormationId
import org.circlepost.MemberCredential
import org.circlepost.MemberId
import org.circlepost.NoAuthorizationKeyException
import org.circlepost.mls.CircleMls
import org.circlepost.mls.FormationRole
import org.circlepost.mls.FormationStage
import org.circlepost.mls.FormationStatus

/** Where an activation run stands. */
public sealed class ActivationProgress {
    /** Locally active: the Circle is a chat now. */
    public data object Activated : ActivationProgress()

    /**
     * Not yet: the core waits for something (readiness, other members'
     * confirmations) or schedules the next request at [notBefore].
     */
    public data class Waiting(val reason: String, val notBefore: ULong?) : ActivationProgress()

    /** Stopped or terminal; no chat will come from this attempt. */
    public data class Stopped(val reason: String) : ActivationProgress()
}

/** No record (or, for a chat, no activated record) for this FormationID. */
public class UnknownFormationException(formationId: String) : Exception("unknown formation $formationId")

/** The chat has no own message with this ID. */
public class UnknownMessageException(id: String) : Exception("unknown message $id")

/**
 * `makeClient` builds the client for a Circle's provider origin; the app
 * decides the transport. Calls block on storage and MLS work: use a
 * background dispatcher.
 *
 * `clock` also dates the formation, but the MLS engine checks the lifetime of
 * a KeyPackage against the clock of the computer. A `clock` that is far from
 * it can go on with existing Circles, not form a new one.
 */
public class ChatDevice(
    public val engine: CircleMls,
    public val store: ChatStore,
    public val keys: AuthorizationKeyStore,
    private val makeClient: (origin: String) -> CirclePostClient,
    private val clock: () -> ULong = { (System.currentTimeMillis() / 1000).toULong() },
) {
    public val hub: FormationHub = FormationHub(engine, clock)

    /** Guards the records (read, change, save), [chats] and [codeKey]. */
    private val lock = Any()
    private val chats = HashMap<String, CircleChat>()

    /** The key for a typed code, until its run reports [CodeEvent.Joined]. */
    private var codeKey: AuthorizationKey? = null

    public fun records(): List<CircleRecord> = store.records()

    /** FormationIDs whose envelopes may still move (not activated, not stopped). */
    public fun formingIds(): List<String> = records().filter { !it.activated && it.stopped == null }.map { it.formationId }

    // Formation

    /** The creator starts a Circle for the intended roster. */
    public fun createCircle(ownLabel: String, otherLabels: List<String>, deliveryOrigin: String): CircleRecord {
        val key = AuthorizationKey.generate()
        return adopt(hub.create(deliveryOrigin, ownLabel, otherLabels, key), key)
    }

    /** The invitee scanned Q1: returns the record and the Q2 text to show. */
    public fun scanInvitation(qrText: String): Pair<CircleRecord, String> {
        val key = AuthorizationKey.generate()
        val scan = hub.scanInvitation(qrText, key)
        return adopt(scan.status, key) to scan.responseQr
    }

    /**
     * The invitee typed a code (CP-PC-001). The run continues on the carrier;
     * once the hub reports [CodeEvent.Joined], call [codeJoined].
     */
    public fun enterCode(code: String): Boolean = synchronized(lock) {
        val key = AuthorizationKey.generate()
        // A malformed code throws here and changes nothing.
        val started = hub.enterCode(code, key)
        codeKey = key
        started
    }

    /** The person gave up on the typed code before [CodeEvent.Joined]. */
    public fun cancelCodeEntry(): Unit = synchronized(lock) {
        codeKey = null
        hub.cancelCodeEntry()
    }

    /** After [CodeEvent.Joined]: stores the key and the record, as after a scan. */
    public fun codeJoined(formationId: String): CircleRecord = synchronized(lock) {
        val key = codeKey ?: throw UnknownFormationException(formationId)
        val record = adopt(hub.status(formationId), key)
        codeKey = null
        record
    }

    private fun adopt(status: FormationStatus, key: AuthorizationKey): CircleRecord = synchronized(lock) {
        keys.save(key, FormationId.parse(status.formationId), AuthorizationKeySlot.ACTIVE)
        CircleRecord(
            formationId = status.formationId, circleId = status.circleId, memberId = status.memberId,
            creator = status.role == FormationRole.CREATOR, deliveryOrigin = status.deliveryOrigin.orEmpty(),
            labels = labels(status), createdAt = clock(),
        ).also(store::save)
    }

    /** The core's status, with the record's labels, origin and stop refreshed. */
    public fun status(formationId: String): FormationStatus = synchronized(lock) {
        val status = hub.status(formationId)
        val before = store.record(formationId) ?: return status
        val after = before.copy(
            labels = labels(status).ifEmpty { before.labels },
            deliveryOrigin = status.deliveryOrigin.orEmpty().ifEmpty { before.deliveryOrigin },
            // The core's pin is authoritative and never changes once set.
            circleId = status.circleId ?: before.circleId,
            stopped = status.stopped,
            activated = before.activated || status.stage == FormationStage.ACTIVATED,
        )
        if (after != before) store.save(after)
        status
    }

    /** Cancels an unfinished attempt. */
    public fun stop(formationId: String) {
        hub.stop(formationId, "cancelled by the person")
        status(formationId)
    }

    /**
     * Runs the core's provider requests once (CP-FP-001 §6), waiting at most
     * [maxWait] seconds for a scheduled request.
     */
    public suspend fun activate(formationId: String, maxWait: ULong = 10uL): ActivationProgress {
        // First the status: it completes the record, which has no origin yet
        // right after a scan.
        val current = status(formationId)
        val record = store.record(formationId) ?: throw UnknownFormationException(formationId)
        settled(current)?.let { return it }
        if (current.stage != FormationStage.READINESS_COMPLETE) return ActivationProgress.Waiting("readiness", null)
        val run = FormationDeliveryDriver(engine, makeClient(record.deliveryOrigin), credential(record), maxWait, clock = clock)
            .run(formationId)
        settled(status(formationId))?.let { return it }
        return when (run) {
            is FormationDeliveryRun.Deferred -> ActivationProgress.Waiting("scheduled", run.notBefore)
            is FormationDeliveryRun.Idle -> ActivationProgress.Waiting(run.reason, null)
        }
    }

    private fun settled(status: FormationStatus): ActivationProgress? = when {
        status.stage == FormationStage.ACTIVATED -> ActivationProgress.Activated
        else -> status.stopped?.let { ActivationProgress.Stopped(it) }
    }

    /**
     * Runs activation until the Circle is active or stopped: waits until each
     * scheduled request is due and asks every [poll] seconds while the core
     * waits for others. Cancel the coroutine to give up; a later run continues,
     * also after the core used up its attempts for one run or paused.
     */
    public suspend fun activateUntilSettled(
        formationId: String,
        poll: ULong = 3uL,
        sleep: suspend (ULong) -> Unit = { delay(it.toLong() * 1000) },
    ): ActivationProgress {
        val current = status(formationId)
        if (current.stage == FormationStage.READINESS_COMPLETE && current.stopped == null) {
            engine.formationDeliveryResume(formationId, clock())
        }
        while (true) {
            val progress = activate(formationId, maxWait = 15uL)
            if (progress !is ActivationProgress.Waiting) return progress
            val now = clock()
            val wait = progress.notBefore?.let { if (it > now) it - now else 0uL } ?: poll
            sleep(wait.coerceIn(1uL, 60uL))
        }
    }

    // Chat

    /** The chat of an activated Circle. */
    public fun chat(formationId: String): CircleChat = synchronized(lock) {
        chats.getOrPut(formationId) {
            val record = store.record(formationId)
            val circleId = record?.circleId
            if (record == null || !record.activated || circleId == null) throw UnknownFormationException(formationId)
            val member = CircleMember(
                engine, makeClient(record.deliveryOrigin), MemberId.parse(record.memberId), FormationId.parse(formationId),
                CircleId.parse(circleId), keys, clock,
            )
            CircleChat(member, store, clock)
        }
    }

    /** Marks a Circle closed in the list once its chat saw the closure. */
    public fun markClosed(formationId: String): Unit = synchronized(lock) {
        val record = store.record(formationId)
        if (record != null && !record.closed) store.save(record.copy(closed = true))
    }

    private fun credential(record: CircleRecord): MemberCredential {
        val formationId = FormationId.parse(record.formationId)
        val key = keys.load(formationId, AuthorizationKeySlot.ACTIVE) ?: throw NoAuthorizationKeyException(formationId)
        return MemberCredential(MemberId.parse(record.memberId), key)
    }

    private companion object {
        fun labels(status: FormationStatus): Map<String, String> {
            val labels = status.slots.mapNotNull { slot -> slot.memberId?.let { it to slot.displayLabel } }.toMap()
            val own = status.slots.firstOrNull { it.own }
            return if (own == null || status.memberId in labels) labels else labels + (status.memberId to own.displayLabel)
        }
    }
}
