package org.circlepost

import kotlinx.coroutines.CancellationException
import org.circlepost.ffi.CirclePostFailure
import org.circlepost.ffi.CoreCall
import org.circlepost.ffi.CoreClient
import org.circlepost.ffi.CoreClientException
import org.circlepost.ffi.CoreHttpResult
import org.circlepost.ffi.CoreReply
import org.circlepost.ffi.CoreTransportFailure

/**
 * Errors surfaced by [CirclePostClient]. Only [ProblemResponse] is a trusted CirclePost answer;
 * every other case is untrusted and, for a mutating operation, leaves the
 * provider-side outcome unknown (stop and reconcile, CP-0001 G.4).
 */
public sealed class CirclePostException(message: String, cause: Throwable? = null) : Exception(message, cause) {
    /** A conforming CirclePost Problem Details response from the pinned origin. */
    public class ProblemResponse(public val problem: Problem, public val retryAfterSeconds: ULong?) :
        CirclePostException("${problem.status} ${problem.code}")

    /**
     * The response does not satisfy the CirclePost wire contract (intermediary,
     * redirect, cache artifact, unknown status/code or invalid body).
     */
    public class UntrustedResponse(public val reason: String) : CirclePostException(reason)

    /** The request could not complete; no response was interpreted. */
    public class Transport(public val error: TransportException) : CirclePostException(error.message ?: "transport", error)

    /** A success response contradicts the request it answers. */
    public class InconsistentResponse(public val reason: String) : CirclePostException(reason)

    /** The request violates a CirclePost client-side bound and was not sent. */
    public class InvalidRequest(public val reason: String) : CirclePostException(reason)

    /**
     * A formation response carries a CircleID different from the one pinned
     * for this formation: a sticky safety conflict, handled like
     * `409 circlepost.circle_conflict` (CP-FP-001 §6.4).
     */
    public class CircleIdConflict(public val pinned: String, public val received: String) :
        CirclePostException("CircleID conflict: pinned $pinned, received $received")

    /** Whether the provider may or may not have applied a mutating request. */
    public val outcomeUnknown: Boolean
        get() = when (this) {
            is ProblemResponse, is InvalidRequest, is CircleIdConflict -> false
            is UntrustedResponse, is Transport, is InconsistentResponse -> true
        }

    internal companion object {
        /** The core's failure, case by case. */
        fun from(failure: CirclePostFailure): CirclePostException = when (failure) {
            is CirclePostFailure.Problem -> ProblemResponse(Problem(failure.problem), failure.retryAfterSeconds)
            is CirclePostFailure.UntrustedResponse -> UntrustedResponse(failure.reason)
            is CirclePostFailure.Transport -> Transport(
                when (val f = failure.failure) {
                    is CoreTransportFailure.Network -> TransportException.Network(f.message)
                    is CoreTransportFailure.ResponseTooLarge ->
                        TransportException.ResponseTooLarge(f.limit.coerceAtMost(Int.MAX_VALUE.toULong()).toInt())
                    is CoreTransportFailure.ResponseHeadersTooLarge -> TransportException.ResponseHeadersTooLarge()
                    is CoreTransportFailure.InvalidRequest -> TransportException.InvalidRequest(f.message)
                },
            )
            is CirclePostFailure.InconsistentResponse -> InconsistentResponse(failure.reason)
            is CirclePostFailure.InvalidRequest -> InvalidRequest(failure.reason)
            is CirclePostFailure.CircleIdConflict -> CircleIdConflict(failure.pinned, failure.received)
        }

        fun from(error: CoreClientException): CirclePostException = when (error) {
            is CoreClientException.CirclePost -> from(error.error)
            is CoreClientException.InvalidInput -> InvalidRequest(error.detail)
        }
    }
}

/**
 * Result of an Append: the provider's receipt and whether this request
 * created the message (201) or replayed an earlier identical Append (200).
 */
public data class AppendResult(val receipt: AppendReceipt, val created: Boolean)

/**
 * Result of an operation returning [CircleStatus], with its HTTP status
 * (provision: 201 created / 200 replay; activation: 202 still pending / 200).
 */
public data class CircleStatusResult(val status: CircleStatus, val httpStatus: Int)

/**
 * Typed CirclePost V1 client for one pinned provider origin, over the Rust
 * core (SDK-D22 §3.2).
 *
 * The core prepares each call: the exact request, signed with a fresh nonce
 * through the member's [AuthorizationKey] (the key stays in Kotlin), and the
 * checks its answer must pass. This client sends the request once over its
 * transport and returns what the core validated. It never retries: after
 * [CirclePostException.outcomeUnknown] the caller retries explicitly, and an
 * Append retry MUST reuse the same MessageID, payload and atHead (CP-AP-001
 * §9). A `Retry-After` hint is surfaced on [CirclePostException.ProblemResponse]
 * for the caller's backoff policy.
 */
public class CirclePostClient(
    public val origin: DeliveryOrigin,
    internal val transport: CirclePostTransport = OkHttpTransport(),
    private val clock: () -> Long = { System.currentTimeMillis() / 1000 },
) {
    private val core = CoreClient(origin.text)

    /** Prepares a call in the core, sends it once and returns the core's reply. */
    private suspend fun run(prepare: CoreClient.(now: ULong) -> CoreCall): CoreReply {
        val call = try {
            core.prepare(clock().coerceAtLeast(0).toULong())
        } catch (e: CoreClientException) {
            throw CirclePostException.from(e)
        }
        return call.use {
            val prepared = call.request()
            val response = try {
                transport.send(SignedRequest(prepared, call.signatureBase()), prepared.limit)
            } catch (e: TransportException) {
                throw CirclePostException.Transport(e)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                throw CirclePostException.Transport(TransportException.Network(e.toString()))
            }
            try {
                call.complete(CoreHttpResult.Response(response.core))
            } catch (e: CoreClientException) {
                throw CirclePostException.from(e)
            }
        }
    }

    private inline fun <reified T : CoreReply> CoreReply.expect(): T =
        this as? T ?: throw CirclePostException.InconsistentResponse("the core answered with ${this::class.simpleName}")

    private fun CoreReply.circleStatus(): CircleStatusResult =
        expect<CoreReply.CircleStatus>().let { CircleStatusResult(CircleStatus(it.status), it.httpStatus.toInt()) }

    /** Public discovery. Fails unless the provider is compatible with this SDK's edition (CP-0001 G.3). */
    public suspend fun capabilities(): Capabilities =
        Capabilities(run { now -> capabilities(now) }.expect<CoreReply.Capabilities>().capabilities)

    /**
     * `PUT /v1/formations/{formationID}` with the exact nine-field JCS [body]
     * (CP-FP-001 §6.1; no CircleID). The answer carries the Provider-assigned
     * CircleID. With [pinnedCircleId] (once the caller has pinned one for this
     * formation) a different CircleID is [CirclePostException.CircleIdConflict];
     * without it the caller compares. [admissionToken]: CP-CA-001.
     */
    public suspend fun provisionCircle(
        formationId: FormationId,
        body: Octets,
        credential: MemberCredential,
        admissionToken: String? = null,
        pinnedCircleId: CircleId? = null,
    ): CircleStatusResult = run { now ->
        provisionCircle(
            formationId.text, body.toByteArray(), credential.memberId.text, credential.signer, pinnedCircleId?.text, admissionToken, now,
        )
    }.circleStatus()

    /** `POST /v1/formations/{formationID}/activation`; 202 while pending, 200 once active or replayed. */
    public suspend fun confirmActivation(
        formationId: FormationId,
        body: Octets,
        credential: MemberCredential,
        admissionToken: String? = null,
        pinnedCircleId: CircleId? = null,
    ): CircleStatusResult = run { now ->
        confirmActivation(
            formationId.text, body.toByteArray(), credential.memberId.text, credential.signer, pinnedCircleId?.text, admissionToken, now,
        )
    }.circleStatus()

    /** `POST /v1/formations/{formationID}/formation-abort`. */
    public suspend fun abortFormation(
        formationId: FormationId,
        body: Octets,
        credential: MemberCredential,
        pinnedCircleId: CircleId? = null,
    ): CircleStatusResult = run { now ->
        abortFormation(formationId.text, body.toByteArray(), credential.memberId.text, credential.signer, pinnedCircleId?.text, now)
    }.circleStatus()

    /**
     * `POST /v1/admission/tokens` (CP-CA-001 §4): [body] is the canonical
     * issuance request. The caller checks the answer against its request.
     */
    public suspend fun issueAdmissionTokens(body: Octets): AdmissionTokenResponse =
        run { now -> issueAdmissionTokens(body.toByteArray(), now) }.expect<CoreReply.AdmissionTokens>()
            .let { AdmissionTokenResponse(Octets(it.tokenKeyId), it.blindSignatures.map(::Octets)) }

    /** Reads the log head. With [pinnedOffer], the head's retention must equal the pinned R (CP-0001 G.3). */
    public suspend fun head(circleId: CircleId, credential: MemberCredential, pinnedOffer: PinnedOffer? = null): LogHead =
        LogHead(
            run { now -> head(circleId.text, credential.memberId.text, credential.signer, pinnedOffer?.core, now) }
                .expect<CoreReply.Head>().head,
        )

    /** Conditional Append of one opaque record after [atHead]. */
    public suspend fun append(
        circleId: CircleId,
        atHead: ULong,
        messageId: MessageId,
        payload: Octets,
        credential: MemberCredential,
    ): AppendResult = run { now ->
        append(circleId.text, atHead, messageId.text, payload.toByteArray(), credential.memberId.text, credential.signer, now)
    }.expect<CoreReply.Appended>().let { AppendResult(AppendReceipt(it.receipt), it.created) }

    /**
     * Non-destructive Fetch after [after]. The page is checked against the
     * request (CP-0001 §6.2, G.2); a cursor behind the floor surfaces as
     * [CirclePostException.ProblemResponse] with `circlepost.cursor_expired`.
     */
    public suspend fun fetch(circleId: CircleId, after: ULong, limit: ULong? = null, credential: MemberCredential): MessagePage =
        MessagePage(
            run { now -> fetch(circleId.text, after, limit, credential.memberId.text, credential.signer, now) }
                .expect<CoreReply.Page>().page,
        )

    /** Leaves the Circle, closing it for all Members (CP-CL-001). */
    public suspend fun leave(circleId: CircleId, credential: MemberCredential): LeaveReceipt =
        LeaveReceipt(
            run { now -> leave(circleId.text, credential.memberId.text, credential.signer, now) }.expect<CoreReply.Left>().receipt,
        )

    /** Registers optional Push. Returns `true` when created (201), `false` on replay (200). */
    public suspend fun registerPushSubscription(
        circleId: CircleId,
        subscriptionId: Identifier16,
        body: Octets,
        credential: MemberCredential,
    ): Boolean = run { now ->
        registerPushSubscription(
            circleId.text, subscriptionId.text, body.toByteArray(), credential.memberId.text, credential.signer, now,
        )
    }.expect<CoreReply.PushRegistered>().created

    public suspend fun unregisterPushSubscription(circleId: CircleId, subscriptionId: Identifier16, credential: MemberCredential) {
        run { now ->
            unregisterPushSubscription(circleId.text, subscriptionId.text, credential.memberId.text, credential.signer, now)
        }.expect<CoreReply.PushUnregistered>()
    }

    /** Registers a replacement authorization key, signed with the current key. */
    public suspend fun registerKeyRotation(
        circleId: CircleId,
        newKeyId: KeyId,
        body: Octets,
        credential: MemberCredential,
    ): AuthorizationKeyRotationStatus = AuthorizationKeyRotationStatus(
        run { now ->
            registerKeyRotation(circleId.text, newKeyId.text, body.toByteArray(), credential.memberId.text, credential.signer, now)
        }.expect<CoreReply.Rotation>().status,
    )

    /**
     * Confirms a rotation. [credential] carries the NEW key: the signed keyid
     * must equal the path's newKeyID (CP-AP-001 §13).
     */
    public suspend fun confirmKeyRotation(circleId: CircleId, credential: MemberCredential): AuthorizationKeyRotationStatus =
        AuthorizationKeyRotationStatus(
            run { now -> confirmKeyRotation(circleId.text, credential.memberId.text, credential.signer, now) }
                .expect<CoreReply.Rotation>().status,
        )
}
