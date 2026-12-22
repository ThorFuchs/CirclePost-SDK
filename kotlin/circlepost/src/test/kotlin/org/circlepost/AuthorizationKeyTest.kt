package org.circlepost

import java.util.Base64
import kotlinx.coroutines.runBlocking
import org.junit.jupiter.api.Assertions.assertArrayEquals
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows

class AuthorizationKeyTest {
    private fun JsonValue?.str(): String = (this as JsonValue.Str).value

    /**
     * CirclePost-Spec test-vectors/fixtures/http-signature-request.json (RFC
     * 8032 test seed #1): the Kotlin key signs the vector's signature base to
     * the exact specification signature. That the core builds this base is
     * tested in rust/circlepost-core.
     */
    @Test
    fun reproducesSpecificationSignatureVector() {
        val vector = StrictJson.parse(fixture("http-signature-request.json"))
        val key = AuthorizationKey.fromRaw(KeyId.parse(vector["circleScope"]!!["keyID"].str()), hex(vector["testPrivateSeedHex"].str()))
        assertEquals(vector["publicKeyRawBase64url"].str(), key.publicKeyBase64Url)
        val base = vector["signatureBase"].str().encodeToByteArray()
        val expected = Base64.getDecoder().decode(vector["signatureValueBase64"].str())
        val signer = AuthorizationKeySigner(key)
        assertEquals(key.keyId.text, signer.keyId())
        assertArrayEquals(expected, signer.sign(base))
        assertTrue(AuthorizationKey.verify(key.publicKey.toByteArray(), base, expected))
    }

    /** The core's request carries this key's signature over the core's signature base. */
    @Test
    fun theCoreSignsThroughTheKotlinKey() {
        val credential = MemberCredential(MemberId.random(), AuthorizationKey.generate())
        val transport = MockTransport(emptyList())
        val client = CirclePostClient(DeliveryOrigin("https://delivery.example"), transport, clock = { 1_796_040_000 })
        assertThrows<CirclePostException.Transport> { runBlocking { client.head(CircleId.random(), credential) } }
        val sent = transport.sent.single().first
        assertTrue(sent.header("Signature-Input")!!.contains(";created=1796040000;expires=1796040300;keyid=\"${credential.key.keyId}\""))
        val signature = Base64.getDecoder().decode(sent.header("Signature")!!.substringAfter("=:").removeSuffix(":"))
        assertTrue(AuthorizationKey.verify(credential.key.publicKey.toByteArray(), sent.signatureBase.encodeToByteArray(), signature))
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
        val formation = FormationId.random()
        store.save(key, formation, AuthorizationKeySlot.PENDING)
        assertNull(store.load(formation, AuthorizationKeySlot.ACTIVE))
        assertEquals(key.publicKey, store.load(formation, AuthorizationKeySlot.PENDING)?.publicKey)
        store.delete(formation, AuthorizationKeySlot.PENDING)
        store.delete(formation, AuthorizationKeySlot.PENDING)
        assertNull(store.load(formation, AuthorizationKeySlot.PENDING))
    }
}
