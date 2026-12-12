package org.circle.sdk

/**
 * A raw HTTP response as received from the transport, before any CirclePost
 * interpretation. Header names are lowercased; repeated field lines arrive
 * combined with ", " (a combined security field is then rejected).
 */
public class HttpResponse(public val status: Int, headers: List<HeaderField>, public val body: Octets) {
    public val headers: Map<String, String>

    init {
        val lowered = LinkedHashMap<String, String>()
        for ((name, value) in headers) {
            val key = name.lowercase()
            lowered[key] = lowered[key]?.let { "$it, $value" } ?: value
        }
        this.headers = lowered
    }

    public constructor(status: Int, headers: Map<String, String>, body: Octets) :
        this(status, headers.map { HeaderField(it.key, it.value) }, body)

    public fun header(name: String): String? = headers[name.lowercase()]
}

/**
 * Failures below the CirclePost layer. None of them is evidence of acceptance or
 * non-acceptance: for a mutating operation the outcome is unknown.
 */
public sealed class TransportException(message: String) : Exception(message) {
    /** Connection, TLS, timeout or cancellation failure. */
    public class Network(public val reason: String) : TransportException("network: $reason")

    /** The response body exceeded the applicable CirclePost byte bound; it was not read. */
    public class ResponseTooLarge(public val limit: Int) : TransportException("response exceeds $limit octets")

    /** The response header section exceeded 16384 name/value octets. */
    public class ResponseHeadersTooLarge : TransportException("response headers too large")

    /** The request could not be turned into an HTTP request. */
    public class InvalidRequest(public val target: String) : TransportException("invalid request $target")
}

/**
 * Sends one prepared CirclePost request. Implementations MUST NOT follow redirects,
 * use caches or cookies, add credentials, retry, or decode content codings,
 * and MUST stop reading once [responseLimit] body octets are exceeded.
 * They throw only [TransportException].
 */
public fun interface CirclePostTransport {
    public suspend fun send(request: SignedRequest, responseLimit: Int): HttpResponse
}

/**
 * The pinned canonical HTTPS provider origin (CP-FP-001 `deliveryOrigin`),
 * e.g. `https://delivery.example` or `https://delivery.example:8443`.
 */
public class DeliveryOrigin(public val text: String) {
    init {
        if (!text.startsWith("https://")) throw CirclePostEncodingException.InvalidOrigin(text)
        val parts = text.removePrefix("https://").split(":")
        val host = parts[0]
        val hostOk = parts.size in 1..2 && host.isNotEmpty() &&
            host.all { it in 'a'..'z' || it in '0'..'9' || it == '-' || it == '.' } &&
            !host.startsWith(".") && !host.endsWith(".") && !host.contains("..")
        if (!hostOk) throw CirclePostEncodingException.InvalidOrigin(text)
        if (parts.size == 2) {
            val port = parts[1].toIntOrNull()
            if (port == null || port !in 1..65535 || port.toString() != parts[1] || port == 443) {
                throw CirclePostEncodingException.InvalidOrigin(text)
            }
        }
    }

    /** `host[:port]`: the Privacy Pass issuer and origin name of CP-CA-001 §3. */
    public val authority: String get() = text.removePrefix("https://")

    override fun equals(other: Any?): Boolean = other is DeliveryOrigin && text == other.text

    override fun hashCode(): Int = text.hashCode()

    override fun toString(): String = text
}

/**
 * An origin-form request target in the canonical CirclePost grammar (CP-AP-001 §13):
 * path of ASCII letters, digits, `-`, `_` and `/` with no empty segments,
 * no trailing slash; optional nonempty query of letters, digits, `-`, `_`,
 * `=` and `&`. Clients always send exactly this form.
 */
public data class CanonicalTarget(val path: String, val query: String? = null) {
    init {
        if (!path.startsWith("/") || path.length < 2 || path.endsWith("/") || !path.all { isUnreserved(it) || it == '/' } ||
            path.contains("//")
        ) {
            throw CirclePostEncodingException.InvalidTarget(path)
        }
        if (query != null && (query.isEmpty() || !query.all { isUnreserved(it) || it == '=' || it == '&' })) {
            throw CirclePostEncodingException.InvalidTarget("$path?$query")
        }
    }

    val originForm: String get() = if (query != null) "$path?$query" else path

    public fun uri(origin: DeliveryOrigin): String = origin.text + originForm

    private companion object {
        fun isUnreserved(c: Char) = c in 'A'..'Z' || c in 'a'..'z' || c in '0'..'9' || c == '-' || c == '_'
    }
}

/** HTTP request content kinds used by CirclePost V1. */
public sealed class RequestContent {
    public data object None : RequestContent()
    public data class Json(val body: Octets) : RequestContent()
    public data class OctetStream(val payload: Octets) : RequestContent()

    public val mediaType: String?
        get() = when (this) {
            None -> null
            is Json -> "application/json"
            is OctetStream -> "application/octet-stream"
        }

    public val bytes: Octets?
        get() = when (this) {
            None -> null
            is Json -> body
            is OctetStream -> payload
        }
}

/**
 * The 12 Core and Push operations of CirclePost V1 (CP-0001 Appendix A, OpenAPI
 * circlepost-v1.json). The three formation operations are addressed by the
 * client-chosen FormationID under `/v1/formations/{formationID}`; every other
 * operation by the Provider-assigned CircleID under `/v1/circles/{circleID}`.
 * The optional client admission issuance (`issueAdmissionTokens`, CP-CA-001)
 * is unauthenticated, like discovery.
 */
public sealed class CirclePostOperation {
    public data object GetCapabilities : CirclePostOperation()
    public data class ProvisionCircle(val formationId: FormationId, val body: Octets) : CirclePostOperation()
    public data class ConfirmCircleActivation(val formationId: FormationId, val body: Octets) : CirclePostOperation()
    public data class GetCircleHead(val circleId: CircleId) : CirclePostOperation()
    public data class AppendMessage(
        val circleId: CircleId,
        val atHead: ULong,
        override val messageId: MessageId,
        val payload: Octets,
    ) : CirclePostOperation()
    public data class FetchMessages(val circleId: CircleId, val after: ULong, val limit: ULong? = null) : CirclePostOperation()
    public data class LeaveCircle(val circleId: CircleId) : CirclePostOperation()
    public data class RegisterPushSubscription(val circleId: CircleId, val subscriptionId: Identifier16, val body: Octets) : CirclePostOperation()
    public data class UnregisterPushSubscription(val circleId: CircleId, val subscriptionId: Identifier16) : CirclePostOperation()
    public data class RegisterAuthorizationKeyRotation(
        val circleId: CircleId,
        val memberId: MemberId,
        val newKeyId: KeyId,
        val body: Octets,
    ) : CirclePostOperation()
    public data class ConfirmAuthorizationKeyRotation(val circleId: CircleId, val memberId: MemberId, val newKeyId: KeyId) : CirclePostOperation()
    public data class AbortCircleFormation(val formationId: FormationId, val body: Octets) : CirclePostOperation()
    /** `POST /v1/admission/tokens` with the canonical issuance request (CP-CA-001 §4). */
    public data class IssueAdmissionTokens(val body: Octets) : CirclePostOperation()

    public val method: String
        get() = when (this) {
            GetCapabilities, is GetCircleHead, is FetchMessages -> "GET"
            is ProvisionCircle, is RegisterPushSubscription, is RegisterAuthorizationKeyRotation -> "PUT"
            is UnregisterPushSubscription -> "DELETE"
            is ConfirmCircleActivation, is AppendMessage, is LeaveCircle, is ConfirmAuthorizationKeyRotation,
            is AbortCircleFormation, is IssueAdmissionTokens -> "POST"
        }

    /** OpenAPI operationId, the key into [WireContract.operations]. */
    public val operationId: String
        get() = when (this) {
            GetCapabilities -> "getCapabilities"
            is ProvisionCircle -> "provisionCircle"
            is ConfirmCircleActivation -> "confirmCircleActivation"
            is GetCircleHead -> "getCircleHead"
            is AppendMessage -> "appendMessage"
            is FetchMessages -> "fetchMessages"
            is LeaveCircle -> "leaveCircle"
            is RegisterPushSubscription -> "registerPushSubscription"
            is UnregisterPushSubscription -> "unregisterPushSubscription"
            is RegisterAuthorizationKeyRotation -> "registerAuthorizationKeyRotation"
            is ConfirmAuthorizationKeyRotation -> "confirmAuthorizationKeyRotation"
            is AbortCircleFormation -> "abortCircleFormation"
            is IssueAdmissionTokens -> "issueAdmissionTokens"
        }

    /** The operation's entry in the generated wire contract. */
    public val contract: OperationContract get() = WireContract.operations.getValue(operationId)

    /** Whether a lost response leaves the server-side effect unknown. */
    public val isMutating: Boolean
        get() = !(this == GetCapabilities || this is GetCircleHead || this is FetchMessages)

    /** Discovery and admission token issuance carry no CirclePost proof. */
    public val isProtected: Boolean get() = this != GetCapabilities && this !is IssueAdmissionTokens

    public fun target(): CanonicalTarget {
        fun circle(id: CircleId, rest: String = "") = "/v1/circles/${id.text}$rest"
        fun formation(id: FormationId, rest: String = "") = "/v1/formations/${id.text}$rest"
        return when (this) {
            GetCapabilities -> CanonicalTarget("/v1/capabilities")
            is ProvisionCircle -> CanonicalTarget(formation(formationId))
            is ConfirmCircleActivation -> CanonicalTarget(formation(formationId, "/activation"))
            is GetCircleHead -> CanonicalTarget(circle(circleId, "/head"))
            is AppendMessage -> CanonicalTarget(circle(circleId, "/messages"), "atHead=${CanonicalDecimal.format(atHead)}")
            is FetchMessages -> {
                var query = "after=${CanonicalDecimal.format(after)}"
                if (limit != null) {
                    if (limit == 0uL) throw CirclePostEncodingException.InvalidDecimal("limit 0")
                    query += "&limit=${CanonicalDecimal.format(limit)}"
                }
                CanonicalTarget(circle(circleId, "/messages"), query)
            }
            is LeaveCircle -> CanonicalTarget(circle(circleId, "/leave"))
            is RegisterPushSubscription -> CanonicalTarget(circle(circleId, "/push-subscriptions/${subscriptionId.text}"))
            is UnregisterPushSubscription -> CanonicalTarget(circle(circleId, "/push-subscriptions/${subscriptionId.text}"))
            is RegisterAuthorizationKeyRotation ->
                CanonicalTarget(circle(circleId, "/members/${memberId.text}/authorization-key-rotations/${newKeyId.text}"))
            is ConfirmAuthorizationKeyRotation ->
                CanonicalTarget(circle(circleId, "/members/${memberId.text}/authorization-key-rotations/${newKeyId.text}/confirm"))
            is AbortCircleFormation -> CanonicalTarget(formation(formationId, "/formation-abort"))
            is IssueAdmissionTokens -> CanonicalTarget("/v1/admission/tokens")
        }
    }

    public val content: RequestContent
        get() = when (this) {
            is ProvisionCircle -> RequestContent.Json(body)
            is ConfirmCircleActivation -> RequestContent.Json(body)
            is RegisterPushSubscription -> RequestContent.Json(body)
            is RegisterAuthorizationKeyRotation -> RequestContent.Json(body)
            is AbortCircleFormation -> RequestContent.Json(body)
            is IssueAdmissionTokens -> RequestContent.Json(body)
            is AppendMessage -> RequestContent.OctetStream(payload)
            else -> RequestContent.None
        }

    /** The Append's MessageID; `null` for every other operation. */
    public open val messageId: MessageId? get() = null
}
