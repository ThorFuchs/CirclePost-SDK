package org.circlepost

import kotlinx.coroutines.runBlocking
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows

class ClientTest {
    private val origin = DeliveryOrigin("https://delivery.example")
    private val circle = CircleId.parse("AAECAwQFBgcICQoLDA0ODw")
    private val formation = FormationId.parse("v9ka8LHbOyB33Xld05-LcQ")
    private val credential = MemberCredential(MemberId.parse("EBESExQVFhcYGRobHB0eHw"), AuthorizationKey.generate())
    private val messageId = MessageId.parse("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA")
    private val payload = "opaque-mls-private-message".octets()

    private fun client(transport: MockTransport) = CirclePostClient(origin, transport, clock = { 1_796_040_000 })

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
        assertEquals("https://delivery.example/v1/capabilities", sent.targetUri)
        assertEquals(listOf("Cache-Control"), sent.headers.map { it.name })
        assertEquals("no-store, no-cache", sent.header("Cache-Control"))
        assertNull(sent.body)
    }

    @Test
    fun incompatibleDiscoveryIsUntrusted() = runBlocking {
        val old = fixtureText("capabilities-core.json").replace("draft.23", "draft.22")
        val e = assertThrows<CirclePostException.UntrustedResponse> { runBlocking { client(ok(json(200, old))).capabilities() } }
        assertTrue(e.reason.contains("version"), e.reason)
    }

    /** Every operation reaches its own route once; the core checks the answers (rust/circlepost-core). */
    @Test
    fun pushAndRedirect() = runBlocking {
        val id = Identifier16.random()
        val body = "{}".octets()
        val gone = MockTransport(listOf(Result.success(HttpResponse(204, mapOf("Cache-Control" to "no-store"), Octets.EMPTY))))
        client(gone).unregisterPushSubscription(circle, id, credential)
        assertEquals("DELETE", gone.sent.single().first.method)
        val refused = ok(problem(404, "circlepost.resource_not_found"))
        assertThrows<CirclePostException.ProblemResponse> { runBlocking { client(refused).registerPushSubscription(circle, id, body, credential) } }
        assertTrue(refused.sent.single().first.targetUri.endsWith("/push-subscriptions/$id"))
        val redirect = ok(HttpResponse(307, mapOf("Cache-Control" to "no-store", "Location" to "/elsewhere"), Octets.EMPTY))
        val e = assertThrows<CirclePostException.UntrustedResponse> { runBlocking { client(redirect).capabilities() } }
        assertTrue(e.reason.contains("307"), e.reason)
        assertEquals(1, redirect.sent.size)
    }

    @Test
    fun appendSignsAndChecksReceipt() = runBlocking {
        val transport = ok(receipt(42, payload))
        val result = client(transport).append(circle, 41uL, messageId, payload, credential)
        assertTrue(result.created)
        assertEquals(42uL, result.receipt.sequence)
        val (sent, limit) = transport.sent.first()
        assertEquals(16_384, limit)
        assertEquals("https://delivery.example/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?atHead=41", sent.targetUri)
        assertEquals(messageId.text, sent.header("CirclePost-Message-ID"))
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
            val e = assertThrows<CirclePostException.InconsistentResponse>(label) {
                runBlocking { client(ok(response)).append(circle, 41uL, messageId, payload, credential) }
            }
            assertTrue(e.outcomeUnknown, label)
        }
    }

    @Test
    fun appendProblemAndUnknownOutcome() = runBlocking {
        val transport = MockTransport(
            listOf(Result.success(problem(409, "circlepost.head_changed")), Result.failure(TransportException.Network("connection reset"))),
        )
        val c = client(transport)
        val p = assertThrows<CirclePostException.ProblemResponse> { runBlocking { c.append(circle, 41uL, messageId, payload, credential) } }
        assertEquals("circlepost.head_changed", p.problem.code)
        assertTrue(!p.outcomeUnknown)
        val t = assertThrows<CirclePostException.Transport> { runBlocking { c.append(circle, 41uL, messageId, payload, credential) } }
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
            assertThrows<CirclePostException.InvalidRequest>(label) { runBlocking { c.append(circle, head, messageId, body, credential) } }
        }
        assertThrows<CirclePostException.InvalidRequest> { runBlocking { c.provisionCircle(formation, Octets(ByteArray(16_385)), credential) } }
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
            "https://delivery.example/v1/circles/AAECAwQFBgcICQoLDA0ODw/messages?after=40&limit=2",
            transport.sent[0].first.targetUri,
        )
        for ((after, limit) in listOf(39uL to 2uL, 40uL to 1uL)) {
            assertThrows<CirclePostException.InconsistentResponse>("after $after limit $limit") {
                runBlocking { c.fetch(circle, after, limit, credential) }
            }
        }
    }

    @Test
    fun headAgainstPinnedOffer() = runBlocking {
        val head = fixture("log-head-closed.json")
        val c = client(ok(json(200, fixture("capabilities-core.json")), json(200, head), json(200, head)))
        val caps = c.capabilities()
        assertEquals(9_007_199_254_740_993uL, c.head(circle, credential, caps.pinnedOffer).head)
        val other = PinnedOffer(10_000, 16_777_216, 60, 12, 120, 86_461)
        assertThrows<CirclePostException.InconsistentResponse> { runBlocking { c.head(circle, credential, other) } }
        Unit
    }

    private fun circleStatus(
        circleId: String = circle.text,
        formationId: String = formation.text,
        state: String = "pending",
        httpStatus: Int = 201,
    ) =
        json(
            httpStatus,
            """{"circleID":"$circleId","state":"$state","rosterCommitment":"${"A".repeat(43)}","rosterSize":2,""" +
                """"confirmationsReceived":${if (state == "active") 2 else 0},"formationID":"$formationId",""" +
                """"expiresAt":1796299200,"formationOutcome":"${if (state == "active") "activated" else "pending"}"}""",
        )

    /** E04: provision under the FormationID; the answer carries the Provider-assigned CircleID. */
    @Test
    fun provisionUsesTheFormationRouteAndReturnsTheAssignedCircleId() = runBlocking {
        val body = fixture("circle-provision.jcs.json")
        val transport = ok(circleStatus())
        val result = client(transport).provisionCircle(formation, Octets(body), credential)
        assertEquals(201, result.httpStatus)
        assertEquals(circle, result.status.circleId)
        assertEquals(formation, result.status.formationId)
        val sent = transport.sent.single().first
        assertEquals("PUT", sent.method)
        assertEquals("https://delivery.example/v1/formations/v9ka8LHbOyB33Xld05-LcQ", sent.targetUri)
        assertTrue(sent.body!!.toByteArray().contentEquals(body))
        assertNull(sent.header("CirclePost-Admission-Token"))
        assertTrue(sent.signatureBase.contains("\"@target-uri\": https://delivery.example/v1/formations/v9ka8LHbOyB33Xld05-LcQ\n"))
    }

    @Test
    fun formationStatusMustMatchTheFormation() = runBlocking {
        val other = "EBESExQVFhcYGRobHB0eHw"
        assertThrows<CirclePostException.InconsistentResponse> {
            runBlocking { client(ok(circleStatus(formationId = other, httpStatus = 202))).confirmActivation(formation, "{}".octets(), credential) }
        }
        // Any CircleID is accepted here; pinning and conflict are the core's decision.
        val activation = client(ok(circleStatus(circleId = other, httpStatus = 202))).confirmActivation(formation, "{}".octets(), credential)
        assertEquals(CircleId.parse(other), activation.status.circleId)
        // With the caller's pin, another CircleID is a sticky conflict.
        val conflict = assertThrows<CirclePostException.CircleIdConflict> {
            runBlocking {
                client(ok(circleStatus(circleId = other, httpStatus = 202)))
                    .confirmActivation(formation, "{}".octets(), credential, pinnedCircleId = circle)
            }
        }
        assertEquals(circle.text to other, conflict.pinned to conflict.received)
        assertTrue(!conflict.outcomeUnknown)
        val abort = ok(circleStatus(httpStatus = 200))
        client(abort).abortFormation(formation, "{}".octets(), credential)
        assertEquals("https://delivery.example/v1/formations/v9ka8LHbOyB33Xld05-LcQ/formation-abort", abort.sent.single().first.targetUri)
    }

    @Test
    fun admissionRequiredIsATrustedProblem() = runBlocking {
        val c = client(ok(problem(403, "circlepost.admission_required")))
        val p = assertThrows<CirclePostException.ProblemResponse> { runBlocking { c.provisionCircle(formation, "{}".octets(), credential) } }
        assertEquals("circlepost.admission_required", p.problem.code)
        Unit
    }

    @Test
    fun leaveReceiptMustMatchMember() = runBlocking {
        val body = fixture("leave-receipt-first.json")
        assertEquals(9_007_199_254_740_993uL, client(ok(json(200, body))).leave(circle, credential).finalHead)
        val stranger = MemberCredential(MemberId.parse("MDEyMzQ1Njc4OTo7PD0-Pw"), AuthorizationKey.generate())
        assertThrows<CirclePostException.InconsistentResponse> { runBlocking { client(ok(json(200, body))).leave(circle, stranger) } }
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
