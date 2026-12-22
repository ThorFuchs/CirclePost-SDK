package org.circlepost

import com.sun.net.httpserver.HttpExchange
import com.sun.net.httpserver.HttpServer
import java.net.InetSocketAddress
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows

/**
 * End-to-end OkHttp behaviour against a loopback HTTP server. Plain HTTP is
 * used only here; [DeliveryOrigin] admits https origins exclusively.
 */
class OkHttpTransportTest {
    data class Seen(val requestLine: String, val headers: Map<String, List<String>>, val body: ByteArray) {
        fun header(name: String): String? = headers.entries.firstOrNull { it.key.equals(name, true) }?.value?.joinToString(", ")
    }

    private val seen = CopyOnWriteArrayList<Seen>()
    private var server: HttpServer? = null
    private val transport = OkHttpTransport(timeoutSeconds = 10)

    private fun serve(handler: (HttpExchange) -> Unit): String {
        val s = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        s.createContext("/") { exchange ->
            val uri = exchange.requestURI
            seen += Seen(
                "${exchange.requestMethod} ${uri.rawPath}${uri.rawQuery?.let { "?$it" } ?: ""} ${exchange.protocol}",
                exchange.requestHeaders.toMap(),
                exchange.requestBody.readBytes(),
            )
            exchange.use(handler)
        }
        s.start()
        server = s
        return "http://127.0.0.1:${s.address.port}"
    }

    @AfterEach
    fun stop() {
        server?.stop(0)
    }

    private fun respond(exchange: HttpExchange, status: Int, headers: List<Pair<String, String>>, body: ByteArray = ByteArray(0)) {
        for ((n, v) in headers) exchange.responseHeaders.add(n, v)
        exchange.sendResponseHeaders(status, if (body.isEmpty()) -1 else body.size.toLong())
        if (body.isNotEmpty()) exchange.responseBody.write(body)
    }

    private fun request(
        base: String,
        path: String = "/v1/capabilities",
        method: String = "GET",
        headers: List<HeaderField> = listOf(HeaderField("Cache-Control", "no-store, no-cache")),
        body: Octets? = null,
    ) = SignedRequest(method, base + path, headers, body, "")

    @Test
    fun roundTripAndRequestHeaders() = runBlocking {
        val base = serve { respond(it, 201, listOf("Cache-Control" to "no-store", "Content-Type" to "application/json"), "{\"ok\":1}".toByteArray()) }
        val payload = "payload".octets()
        val headers = listOf(
            HeaderField("CirclePost-Member-ID", "EBESExQVFhcYGRobHB0eHw"), HeaderField("Content-Type", "application/octet-stream"),
            HeaderField("CirclePost-Message-ID", "m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA"), HeaderField("Cache-Control", "no-store, no-cache"),
        )
        val response = transport.send(
            request(base, "/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?atHead=41", "POST", headers, payload), 16_384,
        )
        assertEquals(201, response.status)
        assertEquals("no-store", response.header("cache-control"))
        assertEquals("{\"ok\":1}".octets(), response.body)

        val s = seen.first()
        assertEquals("POST /v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?atHead=41 HTTP/1.1", s.requestLine)
        assertEquals("no-store, no-cache", s.header("Cache-Control"))
        assertEquals("identity", s.header("Accept-Encoding"))
        assertEquals("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA", s.header("CirclePost-Message-ID"))
        assertEquals("application/octet-stream", s.header("Content-Type"))
        assertNull(s.header("Cookie"))
        assertNull(s.header("Authorization"))
        assertTrue(s.body.contentEquals(payload.toByteArray()))
    }

    /** The body and every signed header reach the wire as the core prepared them. */
    @Test
    fun aPreparedRequestArrivesUnchanged() = runBlocking {
        val base = serve { respond(it, 204, listOf("Cache-Control" to "no-store")) }
        val port = base.substringAfterLast(":").toInt()
        val capture = MockTransport(emptyList())
        val credential = MemberCredential(MemberId.random(), AuthorizationKey.generate())
        assertThrows<CirclePostException.Transport> {
            runBlocking {
                CirclePostClient(DeliveryOrigin("https://delivery.example"), capture)
                    .provisionCircle(FormationId.random(), "{}".octets(), credential)
            }
        }
        val signed = capture.sent.single().first
        OkHttpTransport.loopback(port)!!.send(signed, 16_384)
        val s = seen.single()
        for ((name, value) in signed.headers) assertEquals(value, s.header(name), name)
        assertEquals("application/json", s.header("Content-Type"))
        assertTrue(s.body.contentEquals("{}".toByteArray()))
    }

    @Test
    fun bodylessPostSendsNoContentType() = runBlocking {
        val base = serve { respond(it, 200, listOf("Cache-Control" to "no-store")) }
        transport.send(request(base, "/v1/circles/AAECAwQFBgcICQoLDA0ODw/leave", "POST"), 16_384)
        assertNull(seen.first().header("Content-Type"))
        assertEquals("0", seen.first().header("Content-Length"))
    }

    @Test
    fun challengeIsDeliveredNotHandled() = runBlocking {
        val base = serve {
            respond(
                it, 401,
                listOf(
                    "Cache-Control" to "no-store", "Content-Type" to "application/problem+json",
                    "WWW-Authenticate" to """CirclePost-Signature realm="circlepost-v1"""",
                ),
                """{"type":"about:blank","title":"t","status":401,"code":"circlepost.authentication_failed"}""".toByteArray(),
            )
        }
        val response = transport.send(request(base, method = "POST", body = "x".octets()), 16_384)
        assertEquals(401, response.status)
        assertEquals(1, seen.size, "no automatic re-authentication")
        assertEquals("CirclePost-Signature realm=\"circlepost-v1\"", response.header("WWW-Authenticate"))
    }

    @Test
    fun redirectIsNotFollowed() = runBlocking {
        val base = serve {
            if (it.requestURI.path == "/v1/capabilities") {
                respond(it, 307, listOf("Location" to "/elsewhere", "Cache-Control" to "no-store"))
            } else {
                respond(it, 200, listOf("Cache-Control" to "no-store"))
            }
        }
        val response = transport.send(request(base), 16_384)
        assertEquals(307, response.status)
        assertEquals(1, seen.size, "redirect target must never be requested")
    }

    @Test
    fun declaredOversizeBodyIsRefused() = runBlocking {
        val base = serve { respond(it, 200, listOf("Cache-Control" to "no-store"), ByteArray(20_000)) }
        val e = assertThrows<TransportException.ResponseTooLarge> { runBlocking { transport.send(request(base), 16_384) } }
        assertEquals(16_384, e.limit)
    }

    @Test
    fun streamedOversizeBodyIsRefused() = runBlocking {
        // Chunked, no Content-Length: the bound is enforced while streaming.
        val base = serve {
            it.responseHeaders.add("Cache-Control", "no-store")
            it.sendResponseHeaders(200, 0)
            repeat(10) { _ -> it.responseBody.write(ByteArray(4_000)) }
        }
        assertThrows<TransportException.ResponseTooLarge> { runBlocking { transport.send(request(base), 16_384) } }
        Unit
    }

    @Test
    fun cookiesAreNeitherStoredNorSent() = runBlocking {
        val base = serve { respond(it, 200, listOf("Cache-Control" to "no-store", "Set-Cookie" to "session=abc; Path=/")) }
        transport.send(request(base), 16_384)
        transport.send(request(base), 16_384)
        assertEquals(2, seen.size)
        assertNull(seen[1].header("Cookie"))
    }

    @Test
    fun connectionFailureIsNetworkError() = runBlocking {
        val base = serve { respond(it, 200, emptyList()) }
        server?.stop(0)
        server = null
        assertThrows<TransportException.Network> { runBlocking { transport.send(request(base), 16_384) } }
        Unit
    }

    @Test
    fun loopbackSendsTheExactTargetToTheLocalListenerOnly() = runBlocking {
        val base = serve { respond(it, 200, listOf("Cache-Control" to "no-store", "Content-Type" to "application/json"), "{}".toByteArray()) }
        val port = base.substringAfterLast(":").toInt()
        val loopback = OkHttpTransport.loopback(port)!!
        val signed = SignedRequest(
            "GET", "https://delivery.example:8443/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?after=7",
            listOf(HeaderField("Cache-Control", "no-store, no-cache")), null, "",
        )
        loopback.send(signed, 16_384)
        assertEquals("GET /v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?after=7 HTTP/1.1", seen.first().requestLine)
        assertNull(OkHttpTransport.loopback(port, "delivery.example"), "loopback hosts only")
        assertNull(OkHttpTransport.loopback(0))
        // The ordinary transport never rewrites.
        assertEquals(signed.targetUri, OkHttpTransport.buildRequest(signed).url.toString())
    }
}
