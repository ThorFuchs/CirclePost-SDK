package org.circlepost

import java.util.concurrent.ConcurrentHashMap
import org.bouncycastle.crypto.params.Ed25519PrivateKeyParameters
import org.bouncycastle.crypto.params.Ed25519PublicKeyParameters
import org.bouncycastle.crypto.signers.Ed25519Signer
import org.circlepost.ffi.AuthorizationSigner
import org.circlepost.ffi.SignerException

/**
 * A Circle-membership HTTP authorization key (CP-AP-001 §2–3): Ed25519,
 * RFC 8032 deterministic signatures. The private key never leaves the
 * endpoint; it is separate from the MLS signing key. The Rust core builds
 * every signature base and asks this key to sign it, so the key never enters
 * Rust memory.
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
public data class MemberCredential(val memberId: MemberId, val key: AuthorizationKey) {
    internal val signer: AuthorizationSigner get() = AuthorizationKeySigner(key)
}

/** An [AuthorizationKey] as the core's signer: the core calls it with each signature base. */
internal class AuthorizationKeySigner(private val key: AuthorizationKey) : AuthorizationSigner {
    override fun keyId(): String = key.keyId.text

    override fun sign(message: ByteArray): ByteArray = try {
        key.sign(message)
    } catch (e: Exception) {
        throw SignerException.KeyStore(e.toString())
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
 * Persistent, per-membership storage of authorization keys (CP-AP-001 §2–3,
 * CP-KL-001), under the FormationID, which is known before the Provider
 * assigns the CircleID. On Android, implement it over the Android Keystore or an
 * encrypted, non-backed-up store; keys must never be synchronized.
 */
public interface AuthorizationKeyStore {
    /** Stores [key] in [slot], replacing any key there. Returns only once the key is durable. */
    public fun save(key: AuthorizationKey, formationId: FormationId, slot: AuthorizationKeySlot)

    public fun load(formationId: FormationId, slot: AuthorizationKeySlot): AuthorizationKey?

    /** Removes the key in [slot]; no error if there is none. */
    public fun delete(formationId: FormationId, slot: AuthorizationKeySlot)
}

/** Keys in process memory only: for tests. Nothing survives the process. */
public class InMemoryAuthorizationKeyStore : AuthorizationKeyStore {
    private val keys = ConcurrentHashMap<String, ByteArray>()

    private fun name(formationId: FormationId, slot: AuthorizationKeySlot) = formationId.text + "." + slot.rawValue

    override fun save(key: AuthorizationKey, formationId: FormationId, slot: AuthorizationKeySlot) {
        keys[name(formationId, slot)] = key.storageRepresentation
    }

    override fun load(formationId: FormationId, slot: AuthorizationKeySlot): AuthorizationKey? =
        keys[name(formationId, slot)]?.let(AuthorizationKey::fromStorage)

    override fun delete(formationId: FormationId, slot: AuthorizationKeySlot) {
        keys.remove(name(formationId, slot))
    }
}
