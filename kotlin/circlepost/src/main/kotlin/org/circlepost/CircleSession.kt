// Core/Pull for one active Circle (CP-0001 §6, CP-AP-001 §9, CP-MLS-001).
// Every decision runs in the Rust core's session machine (SDK-D22 §3.2): it
// prepares, signs (through the Kotlin key), checks and integrates; Kotlin only
// moves the prepared requests over the client's transport. Pull is
// authoritative: the own record counts as sent only once its exact echo is
// integrated from the log. The session never retargets a prepared record and
// never resubmits it with different bytes, MessageID or atHead.
package org.circlepost

import kotlinx.coroutines.CancellationException
import org.circlepost.ffi.CoreHttpRequest
import org.circlepost.ffi.CoreHttpResult
import org.circlepost.ffi.CoreSession
import org.circlepost.ffi.CoreTransportFailure
import org.circlepost.ffi.SessionCommand
import org.circlepost.ffi.SessionCompletion
import org.circlepost.ffi.SessionException
import org.circlepost.ffi.SessionSendOutcome
import org.circlepost.ffi.SessionStep
import org.circlepost.mls.CircleEvent
import org.circlepost.mls.CircleMls
import org.circlepost.mls.IntentState
import org.circlepost.mls.Phase

/** Outcome of one send attempt of a prepared record. */
public sealed class SendOutcome {
    /** The provider stored the record at [sequence] and its own echo has been integrated from the log. */
    public data class Accepted(val messageId: String, val sequence: ULong) : SendOutcome()

    /**
     * Another record took the slot (`circlepost.head_changed`, resolved by Pull),
     * or the record's admission window ended without it being accepted
     * (CP-MLS-001 §9). The record is void; prepare a new one for the same intent if wanted.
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

    /**
     * Runs one command in the core. The core session holds no state between
     * commands (the engine is durable), so each command gets a fresh one.
     */
    private suspend fun run(command: SessionCommand, next: AuthorizationKey? = null): SessionCompletion {
        val signer = credential.signer
        val nextSigner = next?.let(::AuthorizationKeySigner)
        try {
            return CoreSession(engine, client.origin.text, circle, credential.memberId.text).use { session ->
                var step = session.start(command, signer, nextSigner, clock())
                while (step is SessionStep.Send) {
                    step = session.onResponse(step.id, exchange(step.request), signer, nextSigner, clock())
                }
                // Only an answer to a request not in flight is ignored; this
                // loop passes exactly one answer per request.
                (step as? SessionStep.Done ?: error("the core ignored the answer to its own request")).completion
            }
        } catch (e: SessionException) {
            throw translate(e)
        }
    }

    /** Sends one prepared request exactly once. */
    private suspend fun exchange(request: CoreHttpRequest): CoreHttpResult = try {
        CoreHttpResult.Response(client.transport.send(SignedRequest(request), request.limit).core)
    } catch (e: CancellationException) {
        throw e
    } catch (e: TransportException) {
        CoreHttpResult.Failure(
            when (e) {
                is TransportException.Network -> CoreTransportFailure.Network(e.reason)
                is TransportException.ResponseTooLarge -> CoreTransportFailure.ResponseTooLarge(e.limit.toULong())
                is TransportException.ResponseHeadersTooLarge -> CoreTransportFailure.ResponseHeadersTooLarge
                is TransportException.InvalidRequest -> CoreTransportFailure.InvalidRequest(e.target)
            },
        )
    } catch (e: Exception) {
        CoreHttpResult.Failure(CoreTransportFailure.Network(e.toString()))
    }

    private fun unexpected(command: String, completion: SessionCompletion) =
        CirclePostException.InconsistentResponse("the core answered $command with $completion")

    // Pull

    /**
     * Fetches every entry after the local cursor up to the head observed by
     * the provider and hands them to the engine strictly in order. A closed
     * log closes the engine at the final head; `circlepost.cursor_expired` with a
     * floor beyond the next sequence is a retention gap and blocks the engine
     * at its durable cursor (CP-MLS-001: no skip).
     */
    public suspend fun pull(): PullResult {
        val c = run(SessionCommand.Pull)
        if (c !is SessionCompletion.Pulled) throw unexpected("Pull", c)
        return PullResult(c.integrated.toInt(), c.cursor, c.headAtRead, c.blocked, c.closedAt?.toLong())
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
        sent(run(SessionCommand.Send(plaintext, intentRef)))

    /**
     * Pulls to the head, prepares an empty-proposal self-update Commit and
     * sends it once. The new epoch applies when its own echo is integrated.
     */
    public suspend fun selfUpdate(): SendOutcome = sent(run(SessionCommand.SelfUpdate))

    /**
     * Sends the unresolved prepared record again, exactly as prepared (same
     * MessageID, atHead and bytes; a fresh HTTP proof). `null` when there is
     * nothing to send: no record is unresolved, or a cancelled one may not be
     * sent yet.
     */
    public suspend fun resumePending(): SendOutcome? {
        val c = run(SessionCommand.ResumePending)
        return if (c is SessionCompletion.NothingPending) null else sent(c)
    }

    private fun sent(c: SessionCompletion): SendOutcome {
        if (c !is SessionCompletion.Sent) throw unexpected("a send", c)
        return when (val o = c.outcome) {
            is SessionSendOutcome.Accepted -> SendOutcome.Accepted(o.messageId, o.sequence)
            is SessionSendOutcome.NotAccepted -> SendOutcome.NotAccepted(o.messageId)
            is SessionSendOutcome.Pending -> SendOutcome.Pending(o.messageId, o.reason, o.retryAfter)
        }
    }

    /**
     * What became of the record sent with [intentRef], from durable state. Ask
     * this after [send] threw: an error can come before the record was
     * prepared (not sent) or after it (unresolved). An app must not show one
     * state as another (CP-MLS-001 §9); an incomplete history is
     * `EngineStatus.historyIncomplete`.
     */
    public fun intentState(intentRef: String): IntentState = engine.intentState(circle, intentRef)

    // Leave and closure (CP-CL-001)

    /**
     * Leaves the Circle, closing it for every Member. The leave intent is made
     * durable first, so sends and rotation stay suspended across a crash; an
     * unknown outcome is resolved by calling [leave] again, which returns the
     * provider's original receipt. The session drains to the head first: once
     * departed, this Member can only replay its receipt. Records stored after
     * that read but before the Leave (`receipt.finalHead` beyond the cursor)
     * can no longer be read; erase such a Circle with `erase(abandon = true)`.
     */
    public suspend fun leave(): LeaveOutcome = when (val c = run(SessionCommand.Leave)) {
        is SessionCompletion.Left -> LeaveOutcome.Left(
            LeaveReceipt(
                circleId, credential.memberId, c.closedAt.toLong(), c.finalHead, c.departedAt.toLong(), c.receiptExpiresAt.toLong(),
            ),
        )
        is SessionCompletion.LeavePending -> LeaveOutcome.Pending(c.reason, c.retryAfter)
        else -> throw unexpected("Leave", c)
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
        val c = run(SessionCommand.RotateKey(newKey.publicKey.toByteArray()), newKey)
        if (c !is SessionCompletion.Rotated || c.newKeyId != newKey.keyId.text) throw unexpected("a rotation", c)
        return MemberCredential(credential.memberId, newKey)
    }

    /** The core's errors as this module names them. */
    private fun translate(e: SessionException): Exception = when (e) {
        is SessionException.PendingRecord -> CircleSessionException.PendingRecord(e.messageId)
        is SessionException.Refused -> CircleSessionException.Refused(e.httpStatus.toInt(), e.code)
        is SessionException.Blocked -> CircleSessionException.Blocked(e.reason)
        is SessionException.Closed -> CircleSessionException.Closed(e.finalHead)
        is SessionException.Leaving -> CircleSessionException.Leaving()
        is SessionException.RotationExpired -> CircleSessionException.RotationExpired(e.newKeyId)
        is SessionException.CirclePost -> CirclePostException.from(e.error)
        is SessionException.Busy, is SessionException.MissingNewKey, is SessionException.Engine, is SessionException.InvalidInput -> e
    }
}
