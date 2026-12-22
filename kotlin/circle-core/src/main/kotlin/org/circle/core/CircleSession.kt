// Core/Pull for one active Circle (CP-0001 §6, CP-AP-001 §9, CP-MLS-001):
// the circlepost-mls core prepares and integrates records, CirclePostClient moves them.
// Pull is authoritative: the own record counts as sent only once its exact
// echo is integrated from the log. The session never retargets a prepared
// record and never resubmits it with different bytes, MessageID or atHead.
package org.circle.core

import org.circle.mls.CircleEvent
import org.circle.mls.CircleMls
import org.circle.mls.LogEntry
import org.circle.mls.Phase
import org.circle.mls.PreparedRecord
import org.circle.mls.ReceiveOutcome
import org.circle.sdk.AuthorizationKey
import org.circle.sdk.AuthorizationKeyRotationStatus
import org.circle.sdk.CirclePostClient
import org.circle.sdk.CirclePostException
import org.circle.sdk.CircleId
import org.circle.sdk.CircleState
import org.circle.sdk.LeaveReceipt
import org.circle.sdk.MemberCredential
import org.circle.sdk.MessageId
import org.circle.sdk.MessagePage
import org.circle.sdk.Octets

/** Outcome of one send attempt of a prepared record. */
public sealed class SendOutcome {
    /** The provider stored the record at [sequence] and its own echo has been integrated from the log. */
    public data class Accepted(val messageId: String, val sequence: ULong) : SendOutcome()

    /**
     * Another record took the slot (`circlepost.head_changed`, resolved by Pull).
     * The record is void; prepare a new one for the same intent if wanted.
     */
    public data class NotAccepted(val messageId: String) : SendOutcome()

    /**
     * The outcome is unknown (transport, 503, 429). The record stays pending;
     * [CircleSession.resumePending] sends exactly the same request again.
     */
    public data class Pending(val messageId: String, val reason: String, val retryAfter: ULong?) : SendOutcome()
}

/** Result of one Pull to the head observed by the provider. */
public data class PullResult(
    /** Entries integrated by this Pull. */
    val integrated: Int,
    /** The local cursor afterwards. */
    val cursor: ULong,
    /** The provider's head at the last read. */
    val headAtRead: ULong,
    /** Set when processing stopped at a sticky block (CP-MLS-001 §5), a retention gap included. */
    val blocked: String?,
    /** Set once the log reported closure (CP-CL-001); the head is then the final head. */
    val closedAt: Long? = null,
)

/** Outcome of a Leave attempt (CP-CL-001). */
public sealed class LeaveOutcome {
    /** The provider closed the Circle (or replayed the original receipt). The engine is closed at `finalHead`. */
    public data class Left(val receipt: LeaveReceipt) : LeaveOutcome()

    /**
     * The outcome is unknown. The leave intent stays durable and sends stay
     * suspended; call [CircleSession.leave] again (same key, fresh proof)
     * with bounded backoff. No denial proves the departure (CP-CL-001 §5).
     */
    public data class Pending(val reason: String, val retryAfter: ULong?) : LeaveOutcome()
}

public sealed class CircleSessionException(message: String) : Exception(message) {
    /** The provider has not yet assigned a CircleID to this formation (no validated status). */
    public class CircleIdNotAssigned(public val formationId: String) : CircleSessionException("no CircleID for formation $formationId")

    /** A pending record exists; resolve it first ([CircleSession.resumePending] or Pull). */
    public class PendingRecord(public val messageId: String) : CircleSessionException("pending record $messageId")

    /** The provider answered a send with a problem that is not a retryable or head-change outcome. */
    public class Refused(public val httpStatus: Int, public val code: String) : CircleSessionException("$httpStatus $code")

    /** The engine is blocked; no further records are processed or sent. */
    public class Blocked(public val reason: String) : CircleSessionException("blocked: $reason")

    /** The Circle is closed (CP-CL-001): no record can be stored any more. */
    public class Closed(public val finalHead: ULong?) : CircleSessionException("closed at $finalHead")

    /** A leave intent is durable: sends and key rotation stay suspended. */
    public class Leaving : CircleSessionException("leaving")

    /**
     * The pending rotation to this key expired before confirmation
     * (CP-KL-001, 3600 s). The old key stays active; the retained key is
     * spent and must not be used again: rotate to a fresh key.
     */
    public class RotationExpired(public val newKeyId: String) : CircleSessionException("rotation to $newKeyId expired")
}

/**
 * One member's Core/Pull session for one Circle. The engine calls block on
 * SQLite and MLS work: call these functions from a background dispatcher.
 *
 * [circleId] is the Provider-assigned CircleID the core has pinned for this
 * membership (CP-FP-001 §6.4), never the FormationID; the core refuses
 * every ordinary operation for an unpinned or not yet activated membership.
 * Use [forFormation] to open the session from a formation.
 */
public class CircleSession(
    public val engine: CircleMls,
    public val client: CirclePostClient,
    public val credential: MemberCredential,
    public val circleId: CircleId,
    private val clock: () -> ULong = { (System.currentTimeMillis() / 1000).toULong() },
) {
    public companion object {
        /**
         * The session for the Circle that [formationId] formed, addressed by
         * the CircleID the core pinned from the provider's first validated
         * status. Throws [CircleSessionException.CircleIdNotAssigned] while
         * no CircleID is pinned (before provisioning).
         */
        public fun forFormation(
            engine: CircleMls,
            client: CirclePostClient,
            credential: MemberCredential,
            formationId: String,
            clock: () -> ULong = { (System.currentTimeMillis() / 1000).toULong() },
        ): CircleSession {
            val circle = engine.formationStatus(formationId).circleId ?: throw CircleSessionException.CircleIdNotAssigned(formationId)
            return CircleSession(engine, client, credential, CircleId.parse(circle), clock)
        }
    }

    private val circle: String get() = circleId.text

    /** The same session with another authorization credential (after a key rotation). */
    public fun with(credential: MemberCredential): CircleSession = CircleSession(engine, client, credential, circleId, clock)

    // Pull

    /**
     * Fetches every entry after the local cursor up to the head observed by
     * the provider and hands them to the engine strictly in order. A closed
     * log closes the engine at the final head; `circlepost.cursor_expired` with a
     * floor beyond the next sequence is a retention gap and blocks the engine
     * at its durable cursor (CP-MLS-001: no skip).
     */
    public suspend fun pull(): PullResult {
        var integrated = 0
        var headAtRead = 0uL
        var closedAt: Long? = null
        while (true) {
            val status = engine.status(circle)
            status.blocked?.let { return PullResult(integrated, status.cursor, headAtRead, it, closedAt) }
            // A drained closed Circle has nothing left to read; after the own
            // Leave the provider no longer serves this Member at all.
            val finalHead = status.finalHead
            if (status.phase == Phase.CLOSED && finalHead != null && status.cursor == finalHead) {
                return PullResult(integrated, status.cursor, maxOf(headAtRead, finalHead), null, closedAt)
            }
            val page: MessagePage = try {
                client.fetch(circleId, status.cursor, credential = credential)
            } catch (e: CirclePostException.ProblemResponse) {
                val floor = e.problem.retentionFloor
                if (e.problem.code != "circlepost.cursor_expired" || floor == null || floor <= status.cursor + 1uL) throw e
                engine.markGap(circle, floor)
                continue
            }
            headAtRead = page.headAtRead
            if (page.stateAtRead == CircleState.CLOSED) {
                closedAt = page.closedAt
                // Idempotent for the same final head; a different one is a
                // provider contradiction and surfaces as an engine error.
                engine.markClosed(circle, page.headAtRead)
            }
            for (message in page.messages) {
                val entry = LogEntry(message.sequence, message.senderMemberId.text, message.messageId.text, message.payload.toByteArray())
                val outcome = engine.receive(circle, entry)
                if (outcome is ReceiveOutcome.Blocked) {
                    val cursor = engine.status(circle).cursor
                    return PullResult(integrated, cursor, headAtRead, "${outcome.reason}: ${outcome.detail}", closedAt)
                }
                integrated++
            }
            if (!page.hasMore || page.messages.isEmpty()) {
                return PullResult(integrated, engine.status(circle).cursor, headAtRead, null, closedAt)
            }
        }
    }

    /** The engine's unacknowledged app events in log order. */
    public fun events(): List<CircleEvent> = engine.events(circle)

    /** Confirms that the app has durably integrated every event through [sequence]. */
    public fun acknowledge(sequence: ULong) {
        engine.acknowledgeEvents(circle, sequence)
    }

    // Send

    /** Pulls to the head, prepares one application record at that head and sends it once. */
    public suspend fun send(plaintext: ByteArray, intentRef: String? = null): SendOutcome =
        prepareAndSend { atHead, messageId -> engine.prepareApplication(circle, atHead, messageId, plaintext, intentRef) }

    /**
     * Pulls to the head, prepares an empty-proposal self-update Commit and
     * sends it once. The new epoch applies when its own echo is integrated.
     */
    public suspend fun selfUpdate(): SendOutcome =
        prepareAndSend { atHead, messageId -> engine.prepareSelfUpdate(circle, atHead, messageId) }

    /**
     * Sends the unresolved prepared record again, exactly as prepared (same
     * MessageID, atHead and bytes; a fresh HTTP proof). `null` when no record
     * is pending.
     */
    public suspend fun resumePending(): SendOutcome? {
        val record = engine.pendingRecord(circle) ?: return null
        if (record.cancelled) return null
        return transmit(record)
    }

    private suspend fun prepareAndSend(prepare: (ULong, String) -> PreparedRecord): SendOutcome {
        val status = engine.status(circle)
        if (status.leaving) throw CircleSessionException.Leaving()
        status.pending?.let { throw CircleSessionException.PendingRecord(it.messageId) }
        val pulled = pull()
        pulled.blocked?.let { throw CircleSessionException.Blocked(it) }
        val afterPull = engine.status(circle)
        if (afterPull.phase == Phase.CLOSED) throw CircleSessionException.Closed(afterPull.finalHead)
        val messageId = MessageId(clock().toLong())
        return transmit(prepare(pulled.cursor, messageId.text))
    }

    private suspend fun pullOrThrow() {
        pull().blocked?.let { throw CircleSessionException.Blocked(it) }
    }

    private suspend fun transmit(record: PreparedRecord): SendOutcome {
        val messageId = MessageId.parse(record.messageId)
        val sequence: ULong
        try {
            val result = client.append(circleId, record.atHead, messageId, Octets(record.bytes), credential)
            engine.recordReceipt(circle, record.messageId, result.receipt.sequence, result.receipt.payloadSha256.toByteArray())
            sequence = result.receipt.sequence
        } catch (e: CirclePostException.ProblemResponse) {
            val p = e.problem
            return when {
                p.status == 409 && p.code == "circlepost.head_changed" -> {
                    // The slot is taken. Pull integrates the winner, which
                    // resolves the own record as not accepted.
                    pullOrThrow()
                    if (engine.pendingRecord(circle)?.messageId == record.messageId) {
                        SendOutcome.Pending(record.messageId, "head changed; awaiting the log", null)
                    } else {
                        SendOutcome.NotAccepted(record.messageId)
                    }
                }
                p.status == 503 || (p.status == 429 && p.code == "circlepost.rate_limited") ->
                    SendOutcome.Pending(record.messageId, p.code, e.retryAfterSeconds)
                p.status == 410 && p.code == "circlepost.circle_closed" -> {
                    // Closed before this record was stored: Pull drains to the
                    // final head; the record can never be accepted.
                    pullOrThrow()
                    throw CircleSessionException.Closed(engine.status(circle).finalHead)
                }
                else -> throw CircleSessionException.Refused(p.status, p.code)
            }
        } catch (e: CirclePostException) {
            if (!e.outcomeUnknown) throw e
            return SendOutcome.Pending(record.messageId, e.toString(), null)
        }
        // Stored. Only the integrated own echo makes it final.
        pullOrThrow()
        if (engine.pendingRecord(circle) != null) {
            return SendOutcome.Pending(record.messageId, "own echo not yet integrated", null)
        }
        return SendOutcome.Accepted(record.messageId, sequence)
    }

    // Leave and closure (CP-CL-001)

    /**
     * Leaves the Circle, closing it for every Member. The leave intent is made
     * durable first, so sends and rotation stay suspended across a crash; an
     * unknown outcome is resolved by calling [leave] again, which returns the
     * provider's original receipt. The session drains to the head first:
     * once departed, this Member can only replay its receipt.
     */
    public suspend fun leave(): LeaveOutcome {
        engine.beginLeave(circle)
        if (engine.status(circle).blocked == null) {
            try {
                pull()
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (_: Exception) {
                // Best effort: the Leave itself decides the final head.
            }
        }
        val receipt = try {
            client.leave(circleId, credential)
        } catch (e: CirclePostException.ProblemResponse) {
            if (e.problem.status == 503 || e.problem.code == "circlepost.rate_limited") {
                return LeaveOutcome.Pending(e.problem.code, e.retryAfterSeconds)
            }
            throw e
        } catch (e: CirclePostException) {
            if (!e.outcomeUnknown) throw e
            return LeaveOutcome.Pending(e.toString(), null)
        }
        engine.markClosed(circle, receipt.finalHead)
        return LeaveOutcome.Left(receipt)
    }

    /**
     * Erases the live MLS state once the closed Circle is drained, or, with
     * [abandon], at any point (retention gap, blocked Circle). Unacknowledged
     * app events are kept.
     */
    public fun erase(abandon: Boolean = false) {
        engine.erase(circle, abandon)
    }

    // Authorization key rotation (CP-KL-001)

    /**
     * Rotates this Member's authorization key in two phases. [retain] must
     * durably and securely store [newKey] before Phase 1 is sent; after a
     * crash or unknown outcome call again with the retained key (an exact
     * pending retry). Returns the credential to use from now on; the old key
     * is refused by the provider once confirmed.
     */
    public suspend fun rotateAuthorizationKey(
        newKey: AuthorizationKey = AuthorizationKey.generate(),
        retain: (AuthorizationKey) -> Unit,
    ): MemberCredential {
        val status = engine.status(circle)
        if (status.leaving) throw CircleSessionException.Leaving()
        if (status.phase == Phase.CLOSED) throw CircleSessionException.Closed(status.finalHead)
        retain(newKey)
        val body = Octets.utf8("""{"algorithm":"ed25519","publicKey":"${newKey.publicKeyBase64Url}"}""")
        val next = MemberCredential(credential.memberId, newKey)
        try {
            val pending = client.registerKeyRotation(circleId, newKey.keyId, body, credential)
            if (pending.oldKeyId != credential.key.keyId) throw CirclePostException.InconsistentResponse("rotation of another key")
        } catch (e: CirclePostException.ProblemResponse) {
            // An earlier attempt may already have confirmed: the old key is
            // then retired, and confirming with the new key replays the
            // confirmed status (CP-KL-001 confirmed retry). A conflict for a
            // retained key means it is already known to the provider: the
            // confirmation tells whether it is confirmed or expired.
            val code = e.problem.code
            if (code != "circlepost.authorization_key_inactive" && code != "circlepost.authorization_key_rotation_conflict") throw e
        }
        val confirmed = try {
            client.confirmKeyRotation(circleId, next)
        } catch (e: CirclePostException.ProblemResponse) {
            if (e.problem.code == "circlepost.authorization_key_rotation_expired") {
                throw CircleSessionException.RotationExpired(newKey.keyId.text)
            }
            throw e
        }
        if (confirmed.state != AuthorizationKeyRotationStatus.State.CONFIRMED) {
            throw CirclePostException.InconsistentResponse("rotation not confirmed: ${confirmed.state}")
        }
        return next
    }
}
