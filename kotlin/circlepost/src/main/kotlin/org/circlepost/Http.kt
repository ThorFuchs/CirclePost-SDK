package org.circlepost

import org.circlepost.ffi.CoreHttpHeader
import org.circlepost.ffi.CoreHttpRequest
import org.circlepost.ffi.CoreHttpResponse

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

    /** As the core takes it. */
    internal val core: CoreHttpResponse
        get() = CoreHttpResponse(
            status.coerceIn(0, 0xFFFF).toUShort(), headers.toSortedMap().map { CoreHttpHeader(it.key, it.value) }, body.toByteArray(),
        )
}

/** One header field of a prepared request. */
public data class HeaderField(val name: String, val value: String)

/**
 * A ready-to-send CirclePost request, prepared and (for a protected operation)
 * signed by the Rust core. Send it unchanged, exactly once.
 */
public data class SignedRequest(
    val method: String,
    val targetUri: String,
    val headers: List<HeaderField>,
    val body: Octets?,
    /** The exact RFC 9421 signature base that was signed (diagnostics/tests only). */
    val signatureBase: String = "",
) {
    internal constructor(r: CoreHttpRequest, signatureBase: String = "") : this(
        r.method, r.targetUri, r.headers.map { HeaderField(it.name, it.value) }, r.body?.let(::Octets), signatureBase,
    )

    public fun header(name: String): String? = headers.firstOrNull { it.name.equals(name, ignoreCase = true) }?.value
}

/** The byte bound of this request's response, as [CirclePostTransport.send] takes it. */
internal val CoreHttpRequest.limit: Int get() = responseLimit.coerceAtMost(Int.MAX_VALUE.toULong()).toInt()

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
