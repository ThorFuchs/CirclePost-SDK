package org.circle.sdk

/**
 * Errors surfaced by [CdaClient]. Only [Problem] is a trusted CDA answer;
 * every other case is untrusted and, for a mutating operation, leaves the
 * provider-side outcome unknown (stop and reconcile, CDA-0001 G.4).
 */
public sealed class CdaException(message: String, cause: Throwable? = null) : Exception(message, cause) {
    /** A conforming CDA Problem Details response from the pinned origin. */
    public class ProblemResponse(public val problem: Problem, public val retryAfterSeconds: ULong?) :
        CdaException("${problem.status} ${problem.code}")

    /**
     * The response does not satisfy the CDA wire contract (intermediary,
     * redirect, cache artifact, unknown status/code or invalid body).
     */
    public class UntrustedResponse(public val reason: String) : CdaException(reason)

    /** The request could not complete; no response was interpreted. */
    public class Transport(public val error: TransportException) : CdaException(error.message ?: "transport", error)

    /** A success response contradicts the request it answers. */
    public class InconsistentResponse(public val reason: String) : CdaException(reason)

    /** The request violates a CDA client-side bound and was not sent. */
    public class InvalidRequest(public val reason: String) : CdaException(reason)

    /** Whether the provider may or may not have applied a mutating request. */
    public val outcomeUnknown: Boolean
        get() = when (this) {
            is ProblemResponse, is InvalidRequest -> false
            is UntrustedResponse, is Transport, is InconsistentResponse -> true
        }
}

/** A response that passed the operation's wire contract. */
public data class ValidatedResponse(
    val status: Int,
    /** Parsed JSON body, or `null` for a bodyless success. */
    val body: JsonValue?,
)

/**
 * Applies the CDA response contract of one operation (CDA-0001 §8, G.2, G.4;
 * CDA-AP-001 §14) to a raw HTTP response.
 */
public object ResponseValidator {
    public const val CHALLENGE: String = "CDA-Signature realm=\"cda-v1\""

    /** Byte bound for the operation's response bodies. */
    public fun responseLimit(operation: CdaOperation): Int =
        if (operation is CdaOperation.FetchMessages) WireContract.MAX_PAGE_RESPONSE_BYTES else WireContract.MAX_OTHER_RESPONSE_BYTES

    /**
     * Returns the validated success, or throws [CdaException.ProblemResponse]
     * for a conforming problem and [CdaException.UntrustedResponse] otherwise.
     */
    public fun validate(response: HttpResponse, operation: CdaOperation): ValidatedResponse {
        val contract = operation.contract
        fun untrusted(reason: String) = CdaException.UntrustedResponse("${contract.id} ${response.status}: $reason")

        val expected = contract.responses[response.status]
            ?: throw untrusted(if (response.status in 300..399) "redirect refused" else "status not in contract")
        val cacheControl = response.header("cache-control")
        if (cacheControl == null || cacheControl.trim(' ', '\t').lowercase() != "no-store") {
            throw untrusted("missing or invalid Cache-Control")
        }
        if (response.header("content-encoding") != null) throw untrusted("content coding")
        if (response.body.size > responseLimit(operation)) throw untrusted("body exceeds bound")

        val challenge = response.header("www-authenticate")
        if (response.status == 401) {
            if (challenge == null || !isExpectedChallenge(challenge)) throw untrusted("invalid challenge")
        } else if (challenge != null) {
            throw untrusted("unexpected challenge")
        }

        val media = expected.media
        if (media == null) {
            if (!response.body.isEmpty()) throw untrusted("body on bodyless status")
            return ValidatedResponse(response.status, null)
        }
        val contentType = response.header("content-type")
        if (contentType == null || contentType.trim(' ', '\t').lowercase() != media) throw untrusted("content type")

        val json = try {
            StrictJson.parse(response.body)
        } catch (_: CdaEncodingException) {
            throw untrusted("invalid JSON")
        }

        if (expected.schema == "Problem" || expected.schema == "CursorExpiredProblem") {
            val problem = try {
                Problem.fromJson(json)
            } catch (_: CdaEncodingException) {
                throw untrusted("invalid Problem")
            }
            if (problem.status != response.status) throw untrusted("Problem status mismatch")
            if (problem.code !in expected.codes) throw untrusted("code ${problem.code} not allowed")
            throw CdaException.ProblemResponse(problem, retryAfter(response, ::untrusted))
        }
        return ValidatedResponse(response.status, json)
    }

    internal fun isExpectedChallenge(value: String): Boolean {
        // Scheme token is case-insensitive; the realm parameter is fixed.
        val prefix = "cda-signature "
        return value.lowercase().startsWith(prefix) && value.substring(prefix.length) == "realm=\"cda-v1\""
    }

    /** 429 requires a positive canonical decimal Retry-After; 503 may carry one. */
    private fun retryAfter(response: HttpResponse, untrusted: (String) -> CdaException): ULong? {
        val raw = response.header("retry-after")
        if (response.status != 429 && response.status != 503) return null
        if (raw == null) {
            if (response.status == 429) throw untrusted("Retry-After")
            return null
        }
        val value = try {
            CanonicalDecimal.parse(raw)
        } catch (_: CdaEncodingException) {
            throw untrusted("Retry-After")
        }
        if (value == 0uL) throw untrusted("Retry-After")
        return value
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
 * Typed CDA V1 client for one pinned provider origin.
 *
 * Each call signs a fresh request (new nonce), sends it once and validates the
 * response against the operation's wire contract and the request it answers.
 * The client never retries: after [CdaException.outcomeUnknown] the caller
 * retries explicitly, and an Append retry MUST reuse the same MessageID,
 * payload and atHead (CDA-AP-001 §9). A `Retry-After` hint is surfaced on
 * [CdaException.ProblemResponse] for the caller's backoff policy.
 */
public class CdaClient(
    public val origin: ProviderOrigin,
    private val transport: CdaTransport = OkHttpTransport(),
    private val signatureLifetime: Long = RequestSigner.MAX_LIFETIME_SECONDS,
    private val clock: () -> Long = { System.currentTimeMillis() / 1000 },
) {
    private val signer = RequestSigner()

    /**
     * Prepares the exact request for an operation: unsigned discovery, or a
     * signed protected request with a fresh nonce.
     */
    public fun prepare(operation: CdaOperation, credential: MemberCredential?): SignedRequest {
        checkRequestBounds(operation)
        if (!operation.isProtected) {
            return SignedRequest(
                method = operation.method,
                targetUri = operation.target().uri(origin),
                headers = listOf(HeaderField("Cache-Control", "no-store, no-cache")),
                body = null,
                signatureBase = "",
            )
        }
        credential ?: throw CdaException.InvalidRequest("${operation.operationId} requires a credential")
        return signer.sign(operation, origin, credential.memberId, credential.key, clock(), signatureLifetime)
    }

    /** Sends one operation and returns the contract-validated response. */
    public suspend fun exchange(operation: CdaOperation, credential: MemberCredential?): ValidatedResponse {
        val request = try {
            prepare(operation, credential)
        } catch (e: CdaException) {
            throw e
        } catch (e: Exception) {
            throw CdaException.InvalidRequest(e.message ?: e.toString())
        }
        val response = try {
            transport.send(request, ResponseValidator.responseLimit(operation))
        } catch (e: TransportException) {
            throw CdaException.Transport(e)
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            throw CdaException.Transport(TransportException.Network(e.toString()))
        }
        return ResponseValidator.validate(response, operation)
    }

    private fun <T> decode(decoder: (JsonValue) -> T, response: ValidatedResponse, op: CdaOperation): T {
        val body = response.body ?: throw CdaException.UntrustedResponse("${op.operationId}: missing body")
        return try {
            decoder(body)
        } catch (e: CdaEncodingException) {
            throw CdaException.UntrustedResponse("${op.operationId} ${response.status}: ${e.message}")
        }
    }

    /** Public discovery. Decoding fails unless the provider is compatible with this SDK's edition (CDA-0001 G.3). */
    public suspend fun capabilities(): Capabilities {
        val op = CdaOperation.GetCapabilities
        return decode(Capabilities::fromJson, exchange(op, null), op)
    }

    /**
     * `PUT /v1/formations/{formationID}`: provisions the pending Circle with
     * the exact nine-field JCS [body] (CDA-FP-001 §6.1; no CircleID). The
     * answer carries the Provider-assigned CircleID. This client neither pins
     * nor compares it: the caller (the circle-mls core, via
     * `FormationProviderDriver`) pins it and treats a different later value
     * for the same formation as a conflict. Never sends `CDA-Admission-Token`.
     */
    public suspend fun provisionCircle(formationId: FormationId, body: Octets, credential: MemberCredential): CircleStatusResult =
        circleStatus(CdaOperation.ProvisionCircle(formationId, body), formationId, credential)

    /** `POST /v1/formations/{formationID}/activation`; 202 while pending, 200 once active or replayed. */
    public suspend fun confirmActivation(formationId: FormationId, body: Octets, credential: MemberCredential): CircleStatusResult {
        val result = circleStatus(CdaOperation.ConfirmCircleActivation(formationId, body), formationId, credential)
        if (result.httpStatus == 202 && result.status.state != CircleStatus.State.PENDING) {
            throw CdaException.InconsistentResponse("202 for a Circle that is not pending")
        }
        return result
    }

    /** `POST /v1/formations/{formationID}/formation-abort`. */
    public suspend fun abortFormation(formationId: FormationId, body: Octets, credential: MemberCredential): CircleStatusResult =
        circleStatus(CdaOperation.AbortCircleFormation(formationId, body), formationId, credential)

    private suspend fun circleStatus(op: CdaOperation, formationId: FormationId, credential: MemberCredential): CircleStatusResult {
        val response = exchange(op, credential)
        val status = decode(CircleStatus::fromJson, response, op)
        if (status.formationId != formationId) throw CdaException.InconsistentResponse("CircleStatus for another formation")
        return CircleStatusResult(status, response.status)
    }

    /** Reads the log head. With [pinnedOffer], the head's retention must equal the pinned R (CDA-0001 G.3). */
    public suspend fun head(circleId: CircleId, credential: MemberCredential, pinnedOffer: PinnedOffer? = null): LogHead {
        val op = CdaOperation.GetCircleHead(circleId)
        val head = decode(LogHead::fromJson, exchange(op, credential), op)
        if (pinnedOffer != null && head.minimumRetentionSeconds != pinnedOffer.retentionSeconds) {
            throw CdaException.InconsistentResponse("retention differs from the pinned offer")
        }
        return head
    }

    /** Conditional Append of one opaque record after [atHead]. */
    public suspend fun append(
        circleId: CircleId,
        atHead: ULong,
        messageId: MessageId,
        payload: Octets,
        credential: MemberCredential,
    ): AppendResult {
        val op = CdaOperation.AppendMessage(circleId, atHead, messageId, payload)
        val response = exchange(op, credential)
        val receipt = decode(AppendReceipt::fromJson, response, op)
        if (receipt.messageId != messageId) throw CdaException.InconsistentResponse("receipt for another MessageID")
        if (receipt.payloadSha256 != payload.sha256()) {
            throw CdaException.InconsistentResponse("receipt digest does not match the payload")
        }
        if (receipt.sequence != atHead + 1uL) throw CdaException.InconsistentResponse("receipt sequence is not atHead + 1")
        return AppendResult(receipt, response.status == 201)
    }

    /**
     * Non-destructive Fetch after [after]. The page is checked against the
     * request (CDA-0001 §6.2, G.2); a cursor behind the floor surfaces as
     * [CdaException.ProblemResponse] with `cda.cursor_expired`.
     */
    public suspend fun fetch(circleId: CircleId, after: ULong, limit: ULong? = null, credential: MemberCredential): MessagePage {
        val op = CdaOperation.FetchMessages(circleId, after, limit)
        val page = decode(MessagePage::fromJson, exchange(op, credential), op)
        checkPage(page, after, limit)
        return page
    }

    /** Leaves the Circle, closing it for all Members (CDA-CL-001). */
    public suspend fun leave(circleId: CircleId, credential: MemberCredential): LeaveReceipt {
        val op = CdaOperation.LeaveCircle(circleId)
        val receipt = decode(LeaveReceipt::fromJson, exchange(op, credential), op)
        if (receipt.circleId != circleId || receipt.memberId != credential.memberId) {
            throw CdaException.InconsistentResponse("LeaveReceipt for another Circle or Member")
        }
        return receipt
    }

    /** Registers optional Push. Returns `true` when created (201), `false` on replay (200). */
    public suspend fun registerPushSubscription(
        circleId: CircleId,
        subscriptionId: Identifier16,
        body: Octets,
        credential: MemberCredential,
    ): Boolean = exchange(CdaOperation.RegisterPushSubscription(circleId, subscriptionId, body), credential).status == 201

    public suspend fun unregisterPushSubscription(circleId: CircleId, subscriptionId: Identifier16, credential: MemberCredential) {
        exchange(CdaOperation.UnregisterPushSubscription(circleId, subscriptionId), credential)
    }

    /** Registers a replacement authorization key, signed with the current key. */
    public suspend fun registerKeyRotation(
        circleId: CircleId,
        newKeyId: KeyId,
        body: Octets,
        credential: MemberCredential,
    ): AuthorizationKeyRotationStatus {
        val op = CdaOperation.RegisterAuthorizationKeyRotation(circleId, credential.memberId, newKeyId, body)
        return rotationStatus(op, credential, newKeyId)
    }

    /**
     * Confirms a rotation. [credential] carries the NEW key: the signed keyid
     * must equal the path's newKeyID (CDA-AP-001 §13).
     */
    public suspend fun confirmKeyRotation(circleId: CircleId, credential: MemberCredential): AuthorizationKeyRotationStatus {
        val newKeyId = credential.key.keyId
        val op = CdaOperation.ConfirmAuthorizationKeyRotation(circleId, credential.memberId, newKeyId)
        return rotationStatus(op, credential, newKeyId)
    }

    private suspend fun rotationStatus(op: CdaOperation, credential: MemberCredential, newKeyId: KeyId): AuthorizationKeyRotationStatus {
        val status = decode(AuthorizationKeyRotationStatus::fromJson, exchange(op, credential), op)
        if (status.memberId != credential.memberId || status.newKeyId != newKeyId) {
            throw CdaException.InconsistentResponse("rotation status for another Member or key")
        }
        return status
    }

    public companion object {
        internal fun checkRequestBounds(operation: CdaOperation) {
            when (val content = operation.content) {
                RequestContent.None -> Unit
                is RequestContent.Json ->
                    if (content.body.size > 16_384) throw CdaException.InvalidRequest("control body exceeds 16384 octets")
                is RequestContent.OctetStream ->
                    if (content.payload.size !in 1..65_536) throw CdaException.InvalidRequest("Append payload must be 1..65536 octets")
            }
            if (operation is CdaOperation.AppendMessage && operation.atHead >= ULong.MAX_VALUE - 1uL) {
                throw CdaException.InvalidRequest("atHead leaves no assignable sequence")
            }
        }

        public fun checkPage(page: MessagePage, after: ULong, limit: ULong?) {
            fun fail(reason: String) = CdaException.InconsistentResponse("MessagePage: $reason")
            if (after > page.headAtRead) throw fail("after beyond headAtRead")
            // Compare `floor - 1 <= x` so that `x + 1` cannot wrap at 2^64-1.
            if (page.retentionFloorAtRead - 1uL > after) throw fail("floor beyond cursor")
            if (page.retentionFloorAtRead - 1uL > page.headAtRead) throw fail("floor beyond head + 1")
            val rowLimit = minOf(limit ?: 100uL, 100uL).toInt()
            if (page.messages.size > rowLimit) throw fail("more rows than requested")
            if (page.messages.isNotEmpty()) {
                if (page.messages.first().sequence != after + 1uL) throw fail("does not start at after + 1")
                if (page.messages.last().sequence > page.headAtRead) throw fail("row beyond headAtRead")
            } else {
                if (page.nextCursor != after) throw fail("empty page cursor")
                if (after != page.headAtRead) throw fail("empty page before head")
            }
            if (page.hasMore != (page.nextCursor < page.headAtRead)) throw fail("hasMore")
            if (page.messages.sumOf { it.payload.size } > 524_288) throw fail("payload bytes")
            for (i in 1 until page.messages.size) {
                if (page.messages[i].storedAt < page.messages[i - 1].storedAt) throw fail("storedAt decreases")
            }
        }
    }
}
