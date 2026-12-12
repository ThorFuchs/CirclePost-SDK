package org.circle.sdk

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Assertions.fail
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertDoesNotThrow
import org.junit.jupiter.api.assertThrows

class ValidatorTest {
    private val circle = CircleId.parse("AAECAwQFBgcICQoLDA0ODw")
    private val head = CirclePostOperation.GetCircleHead(circle)
    private val fetch = CirclePostOperation.FetchMessages(circle, 12uL)
    private val append = CirclePostOperation.AppendMessage(circle, 41uL, MessageId.parse("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA"), Octets.of(1))

    private fun assertUntrusted(response: HttpResponse, op: CirclePostOperation, message: String) {
        val e = assertThrows<CirclePostException>(message) { ResponseValidator.validate(response, op) }
        assertTrue(e is CirclePostException.UntrustedResponse, "$message: expected untrusted, got $e")
        assertTrue(e.outcomeUnknown, message)
    }

    private fun problemOf(response: HttpResponse, op: CirclePostOperation): CirclePostException.ProblemResponse {
        try {
            ResponseValidator.validate(response, op)
        } catch (e: CirclePostException.ProblemResponse) {
            return e
        }
        fail<Unit>("expected problem")
        error("unreachable")
    }

    @Test
    fun success() {
        val body = fixture("log-head-closed.json")
        val v = ResponseValidator.validate(json(200, body), head)
        assertEquals(200, v.status)
        assertDoesNotThrow { LogHead.fromJson(v.body!!) }
        // Header names are case-insensitive; the directive is compared case-insensitively.
        val mixed = HttpResponse(200, mapOf("cache-control" to "No-Store", "CONTENT-TYPE" to "application/json"), Octets(body))
        assertDoesNotThrow { ResponseValidator.validate(mixed, head) }
    }

    @Test
    fun bodylessSuccess() {
        val unregister = CirclePostOperation.UnregisterPushSubscription(circle, circle)
        val ok = HttpResponse(204, mapOf("Cache-Control" to "no-store"), Octets.EMPTY)
        assertNull(ResponseValidator.validate(ok, unregister).body)
        assertUntrusted(HttpResponse(204, mapOf("Cache-Control" to "no-store"), "x".octets()), unregister, "body on 204")
    }

    @Test
    fun cacheContract() {
        val body = fixture("log-head-closed.json")
        assertUntrusted(HttpResponse(200, mapOf("Content-Type" to "application/json"), Octets(body)), head, "missing no-store")
        assertUntrusted(json(200, body, extra = mapOf("Cache-Control" to "max-age=60")), head, "cacheable")
        val duplicate = HttpResponse(
            200,
            listOf(HeaderField("Cache-Control", "no-store"), HeaderField("cache-control", "no-store"), HeaderField("Content-Type", "application/json")),
            Octets(body),
        )
        assertUntrusted(duplicate, head, "combined duplicate")
        assertUntrusted(json(200, body, extra = mapOf("Content-Encoding" to "gzip")), head, "content coding")
    }

    @Test
    fun statusAndMediaContract() {
        val body = fixture("log-head-closed.json")
        assertUntrusted(json(302, "", extra = mapOf("Location" to "https://elsewhere.example/")), head, "redirect")
        assertUntrusted(json(201, body), head, "status not in contract for Head")
        assertUntrusted(json(304, ""), head, "conditional")
        assertUntrusted(json(200, body, media = "application/json; charset=utf-8"), head, "media parameters")
        assertUntrusted(json(200, body, media = "text/html"), head, "media type")
        assertUntrusted(json(200, """{"state":"closed","state":"active"}"""), head, "duplicate member")
        assertUntrusted(json(200, ByteArray(16_385)), head, "oversize")
    }

    @Test
    fun problemContract() {
        val p = problemOf(problem(404, "circlepost.resource_not_found"), head)
        assertEquals("circlepost.resource_not_found", p.problem.code)
        assertNull(p.retryAfterSeconds)
        assertEquals(false, p.outcomeUnknown)
        assertUntrusted(problem(404, "circlepost.circle_closed"), head, "code not allowed for status")
        assertUntrusted(problem(409, "circlepost.head_changed"), head, "status not allowed for Head")
        assertUntrusted(
            json(404, """{"type":"about:blank","title":"t","status":400,"code":"circlepost.resource_not_found"}""", "application/problem+json"),
            head, "status mismatch",
        )
        assertUntrusted(problem(404, "circlepost.resource_not_found", fields = ""","unknown":1"""), head, "unknown member")
        assertUntrusted(problem(404, "circlepost.resource_not_found", fields = ""","head":"4""""), head, "cursor field on other code")
        assertUntrusted(
            json(404, """{"type":"about:blank","title":"t","status":404,"code":"circlepost.resource_not_found"}"""),
            head, "problem with application/json",
        )
        assertEquals("circlepost.head_changed", problemOf(problem(409, "circlepost.head_changed"), append).problem.code)
    }

    @Test
    fun cursorExpired() {
        val body = fixture("cursor-expired.json")
        val p = problemOf(json(410, body, "application/problem+json"), fetch).problem
        assertTrue(p.isCursorExpired)
        assertEquals(12uL, p.requestedCursor)
        assertEquals(21uL, p.retentionFloor)
        assertEquals(47uL, p.head)
        assertUntrusted(json(410, body, "application/problem+json"), append, "cursor_expired not allowed for Append")
        assertUntrusted(problem(410, "circlepost.cursor_expired", fields = ""","requestedCursor":"12""""), fetch, "partial cursor fields")
    }

    @Test
    fun challenge() {
        val challenge = mapOf("WWW-Authenticate" to """CirclePost-Signature realm="circlepost-v1"""")
        assertEquals(401, problemOf(problem(401, "circlepost.authentication_failed", challenge), head).problem.status)
        assertDoesNotThrow {
            problemOf(problem(401, "circlepost.nonce_replayed", mapOf("WWW-Authenticate" to """circlepost-signature realm="circlepost-v1"""")), head)
        }
        assertUntrusted(problem(401, "circlepost.authentication_failed"), head, "401 without challenge")
        assertUntrusted(problem(401, "circlepost.authentication_failed", mapOf("WWW-Authenticate" to "Bearer")), head, "bearer")
        assertUntrusted(
            problem(401, "circlepost.authentication_failed", mapOf("WWW-Authenticate" to """CirclePost-Signature realm="other"""")), head, "realm",
        )
        assertUntrusted(
            problem(401, "circlepost.authentication_failed", mapOf("WWW-Authenticate" to """CirclePost-Signature realm="circlepost-v1", Basic""")),
            head, "two challenges",
        )
        assertUntrusted(problem(403, "circlepost.member_not_authorized", challenge), head, "challenge on 403")
    }

    @Test
    fun retryAfter() {
        assertEquals(17uL, problemOf(problem(429, "circlepost.rate_limited", mapOf("Retry-After" to "17")), head).retryAfterSeconds)
        assertEquals(3600uL, problemOf(problem(429, "circlepost.circle_capacity", mapOf("Retry-After" to "3600")), append).retryAfterSeconds)
        for (bad in listOf("0", "07", "1.5", "Wed, 09 Dec 2026 10:00:00 GMT", " 5")) {
            assertUntrusted(problem(429, "circlepost.rate_limited", mapOf("Retry-After" to bad)), head, "Retry-After $bad")
        }
        assertUntrusted(problem(429, "circlepost.rate_limited"), head, "429 without Retry-After")
        assertNull(problemOf(problem(503, "circlepost.delivery_service_unavailable"), head).retryAfterSeconds)
        assertEquals(30uL, problemOf(problem(503, "circlepost.delivery_service_unavailable", mapOf("Retry-After" to "30")), head).retryAfterSeconds)
        assertUntrusted(problem(503, "circlepost.delivery_service_unavailable", mapOf("Retry-After" to "0")), head, "503 zero")
    }

    @Test
    fun responseLimits() {
        assertEquals(1_048_576, ResponseValidator.responseLimit(fetch))
        assertEquals(16_384, ResponseValidator.responseLimit(head))
        assertEquals(16_384, ResponseValidator.responseLimit(append))
    }
}

class WireContractTest {
    private fun JsonValue?.str(): String? = (this as? JsonValue.Str)?.value

    private val allOperations: List<CirclePostOperation> = run {
        val c = CircleId.parse("AAECAwQFBgcICQoLDA0ODw")
        val f = FormationId.parse("v9ka8LHbOyB33Xld05-LcQ")
        val m = MemberId.parse("EBESExQVFhcYGRobHB0eHw")
        val k = KeyId.parse("MDEyMzQ1Njc4OTo7PD0-Pw")
        val id = MessageId.parse("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA")
        val empty = "{}".octets()
        listOf(
            CirclePostOperation.GetCapabilities, CirclePostOperation.ProvisionCircle(f, empty), CirclePostOperation.ConfirmCircleActivation(f, empty),
            CirclePostOperation.GetCircleHead(c), CirclePostOperation.AppendMessage(c, 0uL, id, Octets.of(1)),
            CirclePostOperation.FetchMessages(c, 0uL), CirclePostOperation.LeaveCircle(c),
            CirclePostOperation.RegisterPushSubscription(c, k, empty), CirclePostOperation.UnregisterPushSubscription(c, k),
            CirclePostOperation.RegisterAuthorizationKeyRotation(c, m, k, empty),
            CirclePostOperation.ConfirmAuthorizationKeyRotation(c, m, k), CirclePostOperation.AbortCircleFormation(f, empty),
            CirclePostOperation.IssueAdmissionTokens(empty),
        )
    }

    /** The generated table equals the draft.23 wire-contract.json fixture exactly. */
    @Test
    fun generatedTableMatchesFixture() {
        val json = StrictJson.parse(fixture("wire-contract.json"))
        assertEquals(WireContract.EDITION, json["edition"].str())
        assertEquals(CirclePostEdition.CURRENT, json["edition"].str())
        assertEquals(JsonValue.Integer(WireContract.MAX_PAGE_RESPONSE_BYTES.toLong()), json["maxPageResponseBytes"])
        assertEquals(JsonValue.Integer(WireContract.MAX_OTHER_RESPONSE_BYTES.toLong()), json["maxOtherResponseBytes"])
        assertEquals(JsonValue.Integer(WireContract.MAX_RESPONSE_HEADER_BYTES.toLong()), json["maxResponseHeaderBytes"])
        assertEquals(JsonValue.Arr(WireContract.requiredCoreFeatures.map(JsonValue::Str)), json["requiredCoreFeatures"])
        val ops = (json["operations"] as JsonValue.Arr).items
        // 12 Core/Push operations plus the optional client admission issuance (CP-CA-001).
        assertEquals(13, ops.size)
        assertEquals(13, WireContract.operations.size)
        for (op in ops) {
            val id = op["id"].str()!!
            val c = WireContract.operations.getValue(id)
            assertEquals(c.method, op["method"].str())
            assertEquals(c.path, op["path"].str())
            assertEquals(c.requestMedia, op["request"]!!["media"].str())
            val responses = (op["responses"] as JsonValue.Obj).members
            assertEquals(c.responses.keys, responses.keys.map(String::toInt).toSet(), id)
            for ((status, r) in responses) {
                val expected = c.responses.getValue(status.toInt())
                assertEquals(expected.media, r["media"].str(), "$id $status")
                assertEquals(expected.schema, r["schema"].str(), "$id $status")
                assertEquals(expected.codes, (r["codes"] as JsonValue.Arr).items.map { it.str()!! }.toSet())
            }
        }
    }

    @Test
    fun operationsMapToContract() {
        // Client admission token issuance is not implemented (CP-CA-001 is optional).
        assertEquals(WireContract.operations.keys, allOperations.map { it.operationId }.toSet())
        for (op in allOperations) {
            assertEquals(op.contract.method, op.method, op.operationId)
            assertEquals(op.contract.requestMedia, op.content.mediaType, op.operationId)
            // The concrete target instantiates the contract's path template.
            val template = op.contract.path.replace(Regex("\\{[A-Za-z]+\\}"), "[A-Za-z0-9_-]{22}")
            assertTrue(Regex(template).matches(op.target().path), op.operationId)
        }
    }

    /** E04: the three formation operations are addressed by FormationID, all others by CircleID. */
    @Test
    fun formationRoutesUseTheFormationId() {
        val f = FormationId.parse("v9ka8LHbOyB33Xld05-LcQ")
        val body = "{}".octets()
        assertEquals("/v1/formations/v9ka8LHbOyB33Xld05-LcQ", CirclePostOperation.ProvisionCircle(f, body).target().path)
        assertEquals("/v1/formations/v9ka8LHbOyB33Xld05-LcQ/activation", CirclePostOperation.ConfirmCircleActivation(f, body).target().path)
        assertEquals("/v1/formations/v9ka8LHbOyB33Xld05-LcQ/formation-abort", CirclePostOperation.AbortCircleFormation(f, body).target().path)
        for (op in allOperations) {
            val formation = op is CirclePostOperation.ProvisionCircle || op is CirclePostOperation.ConfirmCircleActivation ||
                op is CirclePostOperation.AbortCircleFormation
            if (op != CirclePostOperation.GetCapabilities && op !is CirclePostOperation.IssueAdmissionTokens) {
                assertEquals(formation, op.contract.path.startsWith("/v1/formations/{formationID}"), op.operationId)
                assertEquals(!formation, op.contract.path.startsWith("/v1/circles/{circleID}"), op.operationId)
            }
        }
    }
}
