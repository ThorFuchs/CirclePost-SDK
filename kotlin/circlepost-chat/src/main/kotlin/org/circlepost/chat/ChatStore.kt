// What the chat app keeps itself, next to the engine database: its Circles
// and, per Circle, the messages it has shown. The engine hands out each
// received plaintext once (an event, until acknowledged), and the own echo
// carries no plaintext, so the app stores both here before it acknowledges.
// Counterpart of ChatArchive.swift and ChatStore.swift.
package org.circlepost.chat

import org.circlepost.mls.IntentState

/**
 * One Circle (or formation attempt) on this device, keyed by its FormationID
 * for its whole life. [circleId] is `null` until the core has pinned the
 * value the Provider assigned.
 */
public data class CircleRecord(
    val formationId: String,
    val circleId: String?,
    val memberId: String,
    val creator: Boolean,
    val deliveryOrigin: String,
    /** Display labels by MemberID, from the bound roster (initiator-attested). */
    val labels: Map<String, String>,
    val createdAt: ULong,
    val activated: Boolean = false,
    val stopped: String? = null,
    val closed: Boolean = false,
) {
    val ownLabel: String? get() = labels[memberId]

    /** The Circle's title: the other members' labels. */
    val title: String
        get() = labels.filterKeys { it != memberId }.values.sorted().joinToString(", ").ifEmpty { "Circle" }
}

/** One line of a chat. */
public data class ChatMessage(
    /** The intent reference for own messages, else the MessageID. */
    val id: String,
    val sequence: ULong?,
    val sender: String?,
    val own: Boolean,
    /** `null` for a record whose plaintext is not this demo's format. */
    val text: String?,
    val delivery: Delivery,
    val epoch: ULong?,
) {
    /**
     * The states of CP-MLS-001 §9 that belong to one message; an app must not
     * show one as another. An incomplete history belongs to the Circle:
     * [ChatState.historyIncomplete].
     */
    public enum class Delivery {
        /** Only on this device: no record was ever prepared for it. */
        NOT_SENT,

        /** Unresolved: a record was prepared, and whether the log has it is not known yet. */
        SENDING,

        /** Accepted: in the log. Says nothing about receipt or reading by others. */
        STORED,

        /** Proven not accepted; the text is still here, not sent again. */
        FAILED,
        ;

        internal companion object {
            fun of(state: IntentState): Delivery = when (state) {
                is IntentState.NotSent -> NOT_SENT
                is IntentState.Unresolved -> SENDING
                is IntentState.Accepted -> STORED
                is IntentState.NotAccepted -> FAILED
            }
        }
    }
}

/** One change to a Circle's messages. */
public sealed class ChatStoreChange {
    /** Appends [message], unless one with the same id or the same log sequence is already there. */
    public data class Append(val message: ChatMessage) : ChatStoreChange()

    /** Integrates the own echo of the message [intent]: sequence, epoch, delivery `STORED`. No effect if unknown. */
    public data class OwnEcho(val intent: String, val sequence: ULong, val epoch: ULong?) : ChatStoreChange()

    /** Sets the delivery state of the message [id]. No effect if unknown. */
    public data class SetDelivery(val id: String, val delivery: ChatMessage.Delivery) : ChatStoreChange()

    public companion object {
        /** The one definition of what a batch does; every store applies it. */
        public fun apply(changes: List<ChatStoreChange>, messages: List<ChatMessage>): List<ChatMessage> {
            val all = messages.toMutableList()
            for (change in changes) {
                when (change) {
                    is Append -> {
                        val new = change.message
                        if (all.none { it.id == new.id || (new.sequence != null && it.sequence == new.sequence) }) all += new
                    }
                    is OwnEcho -> {
                        val i = all.indexOfFirst { it.own && it.id == change.intent }
                        if (i >= 0) {
                            all[i] = all[i].copy(
                                sequence = change.sequence, epoch = change.epoch, delivery = ChatMessage.Delivery.STORED,
                            )
                        }
                    }
                    is SetDelivery -> {
                        val i = all.indexOfFirst { it.id == change.id }
                        if (i >= 0) all[i] = all[i].copy(delivery = change.delivery)
                    }
                }
            }
            return all
        }
    }
}

/**
 * Durable app storage of Circle records and messages. Messages keep their
 * insertion order. Implementations are thread-safe and block on storage.
 */
public interface ChatStore {
    public fun records(): List<CircleRecord>

    public fun record(formationId: String): CircleRecord? = records().firstOrNull { it.formationId == formationId }

    /** Inserts or replaces the record with this FormationID. */
    public fun save(record: CircleRecord)

    public fun remove(formationId: String)

    public fun messages(circleId: String): List<ChatMessage>

    /** Applies [changes] in order, atomically: all of them are durable when this returns, or none. */
    public fun apply(changes: List<ChatStoreChange>, circleId: String)

    public fun eraseMessages(circleId: String)
}
