package org.circlepost

import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine
import okhttp3.Call
import okhttp3.Callback
import okhttp3.CookieJar
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response

/**
 * [CirclePostTransport] over OkHttp, for the JVM and Android (CP-AP-001 §14,
 * CP-0001 G.2): no cache, no cookies, no authenticator, redirects refused,
 * no retry on connection failure, `Accept-Encoding: identity`, and the
 * response body is counted while streaming and abandoned once it exceeds the
 * CirclePost bound.
 *
 * The transport never retries. Retrying a signed request would replay its
 * nonce; the core signs every retry with a fresh nonce instead. (This is why the SDK does
 * not use `HttpURLConnection`: the JDK may silently resend a POST on a stale
 * keep-alive connection.)
 */
public class OkHttpTransport private constructor(
    private val client: OkHttpClient,
    private val loopback: HttpUrl?,
) : CirclePostTransport {
    /** @param timeoutSeconds connect, read and write timeout; the whole call may take four times as long. */
    public constructor(timeoutSeconds: Long = 30) : this(baseClient(timeoutSeconds), null)

    override suspend fun send(request: SignedRequest, responseLimit: Int): HttpResponse {
        val call = client.newCall(buildRequest(request, loopback))
        return suspendCancellableCoroutine { continuation ->
            continuation.invokeOnCancellation { call.cancel() }
            call.enqueue(object : Callback {
                override fun onFailure(call: Call, e: IOException) {
                    continuation.resumeWithException(TransportException.Network(e.toString()))
                }

                override fun onResponse(call: Call, response: Response) {
                    val result = runCatching { response.use { read(it, responseLimit) } }
                    result.fold(continuation::resume) { e ->
                        continuation.resumeWithException(
                            e as? TransportException ?: TransportException.Network(e.toString()),
                        )
                    }
                }
            })
        }
    }

    private fun read(response: Response, limit: Int): HttpResponse {
        val headerBytes = response.headers.sumOf { (name, value) -> name.toByteArray().size + value.toByteArray().size }
        if (headerBytes > MAX_RESPONSE_HEADER_BYTES) throw TransportException.ResponseHeadersTooLarge()
        val body = response.body
        if (body.contentLength() > limit) throw TransportException.ResponseTooLarge(limit)
        val source = body.source()
        val buffer = okio.Buffer()
        while (true) {
            val n = source.read(buffer, 8192)
            if (n < 0) break
            if (buffer.size > limit) throw TransportException.ResponseTooLarge(limit)
        }
        val fields = response.headers.map { (name, value) -> HeaderField(name, value) }
        return HttpResponse(response.code, fields, Octets(buffer.readByteArray()))
    }

    public companion object {
        /** CP-0001 G.2: name and value octets of a response's header section. */
        private const val MAX_RESPONSE_HEADER_BYTES = 16_384

        private fun baseClient(timeoutSeconds: Long): OkHttpClient =
            OkHttpClient.Builder()
                .cache(null)
                .cookieJar(CookieJar.NO_COOKIES)
                .followRedirects(false)
                .followSslRedirects(false)
                .retryOnConnectionFailure(false)
                .connectTimeout(timeoutSeconds, TimeUnit.SECONDS)
                .readTimeout(timeoutSeconds, TimeUnit.SECONDS)
                .writeTimeout(timeoutSeconds, TimeUnit.SECONDS)
                .callTimeout(timeoutSeconds * 4, TimeUnit.SECONDS)
                .build()

        /**
         * Local interop only: sends every request, signed for the pinned
         * origin, unchanged to a plain-HTTP listener on this host's loopback
         * interface (for example a local provider harness that stands in for
         * the TLS edge of that origin). Only `127.0.0.1` and `localhost` are
         * accepted; anything else returns `null`.
         */
        public fun loopback(port: Int, host: String = "127.0.0.1", timeoutSeconds: Long = 30): OkHttpTransport? {
            if ((host != "127.0.0.1" && host != "localhost") || port !in 1..65535) return null
            return OkHttpTransport(baseClient(timeoutSeconds), "http://$host:$port".toHttpUrlOrNull())
        }

        internal fun buildRequest(request: SignedRequest, loopback: HttpUrl? = null): Request {
            var target = request.targetUri
            if (loopback != null) {
                // Keep the exact origin-form target; replace only scheme and authority.
                val url = target.toHttpUrlOrNull() ?: throw TransportException.InvalidRequest(target)
                val authority = if (url.port == 443) url.host else "${url.host}:${url.port}"
                val prefix = "https://$authority"
                if (!target.startsWith(prefix) || url.scheme != "https") throw TransportException.InvalidRequest(target)
                target = "http://${loopback.host}:${loopback.port}" + target.substring(prefix.length)
            }
            val url = target.toHttpUrlOrNull() ?: throw TransportException.InvalidRequest(request.targetUri)
            val builder = Request.Builder().url(url)
            var contentType: String? = null
            for ((name, value) in request.headers) {
                builder.header(name, value)
                if (name.equals("Content-Type", ignoreCase = true)) contentType = value
            }
            builder.header("Accept-Encoding", "identity")
            val body = request.body?.toByteArray()?.toRequestBody(contentType?.toMediaType())
            // OkHttp requires a body for POST/PUT; an empty one carries no Content-Type.
            val method = request.method
            val effective = body ?: if (method == "POST" || method == "PUT") ByteArray(0).toRequestBody(null) else null
            try {
                builder.method(method, effective)
            } catch (e: IllegalArgumentException) {
                throw TransportException.InvalidRequest(request.targetUri)
            }
            return builder.build()
        }
    }
}
