package org.circle.sdk

import kotlinx.coroutines.runBlocking
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertDoesNotThrow
import org.junit.jupiter.api.assertThrows

class ClientTest {
    private val origin = ProviderOrigin("https://provider.example")
    private val circle = CircleId.parse("AAECAwQFBgcICQoLDA0ODw")
    private val credential = MemberCredential(MemberId.parse("EBESExQVFhcYGRobHB0eHw"), AuthorizationKey.generate())
    private val messageId = MessageId.parse("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA")
    private val payload = "opaque-mls-private-message".octets()

    private fun client(transport: MockTransport) = CdaClient(origin, transport, clock = { 1_796_040_000 })

    private fun receipt(sequence: Long, payload: Octets, id: String = messageId.text): HttpResponse {
        val digest = Base64Url.encode(payload.sha256())
        return json(
            201,
            """{"messageID":"$id","sequence":"$sequence","payloadDigest":{"algorithm":"sha-256","value":"$digest"},""" +
                """"storedAt":"2026-11-30T12:00:00Z"}""",
        )
    }

    private fun ok(vararg responses: HttpResponse) = MockTransport(responses.map { Result.success(it) })

    @Test
    fun discoveryIsUnsignedAndNoStore() = runBlocking {
        val transport = ok(json(200, fixture("capabilities-core.json")))
        val caps = client(transport).capabilities()
        assertEquals(7_776_000L, caps.pinnedOffer.retentionSeconds)
        val sent = transport.sent.first().first
        assertEquals("GET", sent.method)
        assertEquals("https://provider.example/v1/capabilities", sent.targetUri)
        assertEquals(listOf("Cache-Control"), sent.headers.map { it.name })
        assertEquals("no-store, no-cache", sent.header("Cache-Control"))
        assertNull(sent.body)
    }

    @Test
    fun incompatibleDiscoveryIsUntrusted() = runBlocking {
        val old = fixtureText("capabilities-core.json").replace("draft.20", "draft.19")
        val e = assertThrows<CdaException.UntrustedResponse> { runBlocking { client(ok(json(200, old))).capabilities() } }
        assertTrue(e.reason.contains("version"), e.reason)
    }

    @Test
    fun appendSignsAndChecksReceipt() = runBlocking {
        val transport = ok(receipt(42, payload))
        val result = client(transport).append(circle, 41uL, messageId, payload, credential)
        assertTrue(result.created)
        assertEquals(42uL, result.receipt.sequence)
        val (sent, limit) = transport.sent.first()
        assertEquals(16_384, limit)
        assertEquals("https://provider.example/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?atHead=41", sent.targetUri)
        assertEquals(messageId.text, sent.header("CDA-Message-ID"))
        assertEquals("application/octet-stream", sent.header("Content-Type"))
        assertNotNull(sent.header("Signature"))
        assertEquals(payload, sent.body)
    }

    @Test
    fun appendReceiptMustMatchRequest() = runBlocking {
        val cases = listOf(
            "wrong sequence" to receipt(43, payload),
            "wrong digest" to receipt(42, "other".octets()),
            "wrong id" to receipt(42, payload, "m1.1796040000.AQAAAAAAAAAAAAAAAAAAAA"),
        )
        for ((label, response) in cases) {
            val e = assertThrows<CdaException.InconsistentResponse>(label) {
                runBlocking { client(ok(response)).append(circle, 41uL, messageId, payload, credential) }
            }
            assertTrue(e.outcomeUnknown, label)
        }
    }

    @Test
    fun appendProblemAndUnknownOutcome() = runBlocking {
        val transport = MockTransport(
            listOf(Result.success(problem(409, "cda.head_changed")), Result.failure(TransportException.Network("connection reset"))),
        )
        val c = client(transport)
        val p = assertThrows<CdaException.ProblemResponse> { runBlocking { c.append(circle, 41uL, messageId, payload, credential) } }
        assertEquals("cda.head_changed", p.problem.code)
        assertTrue(!p.outcomeUnknown)
        val t = assertThrows<CdaException.Transport> { runBlocking { c.append(circle, 41uL, messageId, payload, credential) } }
        assertEquals("connection reset", (t.error as TransportException.Network).reason)
        assertTrue(t.outcomeUnknown)
        // Two sends, each with its own fresh nonce: no replayed signature.
        assertEquals(2, transport.sent.map { it.first.header("Signature-Input") }.toSet().size)
    }

    @Test
    fun requestBoundsAreCheckedBeforeSending() = runBlocking {
        val transport = MockTransport(emptyList())
        val c = client(transport)
        for ((label, body, head) in listOf(
            Triple("empty", Octets.EMPTY, 1uL),
            Triple("oversize", Octets(ByteArray(65_537)), 1uL),
            Triple("no sequence left", Octets.of(1), ULong.MAX_VALUE - 1uL),
        )) {
            assertThrows<CdaException.InvalidRequest>(label) { runBlocking { c.append(circle, head, messageId, body, credential) } }
        }
        assertThrows<CdaException.InvalidRequest> { runBlocking { c.provisionCircle(circle, Octets(ByteArray(16_385)), credential) } }
        assertTrue(transport.sent.isEmpty())
    }

    @Test
    fun fetchPageChecks() = runBlocking {
        val page = fixture("message-page.json") // after=40: rows 41, 42; head 47; hasMore
        val transport = ok(json(200, page), json(200, page), json(200, page))
        val c = client(transport)
        val fetched = c.fetch(circle, 40uL, 2uL, credential)
        assertEquals(listOf(41uL, 42uL), fetched.messages.map { it.sequence })
        assertEquals(1_048_576, transport.sent[0].second)
        assertEquals(
            "https://provider.example/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?after=40&limit=2",
            transport.sent[0].first.targetUri,
        )
        for ((after, limit) in listOf(39uL to 2uL, 40uL to 1uL)) {
            assertThrows<CdaException.InconsistentResponse>("after $after limit $limit") {
                runBlocking { c.fetch(circle, after, limit, credential) }
            }
        }
    }

    @Test
    fun fetchPageRules() {
        fun page(text: String) = CdaResponse.decode(MessagePage::fromJson, text.encodeToByteArray())
        val emptyAtHead =
            page("""{"messages":[],"nextCursor":"47","headAtRead":"47","retentionFloorAtRead":"1","hasMore":false,"stateAtRead":"active"}""")
        assertDoesNotThrow { CdaClient.checkPage(emptyAtHead, 47uL, null) }
        assertThrows<CdaException.InconsistentResponse>("empty before head") { CdaClient.checkPage(emptyAtHead, 46uL, null) }
        val lyingHasMore =
            page("""{"messages":[],"nextCursor":"47","headAtRead":"47","retentionFloorAtRead":"1","hasMore":true,"stateAtRead":"active"}""")
        assertThrows<CdaException.InconsistentResponse>("hasMore at head") { CdaClient.checkPage(lyingHasMore, 47uL, null) }
        val floorAhead =
            page("""{"messages":[],"nextCursor":"47","headAtRead":"47","retentionFloorAtRead":"48","hasMore":false,"stateAtRead":"active"}""")
        assertDoesNotThrow { CdaClient.checkPage(floorAhead, 47uL, null) }
        assertThrows<CdaException.InconsistentResponse>("floor beyond cursor") { CdaClient.checkPage(floorAhead, 45uL, null) }
    }

    @Test
    fun headAgainstPinnedOffer() = runBlocking {
        val head = fixture("log-head-closed.json")
        val caps = CdaResponse.decode(Capabilities::fromJson, fixture("capabilities-core.json"))
        val c = client(ok(json(200, head), json(200, head)))
        assertEquals(9_007_199_254_740_993uL, c.head(circle, credential, caps.pinnedOffer).head)
        val other = PinnedOffer(10_000, 16_777_216, 60, 12, 120, 86_461)
        assertThrows<CdaException.InconsistentResponse> { runBlocking { c.head(circle, credential, other) } }
        Unit
    }

    @Test
    fun leaveReceiptMustMatchMember() = runBlocking {
        val body = fixture("leave-receipt-first.json")
        assertEquals(9_007_199_254_740_993uL, client(ok(json(200, body))).leave(circle, credential).finalHead)
        val stranger = MemberCredential(MemberId.parse("MDEyMzQ1Njc4OTo7PD0-Pw"), AuthorizationKey.generate())
        assertThrows<CdaException.InconsistentResponse> { runBlocking { client(ok(json(200, body))).leave(circle, stranger) } }
        Unit
    }

    @Test
    fun confirmRotationSignsWithNewKey() = runBlocking {
        val newKey = AuthorizationKey.generate()
        val body = """{"memberID":"EBESExQVFhcYGRobHB0eHw","oldKeyID":"${credential.key.keyId}","newKeyID":"${newKey.keyId}",""" +
            """"state":"confirmed","createdAt":"2026-11-30T12:00:00Z","expiresAt":"2026-11-30T12:05:00Z","confirmedAt":"2026-11-30T12:02:00Z"}"""
        val transport = ok(json(200, body))
        val status = client(transport).confirmKeyRotation(circle, MemberCredential(credential.memberId, newKey))
        assertEquals(AuthorizationKeyRotationStatus.State.CONFIRMED, status.state)
        val sent = transport.sent.first().first
        assertTrue(sent.targetUri.endsWith("/authorization-key-rotations/${newKey.keyId}/confirm"))
        assertTrue(sent.header("Signature-Input")!!.contains("keyid=\"${newKey.keyId}\""))
    }
}
