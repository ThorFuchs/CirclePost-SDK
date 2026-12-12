package org.circle.sdk

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertDoesNotThrow
import org.junit.jupiter.api.assertThrows

class ResponseModelTest {
    @Test
    fun decodesFixtures() {
        val page = CirclePostResponse.decode(MessagePage::fromJson, fixture("message-page.json"))
        assertEquals(listOf(41uL, 42uL), page.messages.map { it.sequence })
        assertEquals(Octets.of(1, 2, 3, 4), page.messages[0].payload)
        assertEquals(47uL, page.headAtRead)
        assertTrue(page.hasMore)

        val closed = CirclePostResponse.decode(MessagePage::fromJson, fixture("message-page-closed.json"))
        assertEquals(CircleState.CLOSED, closed.stateAtRead)
        assertNotNull(closed.closedAt)

        val receipt = CirclePostResponse.decode(AppendReceipt::fromJson, fixture("append-receipt.json"))
        assertEquals(42uL, receipt.sequence)
        assertEquals(32, receipt.payloadSha256.size)

        val head = CirclePostResponse.decode(LogHead::fromJson, fixture("log-head-closed.json"))
        assertEquals(9_007_199_254_740_993uL, head.head, "beyond 2^53 kept exact as decimal string")
        assertEquals(CircleState.CLOSED, head.state)

        val leave = CirclePostResponse.decode(LeaveReceipt::fromJson, fixture("leave-receipt-first.json"))
        assertEquals(leave.departedAt + 86_400, leave.receiptExpiresAt)

        val problem = CirclePostResponse.decode(Problem::fromJson, fixture("cursor-expired.json"))
        assertEquals("circlepost.cursor_expired", problem.code)
        assertEquals(21uL, problem.retentionFloor)
    }

    @Test
    fun rejectsUnknownMembersAndInconsistentState() {
        for (text in listOf(
            """{"state":"active","head":"1","retentionFloor":"1","minimumRetentionSeconds":7776000,"extra":1}""",
            """{"state":"active","head":"1","retentionFloor":"1","minimumRetentionSeconds":7776000,"closedAt":5}""",
            """{"state":"active","head":1,"retentionFloor":"1","minimumRetentionSeconds":7776000}""",
        )) {
            assertThrows<CirclePostEncodingException>(text) { CirclePostResponse.decode(LogHead::fromJson, text.encodeToByteArray()) }
        }
    }
}

class CapabilitiesTest {
    @Test
    fun core() {
        val caps = CirclePostResponse.decode(Capabilities::fromJson, fixture("capabilities-core.json"))
        assertNull(caps.push)
        assertEquals(emptySet<String>(), caps.supportedOptionalFeatures)
        assertEquals(7_776_000L, caps.pinnedOffer.retentionSeconds)
        assertEquals(60L, caps.pinnedOffer.dataRequestsPerMemberPerMinute)
        assertEquals(100L, caps.maxLiveCircles)
        assertNull(caps.clientAdmission)
        assertNull(caps.pinnedOffer.admissionRequired)
    }

    private val admission = mapOf(
        "profile" to "circlepost-client-admission-v1",
        "required" to listOf("provision"),
        "attesters" to listOf("apple-app-attest", "enrollment-token"),
        "tokenType" to 2,
        "issuerKeys" to listOf(
            mapOf("tokenKeyID" to "eMWVLdQyS0-qVYtsosq0XRDp9yktmuRixOt-6Rp8t6s", "publicKey" to "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA", "notAfter" to 1_767_225_600L),
        ),
        "issuance" to mapOf("maxTokensPerRequest" to 8, "tokensPerCredentialPerDay" to 20, "requestsPerMinute" to 600),
        "newCirclesPerHour" to 1000,
    )

    private fun withAdmission(change: (MutableMap<String, Any?>) -> Unit = {}) = mutate("capabilities-core.json") {
        it["supportedOptionalFeatures"] = listOf("client-admission")
        val a = LinkedHashMap(admission)
        change(a)
        it["clientAdmission"] = a
    }

    /** CP-CA-001 §2: parsed and validated; required and attesters are part of the pinned offer. */
    @Test
    @Suppress("UNCHECKED_CAST")
    fun clientAdmission() {
        val caps = Capabilities.fromJson(withAdmission())
        val a = caps.clientAdmission!!
        assertEquals(listOf("provision"), a.required)
        assertEquals(setOf("apple-app-attest", "enrollment-token"), a.attesters)
        assertEquals(1, a.issuerKeys.size)
        assertEquals(1000L, a.newCirclesPerHour)
        assertEquals(listOf("provision"), caps.pinnedOffer.admissionRequired)
        assertEquals(setOf("apple-app-attest", "enrollment-token"), caps.pinnedOffer.admissionAttesters)
        assertDoesNotThrow { Capabilities.fromJson(withAdmission { it["required"] = listOf("provision", "activation") }) }

        val key2 = mapOf("tokenKeyID" to "hfkN_qHYAn4UY-XKlxolARCiDfARnSBKdCILxjUW0Vs", "publicKey" to "AQAB", "notAfter" to 1_767_225_599L)
        val cases: List<Pair<String, (MutableMap<String, Any?>) -> Unit>> = listOf(
            "profile" to { it["profile"] = "cda-client-admission-v2" },
            "required order" to { it["required"] = listOf("activation", "provision") },
            "required activation only" to { it["required"] = listOf("activation") },
            "attesters empty" to { it["attesters"] = emptyList<String>() },
            "attester unknown" to { it["attesters"] = listOf("play-integrity") },
            "attester duplicate" to { it["attesters"] = listOf("enrollment-token", "enrollment-token") },
            "token type" to { it["tokenType"] = 1 },
            "no issuer key" to { it["issuerKeys"] = emptyList<Any>() },
            "issuer keys unordered" to { it["issuerKeys"] = (it["issuerKeys"] as List<Any?>) + key2 },
            "issuer key id not SHA-256 of the key" to { it["issuerKeys"] = listOf(mapOf("tokenKeyID" to "A".repeat(43), "publicKey" to "AQAB", "notAfter" to 1)) },
            "issuer key id" to { it["issuerKeys"] = listOf(mapOf("tokenKeyID" to "A", "publicKey" to "AQAB", "notAfter" to 1)) },
            "issuer key padding" to { it["issuerKeys"] = listOf(mapOf("tokenKeyID" to "A".repeat(43), "publicKey" to "AQAB=", "notAfter" to 1)) },
            "issuance zero" to { it["issuance"] = mapOf("maxTokensPerRequest" to 0, "tokensPerCredentialPerDay" to 20, "requestsPerMinute" to 600) },
            "issuance unknown" to { it["issuance"] = (it["issuance"] as Map<String, Any?>) + ("burst" to 1) },
            "new circles" to { it["newCirclesPerHour"] = 0 },
            "unknown member" to { it["extra"] = true },
        )
        for ((label, change) in cases) {
            assertThrows<CirclePostEncodingException>(label) { Capabilities.fromJson(withAdmission(change)) }
        }
        // Object and optional feature name are coupled.
        assertThrows<CirclePostEncodingException>("object without feature") {
            Capabilities.fromJson(mutate("capabilities-core.json") { it["clientAdmission"] = admission })
        }
        assertThrows<CirclePostEncodingException>("feature without object") {
            Capabilities.fromJson(mutate("capabilities-core.json") { it["supportedOptionalFeatures"] = listOf("client-admission") })
        }
    }

    @Test
    fun push() {
        val caps = CirclePostResponse.decode(Capabilities::fromJson, fixture("capabilities-push.json"))
        assertEquals(setOf("apns", "fcm"), caps.push?.platforms)
        assertEquals(setOf("generic-alert", "background-wakeup"), caps.push?.modes)
    }

    @Test
    @Suppress("UNCHECKED_CAST")
    fun incompatibleOffersAreRejected() {
        fun limits(o: MutableMap<String, Any?>, key: String, value: Any) { o.child("limits")[key] = value }
        fun retention(o: MutableMap<String, Any?>, key: String, value: Any) { o.child("retention")[key] = value }
        val cases: List<Pair<String, (MutableMap<String, Any?>) -> Unit>> = listOf(
            "older edition" to { it["version"] = "0.1.0-draft.19" },
            "release edition" to { it["version"] = "1.0.0" },
            "fixed limit" to { limits(it, "maxMembers", 9) },
            "page size" to { limits(it, "maxPageSize", 200) },
            "retention too short" to {
                limits(it, "minimumRetentionSeconds", 86_460); retention(it, "minimumSeconds", 86_460); retention(it, "maximumSeconds", 86_460)
            },
            "retention mismatch" to { retention(it, "maximumSeconds", 86_461) },
            "first admission" to { retention(it, "firstAdmissionSeconds", 3_600) },
            "rate envelope" to {
                limits(it, "dataRequestsPerMemberPerMinute", 187_649_984_473_769L)
                limits(it, "controlRequestsPerMemberPerMinute", 187_649_984_473_769L)
            },
            "unknown limit" to { limits(it, "maxCircles", 1) },
            "welcome" to { it["welcomeDelivery"] = mapOf("supported" to true) },
            "missing core feature" to { it["supportedCoreFeatures"] = (it["supportedCoreFeatures"] as List<Any?>).dropLast(1) },
            "receipt feature" to { it["supportedOptionalFeatures"] = listOf("read-receipts") },
            "optional overlaps core" to { it["supportedOptionalFeatures"] = listOf("ordered-log") },
            "push name without push" to { it["supportedOptionalFeatures"] = listOf("push") },
            "negative push with fields" to { it["push"] = mapOf("supported" to false, "modes" to listOf("generic-alert")) },
            "formation profile" to { it["formationProfiles"] = listOf("cda-formation-v0") },
            "draft.20 edition" to { it["version"] = "0.1.0-draft.20" },
            "draft.21 edition" to { it["version"] = "0.1.0-draft.21" },
            "draft.20 lifetime ceiling" to { it.child("namespaceCapacity")["maxLifetimeCircleIDs"] = 1000 },
            "namespace" to { it["namespaceCapacity"] = mapOf("maxLiveCircles" to 0) },
            "deliveryReceipts" to { it["deliveryReceipts"] = mapOf("supported" to false) },
        )
        for ((label, change) in cases) {
            assertThrows<CirclePostEncodingException>(label) { Capabilities.fromJson(mutate("capabilities-core.json", change)) }
        }
        // Positive Push without the `push` optional name is also incompatible.
        assertThrows<CirclePostEncodingException> {
            Capabilities.fromJson(mutate("capabilities-push.json") { it["supportedOptionalFeatures"] = emptyList<String>() })
        }
        assertThrows<CirclePostEncodingException>("duplicate platform") {
            Capabilities.fromJson(mutate("capabilities-push.json") { it.child("push")["platforms"] = listOf("apns", "apns") })
        }
        // An unknown, non-prohibited optional feature may be ignored.
        assertDoesNotThrow {
            Capabilities.fromJson(mutate("capabilities-core.json") { it["supportedOptionalFeatures"] = listOf("future-thing") })
        }
    }
}

class FormationModelTest {
    private fun object_(base: Map<String, Any?>, change: (MutableMap<String, Any?>) -> Unit): JsonValue {
        val o = LinkedHashMap(base)
        change(o)
        return StrictJson.parse(Jcs.canonicalize(o.toJsonValue()))
    }

    @Test
    fun circleStatus() {
        val valid = mapOf(
            "circleID" to "AAECAwQFBgcICQoLDA0ODw", "state" to "pending", "rosterCommitment" to "A".repeat(43),
            "rosterSize" to 3, "confirmationsReceived" to 1, "formationID" to "EBESExQVFhcYGRobHB0eHw",
            "expiresAt" to 1_796_126_400L, "formationOutcome" to "pending",
        )
        fun status(change: (MutableMap<String, Any?>) -> Unit = {}) = CircleStatus.fromJson(object_(valid, change))
        assertEquals(32, status().rosterCommitment.size)
        assertDoesNotThrow { status { it["state"] = "closed"; it["formationOutcome"] = "expired" } }
        assertThrows<CirclePostEncodingException>("active must be activated") { status { it["state"] = "active" } }
        assertThrows<CirclePostEncodingException>("closed cannot be pending") { status { it["state"] = "closed" } }
        assertThrows<CirclePostEncodingException> { status { it["rosterSize"] = 1 } }
        assertThrows<CirclePostEncodingException> { status { it["confirmationsReceived"] = 4 } }
        assertThrows<CirclePostEncodingException>("noncanonical") { status { it["rosterCommitment"] = "A".repeat(42) + "B" } }
    }

    @Test
    fun rotationStatus() {
        val base = mapOf(
            "memberID" to "EBESExQVFhcYGRobHB0eHw", "oldKeyID" to "AAECAwQFBgcICQoLDA0ODw", "newKeyID" to "MDEyMzQ1Njc4OTo7PD0-Pw",
            "state" to "confirmed", "createdAt" to "2026-11-30T12:00:00Z", "expiresAt" to "2026-11-30T12:05:00Z",
            "confirmedAt" to "2026-11-30T12:02:00Z",
        )
        fun status(change: (MutableMap<String, Any?>) -> Unit = {}) = AuthorizationKeyRotationStatus.fromJson(object_(base, change))
        assertEquals(AuthorizationKeyRotationStatus.State.CONFIRMED, status().state)
        assertThrows<CirclePostEncodingException>("confirmed requires confirmedAt") { status { it.remove("confirmedAt") } }
        assertThrows<CirclePostEncodingException>("pending forbids confirmedAt") { status { it["state"] = "pending" } }
        assertThrows<CirclePostEncodingException>("impossible date") { status { it["createdAt"] = "2026-02-30T12:00:00Z" } }
    }

    @Test
    fun utcTimestamp() {
        assertEquals(0L, UtcTimestamp.unixSeconds("1970-01-01T00:00:00Z"))
        assertEquals(1_796_040_000L, UtcTimestamp.unixSeconds("2026-11-30T12:00:00Z"))
        assertEquals(253_402_300_799L, UtcTimestamp.unixSeconds("9999-12-31T23:59:59Z"))
        assertEquals(1_709_164_800L, UtcTimestamp.unixSeconds("2024-02-29T00:00:00Z"))
        for (bad in listOf(
            "2023-02-29T00:00:00Z", "2100-02-29T00:00:00Z", "2026-12-09T24:00:00Z", "2026-12-09T23:59:60Z",
            "2026-12-09t10:00:00Z", "2026-12-09T10:00:00+00:00", "2026-12-09T10:00:00.5Z", "1969-12-31T23:59:59Z",
            "2026-13-01T00:00:00Z", "2026-04-31T00:00:00Z",
        )) {
            assertNull(UtcTimestamp.unixSeconds(bad), bad)
        }
    }
}
