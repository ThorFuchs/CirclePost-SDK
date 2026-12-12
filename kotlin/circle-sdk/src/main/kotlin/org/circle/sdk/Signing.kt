package org.circle.sdk

import org.bouncycastle.crypto.params.Ed25519PrivateKeyParameters
import org.bouncycastle.crypto.params.Ed25519PublicKeyParameters
import org.bouncycastle.crypto.signers.Ed25519Signer
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap

/** RFC 9530 `Content-Digest` with the single `sha-256` member (CP-AP-001 §7). */
public object ContentDigest {
    public fun fieldValue(content: ByteArray): String =
        "sha-256=:" + standardBase64(MessageDigest.getInstance("SHA-256").digest(content)) + ":"
}

/**
 * A Circle-membership HTTP authorization key (CP-AP-001 §2–3): Ed25519,
 * RFC 8032 deterministic signatures. The private key never leaves the
 * endpoint; it is separate from the MLS signing key.
 */
public class AuthorizationKey private constructor(
    public val keyId: KeyId,
    private val privateKey: Ed25519PrivateKeyParameters,
) {
    /** Raw 32-octet public key. */
    public val publicKey: Octets = Octets(privateKey.generatePublicKey().encoded)

    /** Raw 32-octet public key as canonical unpadded base64url (43 characters). */
    public val publicKeyBase64Url: String get() = Base64Url.encode(publicKey)

    public fun sign(message: ByteArray): ByteArray =
        Ed25519Signer().run {
            init(true, privateKey)
            update(message, 0, message.size)
            generateSignature()
        }

    /**
     * Storage form: the 22-character keyID, then the raw 32-octet private
     * key. Secret material: for an app's own [AuthorizationKeyStore] only.
     */
    public val storageRepresentation: ByteArray get() = keyId.text.encodeToByteArray() + privateKey.encoded

    public companion object {
        /** Key from a raw 32-octet private key (RFC 8032 seed). */
        public fun fromRaw(keyId: KeyId, rawPrivateKey: ByteArray): AuthorizationKey {
            require(rawPrivateKey.size == 32) { "Ed25519 private key must be 32 octets" }
            return AuthorizationKey(keyId, Ed25519PrivateKeyParameters(rawPrivateKey, 0))
        }

        /** New key pair with a fresh random keyID. */
        public fun generate(): AuthorizationKey =
            AuthorizationKey(Identifier16.random(), Ed25519PrivateKeyParameters(secureRandom))

        public fun fromStorage(data: ByteArray): AuthorizationKey {
            if (data.size != 54) throw AuthorizationKeyStoreException("corrupt")
            val keyId = try {
                KeyId.parse(data.copyOfRange(0, 22).decodeToString(throwOnInvalidSequence = true))
            } catch (_: Exception) {
                throw AuthorizationKeyStoreException("corrupt")
            }
            return fromRaw(keyId, data.copyOfRange(22, 54))
        }

        /** Verifies an Ed25519 signature over [message] with a raw 32-octet public key. */
        public fun verify(publicKey: ByteArray, message: ByteArray, signature: ByteArray): Boolean =
            Ed25519Signer().run {
                init(false, Ed25519PublicKeyParameters(publicKey, 0))
                update(message, 0, message.size)
                verifySignature(signature)
            }
    }
}

/** A Member's Circle-scoped authorization credential. */
public data class MemberCredential(val memberId: MemberId, val key: AuthorizationKey)

/** One header field of a prepared request. */
public data class HeaderField(val name: String, val value: String)

/**
 * A signed, ready-to-send CirclePost request. Headers are in a fixed order with
 * exactly one occurrence each.
 */
public data class SignedRequest(
    val method: String,
    val targetUri: String,
    val headers: List<HeaderField>,
    val body: Octets?,
    /** The exact RFC 9421 signature base that was signed (diagnostics/tests only). */
    val signatureBase: String,
) {
    public fun header(name: String): String? = headers.firstOrNull { it.name.equals(name, ignoreCase = true) }?.value
}

public sealed class SigningException(message: String) : Exception(message) {
    public class InvalidLifetime(lifetime: Long) : SigningException("invalid signature lifetime $lifetime")
    public class InvalidMemberId(value: String) : SigningException("invalid CirclePost-Member-ID $value")
}

/**
 * RFC 9421 HTTP Message Signatures for CirclePost V1 (CP-AP-001 §4–8): Ed25519,
 * no `alg` parameter, fixed component and parameter order, `tag="circlepost-v1"`.
 *
 * @param label signature dictionary label; not interpreted by verifiers.
 */
public class RequestSigner(public val label: String = "sig") {
    /** Low-level signing over an explicit target URI and header values. */
    public fun sign(
        method: String,
        targetUri: String,
        memberId: String,
        content: RequestContent,
        messageId: String?,
        key: AuthorizationKey,
        created: Long,
        expires: Long,
        nonce: SignatureNonce,
    ): SignedRequest {
        val lifetime = expires - created
        if (lifetime <= 0 || lifetime > MAX_LIFETIME_SECONDS) throw SigningException.InvalidLifetime(lifetime)
        if (memberId.isEmpty() || memberId.contains(',') || !memberId.all { it.code in 0x21..0x7E }) {
            throw SigningException.InvalidMemberId(memberId)
        }

        val components = mutableListOf(
            "\"@method\"" to method,
            "\"@target-uri\"" to targetUri,
            "\"circlepost-member-id\"" to memberId,
        )
        val headers = mutableListOf(HeaderField("CirclePost-Member-ID", memberId))
        val bytes = content.bytes
        val mediaType = content.mediaType
        if (bytes != null && mediaType != null) {
            val digest = ContentDigest.fieldValue(bytes.toByteArray())
            components += "\"content-digest\";sf" to digest
            components += "\"content-type\"" to mediaType
            headers += HeaderField("Content-Type", mediaType)
            headers += HeaderField("Content-Digest", digest)
        }
        if (messageId != null) {
            components += "\"circlepost-message-id\"" to messageId
            headers += HeaderField("CirclePost-Message-ID", messageId)
        }

        val params = components.joinToString(" ", "(", ")") { it.first } +
            ";created=$created;expires=$expires;keyid=\"${key.keyId.text}\";nonce=\"${nonce.text}\";tag=\"$TAG\""
        val base = components.joinToString("\n") { "${it.first}: ${it.second}" } + "\n\"@signature-params\": " + params

        val signature = key.sign(base.encodeToByteArray())
        headers += HeaderField("Signature-Input", "$label=$params")
        headers += HeaderField("Signature", "$label=:${standardBase64(signature)}:")
        headers += HeaderField("Cache-Control", "no-store, no-cache")
        return SignedRequest(method, targetUri, headers, bytes, base)
    }

    /** Signs one of the 12 CirclePost operations at the pinned origin. */
    public fun sign(
        operation: CirclePostOperation,
        origin: DeliveryOrigin,
        memberId: MemberId,
        key: AuthorizationKey,
        now: Long,
        lifetime: Long = MAX_LIFETIME_SECONDS,
        nonce: SignatureNonce = Identifier16.random(),
    ): SignedRequest {
        require(operation.isProtected) { "discovery is not signed" }
        return sign(
            method = operation.method,
            targetUri = operation.target().uri(origin),
            memberId = memberId.text,
            content = operation.content,
            messageId = operation.messageId?.text,
            key = key,
            created = now,
            expires = now + lifetime,
            nonce = nonce,
        )
    }

    public companion object {
        public const val TAG: String = "circlepost-v1"
        public const val MAX_LIFETIME_SECONDS: Long = 300
    }
}

/** Which of a Circle's two key slots. */
public enum class AuthorizationKeySlot(public val rawValue: String) {
    /** The key that currently signs this Member's requests. */
    ACTIVE("active"),

    /** A replacement key retained before rotation Phase 1 (CP-KL-001). */
    PENDING("pending"),
}

public class AuthorizationKeyStoreException(message: String) : Exception(message)

/**
 * Persistent, per-Circle storage of authorization keys (CP-AP-001 §2–3,
 * CP-KL-001). On Android, implement it over the Android Keystore or an
 * encrypted, non-backed-up store; keys must never be synchronized.
 */
public interface AuthorizationKeyStore {
    /** Stores [key] in [slot], replacing any key there. Returns only once the key is durable. */
    public fun save(key: AuthorizationKey, circleId: CircleId, slot: AuthorizationKeySlot)

    public fun load(circleId: CircleId, slot: AuthorizationKeySlot): AuthorizationKey?

    /** Removes the key in [slot]; no error if there is none. */
    public fun delete(circleId: CircleId, slot: AuthorizationKeySlot)
}

/** Keys in process memory only: for tests. Nothing survives the process. */
public class InMemoryAuthorizationKeyStore : AuthorizationKeyStore {
    private val keys = ConcurrentHashMap<String, ByteArray>()

    private fun name(circleId: CircleId, slot: AuthorizationKeySlot) = circleId.text + "." + slot.rawValue

    override fun save(key: AuthorizationKey, circleId: CircleId, slot: AuthorizationKeySlot) {
        keys[name(circleId, slot)] = key.storageRepresentation
    }

    override fun load(circleId: CircleId, slot: AuthorizationKeySlot): AuthorizationKey? =
        keys[name(circleId, slot)]?.let(AuthorizationKey::fromStorage)

    override fun delete(circleId: CircleId, slot: AuthorizationKeySlot) {
        keys.remove(name(circleId, slot))
    }
}
