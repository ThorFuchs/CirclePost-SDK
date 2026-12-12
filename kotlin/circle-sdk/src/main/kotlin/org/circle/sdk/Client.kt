package org.circle.sdk

/**
 * Errors surfaced by [CirclePostClient]. Only [Problem] is a trusted CirclePost answer;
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
 * Applies the CirclePost response contract of one operation (CP-0001 §8, G.2, G.4;
 * CP-AP-001 §14) to a raw HTTP response.
 */
public object ResponseValidator {
    public const val CHALLENGE: String = "CirclePost-Signature realm=\"circlepost-v1\""

    /** Byte bound for the operation's response bodies. */
    public fun responseLimit(operation: CirclePostOperation): Int =
        if (operation is CirclePostOperation.FetchMessages) WireContract.MAX_PAGE_RESPONSE_BYTES else WireContract.MAX_OTHER_RESPONSE_BYTES

    /**
     * Returns the validated success, or throws [CirclePostException.ProblemResponse]
     * for a conforming problem and [CirclePostException.UntrustedResponse] otherwise.
     */
    public fun validate(response: HttpResponse, operation: CirclePostOperation): ValidatedResponse {
        val contract = operation.contract
        fun untrusted(reason: String) = CirclePostException.UntrustedResponse("${contract.id} ${response.status}: $reason")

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
        } catch (_: CirclePostEncodingException) {
            throw untrusted("invalid JSON")
        }

        if (expected.schema == "Problem" || expected.schema == "CursorExpiredProblem") {
            val problem = try {
                Problem.fromJson(json)
            } catch (_: CirclePostEncodingException) {
                throw untrusted("invalid Problem")
            }
            if (problem.status != response.status) throw untrusted("Problem status mismatch")
            if (problem.code !in expected.codes) throw untrusted("code ${problem.code} not allowed")
            throw CirclePostException.ProblemResponse(problem, retryAfter(response, ::untrusted))
        }
        return ValidatedResponse(response.status, json)
    }

    internal fun isExpectedChallenge(value: String): Boolean {
        // Scheme token is case-insensitive; the realm parameter is fixed.
        val prefix = "circlepost-signature "
        return value.lowercase().startsWith(prefix) && value.substring(prefix.length) == "realm=\"circlepost-v1\""
    }

    /** 429 requires a positive canonical decimal Retry-After; 503 may carry one. */
    private fun retryAfter(response: HttpResponse, untrusted: (String) -> CirclePostException): ULong? {
        val raw = response.header("retry-after")
        if (response.status != 429 && response.status != 503) return null
        if (raw == null) {
            if (response.status == 429) throw untrusted("Retry-After")
            return null
        }
        val value = try {
            CanonicalDecimal.parse(raw)
        } catch (_: CirclePostEncodingException) {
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
 * Typed CirclePost V1 client for one pinned provider origin.
 *
 * Each call signs a fresh request (new nonce), sends it once and validates the
 * response against the operation's wire contract and the request it answers.
 * The client never retries: after [CirclePostException.outcomeUnknown] the caller
 * retries explicitly, and an Append retry MUST reuse the same MessageID,
 * payload and atHead (CP-AP-001 §9). A `Retry-After` hint is surfaced on
 * [CirclePostException.ProblemResponse] for the caller's backoff policy.
 */
public class CirclePostClient(
    public val origin: DeliveryOrigin,
    private val transport: CirclePostTransport = OkHttpTransport(),
    private val signatureLifetime: Long = RequestSigner.MAX_LIFETIME_SECONDS,
    private val clock: () -> Long = { System.currentTimeMillis() / 1000 },
) {
    private val signer = RequestSigner()

    /**
     * Prepares the exact request for an operation: unsigned discovery, or a
     * signed protected request with a fresh nonce.
     */
    public fun prepare(operation: CirclePostOperation, credential: MemberCredential?): SignedRequest {
        checkRequestBounds(operation)
        if (!operation.isProtected) {
            val content = operation.content
            val headers = mutableListOf(HeaderField("Cache-Control", "no-store, no-cache"))
            if (content is RequestContent.Json) headers += HeaderField("Content-Type", "application/json")
            return SignedRequest(
                method = operation.method,
                targetUri = operation.target().uri(origin),
                headers = headers,
                body = (content as? RequestContent.Json)?.body,
                signatureBase = "",
            )
        }
        credential ?: throw CirclePostException.InvalidRequest("${operation.operationId} requires a credential")
        return signer.sign(operation, origin, credential.memberId, credential.key, clock(), signatureLifetime)
    }

    /**
     * Sends one operation and returns the contract-validated response.
     * [admissionToken] is a CP-CA-001 token for a provision or activation,
     * sent as `CirclePost-Admission-Token` outside the signature (CP-CA-001 §3).
     */
    public suspend fun exchange(
        operation: CirclePostOperation,
        credential: MemberCredential?,
        admissionToken: String? = null,
    ): ValidatedResponse {
        val request = try {
            val prepared = prepare(operation, credential)
            if (admissionToken == null) {
                prepared
            } else {
                if (operation !is CirclePostOperation.ProvisionCircle && operation !is CirclePostOperation.ConfirmCircleActivation) {
                    throw CirclePostException.InvalidRequest("${operation.operationId} carries no admission token")
                }
                val raw = Base64Url.decodeCanonical(admissionToken, 354)
                if (admissionToken.length != 472 || raw == null || raw[0] != 0.toByte() || raw[1] != 2.toByte()) {
                    throw CirclePostException.InvalidRequest("not a type 2 admission token")
                }
                prepared.copy(headers = prepared.headers + HeaderField("CirclePost-Admission-Token", admissionToken))
            }
        } catch (e: CirclePostException) {
            throw e
        } catch (e: Exception) {
            throw CirclePostException.InvalidRequest(e.message ?: e.toString())
        }
        val response = try {
            transport.send(request, ResponseValidator.responseLimit(operation))
        } catch (e: TransportException) {
            throw CirclePostException.Transport(e)
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            throw CirclePostException.Transport(TransportException.Network(e.toString()))
        }
        return ResponseValidator.validate(response, operation)
    }

    private fun <T> decode(decoder: (JsonValue) -> T, response: ValidatedResponse, op: CirclePostOperation): T {
        val body = response.body ?: throw CirclePostException.UntrustedResponse("${op.operationId}: missing body")
        return try {
            decoder(body)
        } catch (e: CirclePostEncodingException) {
            throw CirclePostException.UntrustedResponse("${op.operationId} ${response.status}: ${e.message}")
        }
    }

    /** Public discovery. Decoding fails unless the provider is compatible with this SDK's edition (CP-0001 G.3). */
    public suspend fun capabilities(): Capabilities {
        val op = CirclePostOperation.GetCapabilities
        return decode(Capabilities::fromJson, exchange(op, null), op)
    }

    /**
     * `PUT /v1/formations/{formationID}`: provisions the pending Circle with
     * the exact nine-field JCS [body] (CP-FP-001 §6.1; no CircleID). The
     * answer carries the Provider-assigned CircleID. This client neither pins
     * nor compares it: the caller (the circlepost-mls core, via
     * `FormationProviderDriver`) pins it and treats a different later value
     * for the same formation as a conflict. [admissionToken]: CP-CA-001.
     */
    public suspend fun provisionCircle(
        formationId: FormationId,
        body: Octets,
        credential: MemberCredential,
        admissionToken: String? = null,
    ): CircleStatusResult =
        circleStatus(CirclePostOperation.ProvisionCircle(formationId, body), formationId, credential, admissionToken)

    /** `POST /v1/formations/{formationID}/activation`; 202 while pending, 200 once active or replayed. */
    public suspend fun confirmActivation(
        formationId: FormationId,
        body: Octets,
        credential: MemberCredential,
        admissionToken: String? = null,
    ): CircleStatusResult {
        val result = circleStatus(CirclePostOperation.ConfirmCircleActivation(formationId, body), formationId, credential, admissionToken)
        if (result.httpStatus == 202 && result.status.state != CircleStatus.State.PENDING) {
            throw CirclePostException.InconsistentResponse("202 for a Circle that is not pending")
        }
        return result
    }

    /** `POST /v1/formations/{formationID}/formation-abort`. */
    public suspend fun abortFormation(formationId: FormationId, body: Octets, credential: MemberCredential): CircleStatusResult =
        circleStatus(CirclePostOperation.AbortCircleFormation(formationId, body), formationId, credential)

    /**
     * `POST /v1/admission/tokens` (CP-CA-001 §4): [body] is the canonical
     * issuance request. The caller checks the answer against its request.
     */
    public suspend fun issueAdmissionTokens(body: Octets): AdmissionTokenResponse {
        val op = CirclePostOperation.IssueAdmissionTokens(body)
        return decode(AdmissionTokenResponse::fromJson, exchange(op, null), op)
    }

    private suspend fun circleStatus(
        op: CirclePostOperation,
        formationId: FormationId,
        credential: MemberCredential,
        admissionToken: String? = null,
    ): CircleStatusResult {
        val response = exchange(op, credential, admissionToken)
        val status = decode(CircleStatus::fromJson, response, op)
        if (status.formationId != formationId) throw CirclePostException.InconsistentResponse("CircleStatus for another formation")
        return CircleStatusResult(status, response.status)
    }

    /** Reads the log head. With [pinnedOffer], the head's retention must equal the pinned R (CP-0001 G.3). */
    public suspend fun head(circleId: CircleId, credential: MemberCredential, pinnedOffer: PinnedOffer? = null): LogHead {
        val op = CirclePostOperation.GetCircleHead(circleId)
        val head = decode(LogHead::fromJson, exchange(op, credential), op)
        if (pinnedOffer != null && head.minimumRetentionSeconds != pinnedOffer.retentionSeconds) {
            throw CirclePostException.InconsistentResponse("retention differs from the pinned offer")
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
        val op = CirclePostOperation.AppendMessage(circleId, atHead, messageId, payload)
        val response = exchange(op, credential)
        val receipt = decode(AppendReceipt::fromJson, response, op)
        if (receipt.messageId != messageId) throw CirclePostException.InconsistentResponse("receipt for another MessageID")
        if (receipt.payloadSha256 != payload.sha256()) {
            throw CirclePostException.InconsistentResponse("receipt digest does not match the payload")
        }
        if (receipt.sequence != atHead + 1uL) throw CirclePostException.InconsistentResponse("receipt sequence is not atHead + 1")
        return AppendResult(receipt, response.status == 201)
    }

    /**
     * Non-destructive Fetch after [after]. The page is checked against the
     * request (CP-0001 §6.2, G.2); a cursor behind the floor surfaces as
     * [CirclePostException.ProblemResponse] with `circlepost.cursor_expired`.
     */
    public suspend fun fetch(circleId: CircleId, after: ULong, limit: ULong? = null, credential: MemberCredential): MessagePage {
        val op = CirclePostOperation.FetchMessages(circleId, after, limit)
        val page = decode(MessagePage::fromJson, exchange(op, credential), op)
        checkPage(page, after, limit)
        return page
    }

    /** Leaves the Circle, closing it for all Members (CP-CL-001). */
    public suspend fun leave(circleId: CircleId, credential: MemberCredential): LeaveReceipt {
        val op = CirclePostOperation.LeaveCircle(circleId)
        val receipt = decode(LeaveReceipt::fromJson, exchange(op, credential), op)
        if (receipt.circleId != circleId || receipt.memberId != credential.memberId) {
            throw CirclePostException.InconsistentResponse("LeaveReceipt for another Circle or Member")
        }
        return receipt
    }

    /** Registers optional Push. Returns `true` when created (201), `false` on replay (200). */
    public suspend fun registerPushSubscription(
        circleId: CircleId,
        subscriptionId: Identifier16,
        body: Octets,
        credential: MemberCredential,
    ): Boolean = exchange(CirclePostOperation.RegisterPushSubscription(circleId, subscriptionId, body), credential).status == 201

    public suspend fun unregisterPushSubscription(circleId: CircleId, subscriptionId: Identifier16, credential: MemberCredential) {
        exchange(CirclePostOperation.UnregisterPushSubscription(circleId, subscriptionId), credential)
    }

    /** Registers a replacement authorization key, signed with the current key. */
    public suspend fun registerKeyRotation(
        circleId: CircleId,
        newKeyId: KeyId,
        body: Octets,
        credential: MemberCredential,
    ): AuthorizationKeyRotationStatus {
        val op = CirclePostOperation.RegisterAuthorizationKeyRotation(circleId, credential.memberId, newKeyId, body)
        return rotationStatus(op, credential, newKeyId)
    }

    /**
     * Confirms a rotation. [credential] carries the NEW key: the signed keyid
     * must equal the path's newKeyID (CP-AP-001 §13).
     */
    public suspend fun confirmKeyRotation(circleId: CircleId, credential: MemberCredential): AuthorizationKeyRotationStatus {
        val newKeyId = credential.key.keyId
        val op = CirclePostOperation.ConfirmAuthorizationKeyRotation(circleId, credential.memberId, newKeyId)
        return rotationStatus(op, credential, newKeyId)
    }

    private suspend fun rotationStatus(op: CirclePostOperation, credential: MemberCredential, newKeyId: KeyId): AuthorizationKeyRotationStatus {
        val status = decode(AuthorizationKeyRotationStatus::fromJson, exchange(op, credential), op)
        if (status.memberId != credential.memberId || status.newKeyId != newKeyId) {
            throw CirclePostException.InconsistentResponse("rotation status for another Member or key")
        }
        return status
    }

    public companion object {
        internal fun checkRequestBounds(operation: CirclePostOperation) {
            when (val content = operation.content) {
                RequestContent.None -> Unit
                is RequestContent.Json ->
                    if (content.body.size > 16_384) throw CirclePostException.InvalidRequest("control body exceeds 16384 octets")
                is RequestContent.OctetStream ->
                    if (content.payload.size !in 1..65_536) throw CirclePostException.InvalidRequest("Append payload must be 1..65536 octets")
            }
            if (operation is CirclePostOperation.AppendMessage && operation.atHead >= ULong.MAX_VALUE - 1uL) {
                throw CirclePostException.InvalidRequest("atHead leaves no assignable sequence")
            }
        }

        public fun checkPage(page: MessagePage, after: ULong, limit: ULong?) {
            fun fail(reason: String) = CirclePostException.InconsistentResponse("MessagePage: $reason")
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
