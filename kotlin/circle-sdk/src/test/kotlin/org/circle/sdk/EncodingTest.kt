package org.circle.sdk

import org.junit.jupiter.api.Assertions.assertArrayEquals
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertDoesNotThrow
import org.junit.jupiter.api.assertThrows

class EncodingTest {
    @Test
    fun base64UrlCanonical() {
        assertEquals("-_8", Base64Url.encode(byteArrayOf(0xFB.toByte(), 0xFF.toByte())))
        assertEquals(Octets.of(0xFB, 0xFF), Base64Url.decodeCanonical("-_8"))
        assertNull(Base64Url.decodeCanonical("-_8="), "padding")
        assertNull(Base64Url.decodeCanonical("-_9"), "nonzero trailing bits")
        assertNull(Base64Url.decodeCanonical("+/8"), "standard alphabet")
        assertNull(Base64Url.decodeCanonical("A"), "impossible length")
    }

    @Test
    fun identifier16() {
        val id = Identifier16.parse("TRjm85alm3_OKH87tozdHg")
        assertEquals(16, id.bytes.size)
        assertThrows<CirclePostEncodingException> { Identifier16.parse("TRjm85alm3_OKH87tozdHh") }
        assertThrows<CirclePostEncodingException> { Identifier16.parse("TRjm85alm3_OKH87tozdH") }
        assertEquals(22, Identifier16.random().text.length)
        assertNotEquals(Identifier16.random(), Identifier16.random())
    }

    @Test
    fun canonicalDecimal() {
        assertEquals(0uL, CanonicalDecimal.parse("0"))
        assertEquals(ULong.MAX_VALUE, CanonicalDecimal.parse("18446744073709551615"))
        for (bad in listOf("", "01", "+1", "-1", " 1", "1.0", "18446744073709551616", "1e3")) {
            assertThrows<CirclePostEncodingException>(bad) { CanonicalDecimal.parse(bad) }
        }
    }

    @Test
    fun messageId() {
        val id = MessageId.parse("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA")
        assertEquals(1_796_040_000L, id.issuedAt)
        assertEquals("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA", id.text)
        for (bad in listOf(
            "m2.1.AAAAAAAAAAAAAAAAAAAAAA", "m1.01.AAAAAAAAAAAAAAAAAAAAAA",
            "m1.1000000000000.AAAAAAAAAAAAAAAAAAAAAA", "m1.1.AAAAAAAAAAAAAAAAAAAAAB",
        )) {
            assertThrows<CirclePostEncodingException>(bad) { MessageId.parse(bad) }
        }
    }

    @Test
    fun canonicalTargetGrammar() {
        assertEquals("/v1/circles/abc_-1/messages?after=0&limit=5", CanonicalTarget("/v1/circles/abc_-1/messages", "after=0&limit=5").originForm)
        for (bad in listOf("v1/x", "/", "/v1//x", "/v1/x/", "/v1/./x", "/v1/%41", "/v1/x y", "/v1/ä", "/v1\\x")) {
            assertThrows<CirclePostEncodingException>(bad) { CanonicalTarget(bad) }
        }
        assertThrows<CirclePostEncodingException> { CanonicalTarget("/v1/x", "") }
        assertThrows<CirclePostEncodingException> { CanonicalTarget("/v1/x", "a=b?c") }
        assertThrows<CirclePostEncodingException> { CanonicalTarget("/v1/x", "a=%20") }
    }

    @Test
    fun deliveryOrigin() {
        assertDoesNotThrow { DeliveryOrigin("https://delivery.example") }
        assertDoesNotThrow { DeliveryOrigin("https://delivery.example:8443") }
        for (bad in listOf(
            "http://delivery.example", "https://Delivery.example", "https://delivery.example/", "https://delivery.example:443",
            "https://delivery.example:08443", "https://user@delivery.example", "https://",
        )) {
            assertThrows<CirclePostEncodingException>(bad) { DeliveryOrigin(bad) }
        }
    }

    @Test
    fun operationTargets() {
        val c = CircleId.parse("TRjm85alm3_OKH87tozdHg")
        val f = FormationId.parse("v9ka8LHbOyB33Xld05-LcQ")
        val m = MemberId.parse("mHqOP0UDsBs9coPXk4yuyA")
        val k = KeyId.parse("0bnwbok6fz9vBeKOnjKjXQ")
        val empty = "{}".octets()
        val cases = listOf(
            Triple(CirclePostOperation.GetCapabilities, "GET", "/v1/capabilities"),
            Triple(CirclePostOperation.ProvisionCircle(f, empty), "PUT", "/v1/formations/$f"),
            Triple(CirclePostOperation.ConfirmCircleActivation(f, empty), "POST", "/v1/formations/$f/activation"),
            Triple(CirclePostOperation.GetCircleHead(c), "GET", "/v1/circles/$c/head"),
            Triple(CirclePostOperation.FetchMessages(c, 0uL), "GET", "/v1/circles/$c/messages?after=0"),
            Triple(CirclePostOperation.FetchMessages(c, 41uL, 100uL), "GET", "/v1/circles/$c/messages?after=41&limit=100"),
            Triple(CirclePostOperation.LeaveCircle(c), "POST", "/v1/circles/$c/leave"),
            Triple(CirclePostOperation.UnregisterPushSubscription(c, k), "DELETE", "/v1/circles/$c/push-subscriptions/$k"),
            Triple(CirclePostOperation.RegisterAuthorizationKeyRotation(c, m, k, empty), "PUT", "/v1/circles/$c/members/$m/authorization-key-rotations/$k"),
            Triple(CirclePostOperation.ConfirmAuthorizationKeyRotation(c, m, k), "POST", "/v1/circles/$c/members/$m/authorization-key-rotations/$k/confirm"),
            Triple(CirclePostOperation.AbortCircleFormation(f, empty), "POST", "/v1/formations/$f/formation-abort"),
        )
        for ((op, method, target) in cases) {
            assertEquals(method, op.method)
            assertEquals(target, op.target().originForm)
        }
        assertThrows<CirclePostEncodingException> { CirclePostOperation.FetchMessages(c, 0uL, 0uL).target() }
    }
}

class JsonTest {
    @Test
    fun jcsFixtureIsFixedPoint() {
        var bytes = fixture("circle-provision.jcs.json")
        if (bytes.last() == 0x0A.toByte()) bytes = bytes.copyOf(bytes.size - 1)
        assertArrayEquals(bytes, Jcs.canonicalize(bytes))
    }

    @Test
    fun jcsOfTheProvisionFixtureEqualsItsCanonicalForm() {
        var expected = fixture("circle-provision.jcs.json")
        if (expected.last() == 0x0A.toByte()) expected = expected.copyOf(expected.size - 1)
        assertArrayEquals(expected, Jcs.canonicalize(fixture("circle-provision.json")))
    }

    @Test
    fun jcsOrderingAndEscaping() {
        // RFC 8785 §3.2.3 sorting is by UTF-16 code units.
        val input = """{"\u20ac":1,"\r":2,"\ud83d\ude00":3,"1":4,"a":"\u000f\"\\/é"}"""
        val expected = "{\"\\r\":2,\"1\":4,\"a\":\"\\u000f\\\"\\\\/é\",\"€\":1,\"😀\":3}"
        assertEquals(expected, Jcs.canonicalize(input.encodeToByteArray()).decodeToString())
    }

    @Test
    fun strictParserRejections() {
        val bad = listOf(
            """{"a":1,"a":2}""", """{"a":1.0}""", """{"a":-1}""", """{"a":01}""", """{"a":9007199254740992}""",
            """{"a":"\ud800"}""", """{"a":"\udc00"}""", "\uFEFF{}", """{"a":1} x""", """{"a":"x""",
            "[".repeat(17) + "]".repeat(17),
        )
        for (text in bad) assertThrows<CirclePostEncodingException>(text) { StrictJson.parse(text) }
        assertDoesNotThrow { StrictJson.parse("[".repeat(16) + "]".repeat(16)) }
        assertEquals(JsonValue.Integer(JsonValue.MAX_SAFE_INTEGER), StrictJson.parse("9007199254740991"))
    }

    @Test
    fun utf8WellFormednessMatchesRfc3629() {
        fun b(vararg v: Int) = ByteArray(v.size) { v[it].toByte() }
        val valid = listOf(
            b(), b(0x7F), b(0xC2, 0x80), b(0xE0, 0xA0, 0x80), b(0xED, 0x9F, 0xBF), b(0xEE, 0x80, 0x80),
            b(0xF0, 0x90, 0x80, 0x80), b(0xF4, 0x8F, 0xBF, 0xBF), "é€😀".encodeToByteArray(),
        )
        val invalid = listOf(
            b(0x80), b(0xC0, 0x80), b(0xC1, 0xBF), b(0xE0, 0x80, 0x80), b(0xED, 0xA0, 0x80),
            b(0xF0, 0x80, 0x80, 0x80), b(0xF4, 0x90, 0x80, 0x80), b(0xF5, 0x80, 0x80, 0x80),
            b(0xFF), b(0xC2), b(0xE1, 0x80), b(0xF1, 0x80, 0x80), b(0xE1, 0x80, 0x41), b(0xC2, 0xC2),
        )
        for (x in valid) assertTrue(isWellFormedUtf8(x), x.contentToString())
        for (x in invalid) assertFalse(isWellFormedUtf8(x), x.contentToString())
        // Agreement with the JDK's strict decoder over a grid of 1- to 4-byte sequences.
        val decoder = Charsets.UTF_8.newDecoder()
        fun jdk(bytes: ByteArray) = runCatching { decoder.decode(java.nio.ByteBuffer.wrap(bytes)) }.isSuccess
        for (a in 0x70..0xFF) {
            for (bb in 0x70..0xFF step 7) {
                for (c in listOf(0x41, 0x80, 0x9F, 0xA0, 0xBF, 0xC0)) {
                    for (seq in listOf(b(a), b(a, bb), b(a, bb, c), b(a, bb, c, 0x80))) {
                        assertEquals(jdk(seq), isWellFormedUtf8(seq), seq.contentToString())
                    }
                }
            }
        }
    }
}
