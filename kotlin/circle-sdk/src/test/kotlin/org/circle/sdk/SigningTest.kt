package org.circle.sdk

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import java.util.Base64

class SigningTest {
    private fun JsonValue?.str(): String = (this as JsonValue.Str).value

    /** CDA protocol/fixtures/http-signature-request.json (RFC 8032 test seed #1). */
    @Test
    fun reproducesSpecificationSignatureVector() {
        val vector = StrictJson.parse(fixture("http-signature-request.json"))
        val scope = vector["circleScope"]!!
        val request = vector["request"]!!
        val headers = request["headers"]!!

        val key = AuthorizationKey.fromRaw(KeyId.parse(scope["keyID"].str()), hex(vector["testPrivateSeedHex"].str()))
        assertEquals(vector["publicKeyRawBase64url"].str(), key.publicKeyBase64Url)

        val signed = RequestSigner("cda").sign(
            method = request["method"].str(),
            targetUri = request["targetURI"].str(),
            memberId = headers["CDA-Member-ID"].str(),
            content = RequestContent.OctetStream(Octets(hex(request["contentBytesHex"].str()))),
            messageId = headers["CDA-Message-ID"].str(),
            key = key,
            created = 1_796_040_000,
            expires = 1_796_040_300,
            nonce = SignatureNonce.parse("EBESExQVFhcYGRobHB0eHw"),
        )

        assertEquals(vector["signatureBase"].str(), signed.signatureBase)
        for (name in listOf("CDA-Member-ID", "Content-Type", "Content-Digest", "CDA-Message-ID", "Signature-Input")) {
            assertEquals(headers[name].str(), signed.header(name), name)
        }
        assertEquals("no-store, no-cache", signed.header("Cache-Control"))
        assertNull(signed.header("Content-Encoding"))

        // RFC 8032 Ed25519 is deterministic: the exact specification signature.
        assertEquals(headers["Signature"].str(), signed.header("Signature"))
        val expected = Base64.getDecoder().decode(vector["signatureValueBase64"].str())
        assertTrue(AuthorizationKey.verify(key.publicKey.toByteArray(), signed.signatureBase.encodeToByteArray(), expected))
    }

    @Test
    fun bodylessRequestCoversOnlyBaseComponents() {
        val circle = CircleId.parse("TRjm85alm3_OKH87tozdHg")
        val member = MemberId.parse("mHqOP0UDsBs9coPXk4yuyA")
        val signed = RequestSigner().sign(
            CdaOperation.GetCircleHead(circle), ProviderOrigin("https://provider.example"),
            member, AuthorizationKey.generate(), now = 1_796_040_000,
        )
        assertEquals("GET", signed.method)
        assertEquals("https://provider.example/v1/circles/TRjm85alm3_OKH87tozdHg/head", signed.targetUri)
        assertNull(signed.body)
        assertNull(signed.header("Content-Digest"))
        assertNull(signed.header("Content-Type"))
        val input = signed.header("Signature-Input")!!
        assertTrue(input.startsWith("cda=(\"@method\" \"@target-uri\" \"cda-member-id\");created=1796040000;expires=1796040300;keyid=\""))
        assertTrue(input.endsWith(";tag=\"cda-v1\""))
        assertFalse(input.contains("alg="))
    }

    @Test
    fun appendCoversDigestTypeAndMessageId() {
        val circle = CircleId.parse("TRjm85alm3_OKH87tozdHg")
        val member = MemberId.parse("mHqOP0UDsBs9coPXk4yuyA")
        val id = MessageId(1_796_040_000)
        val signed = RequestSigner().sign(
            CdaOperation.AppendMessage(circle, 41uL, id, Octets.of(1, 2, 3, 4)),
            ProviderOrigin("https://provider.example"), member, AuthorizationKey.generate(), now = 1_796_040_000,
        )
        assertEquals("https://provider.example/v1/circles/TRjm85alm3_OKH87tozdHg/messages?atHead=41", signed.targetUri)
        assertEquals("sha-256=:n2SnR+G5fxMfq7a0Rylsm28CAeefs8U1bmx36JtqgGo=:", signed.header("Content-Digest"))
        assertEquals(id.text, signed.header("CDA-Message-ID"))
        assertTrue(signed.signatureBase.contains("\"cda-message-id\": ${id.text}\n\"@signature-params\": "))
        // No security field value may contain a comma (CDA-D14 duplicate detection).
        for ((name, value) in signed.headers) if (name != "Cache-Control") assertFalse(value.contains(","), name)
    }

    @Test
    fun rejectsLifetimeOutsideProfileAndBadMemberIds() {
        val key = AuthorizationKey.generate()
        fun sign(created: Long, expires: Long, member: String = "m") = RequestSigner().sign(
            "GET", "https://p.example/v1/capabilities", member, RequestContent.None, null, key, created, expires,
            Identifier16.random(),
        )
        assertThrows<SigningException.InvalidLifetime> { sign(100, 401) }
        assertThrows<SigningException.InvalidLifetime> { sign(100, 100) }
        for (bad in listOf("", "a,b", "a b", "ä")) assertThrows<SigningException.InvalidMemberId>(bad) { sign(100, 400, bad) }
    }

    @Test
    fun storageRepresentationRoundTrips() {
        val key = AuthorizationKey.generate()
        val stored = key.storageRepresentation
        assertEquals(54, stored.size)
        val restored = AuthorizationKey.fromStorage(stored)
        assertEquals(key.keyId, restored.keyId)
        assertEquals(key.publicKey, restored.publicKey)
        assertThrows<AuthorizationKeyStoreException> { AuthorizationKey.fromStorage(stored.copyOf(53)) }
        assertThrows<AuthorizationKeyStoreException> { AuthorizationKey.fromStorage(ByteArray(54)) }

        val store = InMemoryAuthorizationKeyStore()
        val circle = CircleId.random()
        store.save(key, circle, AuthorizationKeySlot.PENDING)
        assertNull(store.load(circle, AuthorizationKeySlot.ACTIVE))
        assertEquals(key.publicKey, store.load(circle, AuthorizationKeySlot.PENDING)?.publicKey)
        store.delete(circle, AuthorizationKeySlot.PENDING)
        store.delete(circle, AuthorizationKeySlot.PENDING)
        assertNull(store.load(circle, AuthorizationKeySlot.PENDING))
    }
}
