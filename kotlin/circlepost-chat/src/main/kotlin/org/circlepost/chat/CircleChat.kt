// The chat of one active Circle: Pull and archive, send with the own echo as
// the only proof of storage, Leave. Every operation runs alone, so a Pull
// never interleaves with a send's prepare. Counterpart of
// Sources/CircleChatKit/CircleChat.swift.
package org.circlepost.chat

import java.util.UUID
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.circlepost.CircleMember
import org.circlepost.CircleSession
import org.circlepost.LeaveOutcome
import org.circlepost.SendOutcome
import org.circlepost.mls.EventKind
import org.circlepost.mls.IntentState
import org.circlepost.mls.Phase

/** What the last refresh found. */
public data class ChatState(
    val closed: Boolean,
    /** A sticky engine block (retention gap, policy): nothing more is read or sent. */
    val blocked: String?,
    /** An own record is still pending (unknown outcome); retried on refresh. */
    val pending: Boolean,
    /** Earliest UTC second the pending record may be sent again. */
    val retryAfter: ULong?,
    val leaving: Boolean,
    /**
     * Records are missing from this chat and cannot be read any more. Show it
     * also when the Circle is closed (CP-MLS-001 §9).
     */
    val historyIncomplete: Boolean,
)

/** Calls block on storage and MLS work: use a background dispatcher. */
public class CircleChat(
    public val member: CircleMember,
    public val store: ChatStore,
    private val clock: () -> ULong = { (System.currentTimeMillis() / 1000).toULong() },
) {
    private val mutex = Mutex()

    @Volatile
    private var retryAfter: ULong? = null

    public val circleId: String get() = member.circleId.text

    public fun messages(): List<ChatMessage> = store.messages(circleId)

    /** Resends a pending record when due, pulls to the head and archives every new event. */
    public suspend fun refresh(): ChatState = mutex.withLock {
        val session = member.session()
        archivingAfter(session) {
            resumeIfDue(session)
            session.pull()
        }
        state()
    }

    /**
     * Stores the text as not sent, then sends it; a record that lost the head
     * to another one is prepared again, at most [MAX_ATTEMPTS] times.
     */
    public suspend fun send(text: String) {
        val payload = ChatPayload.encode(text)
        mutex.withLock {
            val intent = UUID.randomUUID().toString()
            val message = ChatMessage(intent, null, member.memberId.text, true, text, ChatMessage.Delivery.NOT_SENT, null)
            store.apply(listOf(ChatStoreChange.Append(message)), circleId)
            deliver(payload, intent, member.session())
        }
    }

    /**
     * Sends an own message again for which no attempt succeeded
     * ([ChatMessage.Delivery.NOT_SENT], [ChatMessage.Delivery.FAILED]). It
     * stays the same message. Does nothing while an attempt may still succeed,
     * or after one has.
     */
    public suspend fun sendAgain(id: String): Unit = mutex.withLock {
        val session = member.session()
        archiveEvents(session)
        val message = messages().firstOrNull { it.id == id && it.own } ?: throw UnknownMessageException(id)
        when (message.delivery) {
            ChatMessage.Delivery.SENDING, ChatMessage.Delivery.STORED -> Unit
            ChatMessage.Delivery.NOT_SENT, ChatMessage.Delivery.FAILED ->
                deliver(ChatPayload.encode(checkNotNull(message.text)), id, session)
        }
    }

    private suspend fun deliver(payload: ByteArray, intent: String, session: CircleSession) =
        archivingAfter(session) {
            resumeIfDue(session, force = true)
            sendAttempts(payload, intent, session)
        }

    private suspend fun sendAttempts(payload: ByteArray, intent: String, session: CircleSession) {
        repeat(MAX_ATTEMPTS) {
            when (val outcome = session.send(payload, intent)) {
                is SendOutcome.Accepted -> {
                    retryAfter = null
                    return
                }
                is SendOutcome.NotAccepted -> archiveEvents(session)
                is SendOutcome.Pending -> {
                    retryAfter = outcome.retryAfter?.let { clock() + it }
                    return
                }
            }
        }
    }

    /** Leaves the Circle (CP-CL-001); the chat stays readable. */
    public suspend fun leave(): LeaveOutcome = mutex.withLock {
        val session = member.session()
        archivingAfter(session) { member.leave() }
    }

    public fun state(): ChatState {
        val status = member.engine.status(circleId)
        return ChatState(
            closed = status.phase == Phase.CLOSED, blocked = status.blocked, pending = status.pending != null,
            retryAfter = retryAfter, leaving = status.leaving, historyIncomplete = status.historyIncomplete,
        )
    }

    private suspend fun resumeIfDue(session: CircleSession, force: Boolean = false) {
        if (member.engine.status(circleId).pending == null) return
        val due = retryAfter
        if (!force && due != null && due > clock()) return
        val outcome = session.resumePending()
        retryAfter = (outcome as? SendOutcome.Pending)?.retryAfter?.let { clock() + it }
    }

    /**
     * Archives what [block] integrated, also when it failed or was cancelled.
     * An archive failure never replaces the failure of [block]; the engine
     * keeps unacknowledged events for the next time.
     */
    private suspend fun <T> archivingAfter(session: CircleSession, block: suspend () -> T): T {
        val result = try {
            block()
        } catch (e: Throwable) {
            try {
                archiveEvents(session)
            } catch (archive: Exception) {
                e.addSuppressed(archive)
            }
            throw e
        }
        archiveEvents(session)
        return result
    }

    /**
     * Archives the engine's events, acknowledges them, and brings the delivery
     * state of the own messages in line with the engine. Its durable state
     * decides, not the way a send ended: it is right after an error, a crash
     * and a later resolution as well.
     */
    private fun archiveEvents(session: CircleSession) {
        archiveNewEvents(session)
        val changes = messages().filter { it.own && it.delivery != ChatMessage.Delivery.STORED }.mapNotNull { message ->
            when (val state = session.intentState(message.id)) {
                is IntentState.Accepted -> ChatStoreChange.OwnEcho(message.id, state.sequence, message.epoch)
                else -> ChatMessage.Delivery.of(state).takeIf { it != message.delivery }
                    ?.let { ChatStoreChange.SetDelivery(message.id, it) }
            }
        }
        if (changes.isNotEmpty()) store.apply(changes, circleId)
    }

    private fun archiveNewEvents(session: CircleSession) {
        val events = session.events()
        val last = events.lastOrNull() ?: return
        val changes = events.mapNotNull { event ->
            when (event.kind) {
                EventKind.APPLICATION -> ChatStoreChange.Append(
                    ChatMessage(
                        id = event.messageId ?: "seq-${event.sequence}", sequence = event.sequence, sender = event.senderMemberId,
                        own = false, text = event.plaintext?.let(ChatPayload::decode), delivery = ChatMessage.Delivery.STORED,
                        epoch = event.epoch,
                    ),
                )
                EventKind.OWN_ECHO -> event.intentRef?.let { ChatStoreChange.OwnEcho(it, event.sequence, event.epoch) }
                EventKind.PEER_COMMIT, EventKind.ATTEMPT_NOT_ACCEPTED -> null // The engine keeps the outcome of the attempt.
            }
        }
        if (changes.isNotEmpty()) store.apply(changes, circleId)
        session.acknowledge(last.sequence)
    }

    public companion object {
        /** How often a message is prepared again after a head change. */
        public const val MAX_ATTEMPTS: Int = 3
    }
}
