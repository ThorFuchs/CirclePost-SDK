package org.circle.sdk

import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64

/** Raised when a value violates a CirclePost wire domain. */
public sealed class CirclePostEncodingException(message: String) : Exception(message) {
    public class InvalidIdentifier(value: String) : CirclePostEncodingException("invalid identifier: $value")
    public class InvalidDecimal(value: String) : CirclePostEncodingException("invalid decimal: $value")
    public class InvalidMessageId(value: String) : CirclePostEncodingException("invalid MessageID: $value")
    public class InvalidTarget(value: String) : CirclePostEncodingException("invalid target: $value")
    public class InvalidOrigin(value: String) : CirclePostEncodingException("invalid origin: $value")
    public class InvalidJson(value: String) : CirclePostEncodingException("invalid JSON: $value")
}

/**
 * Immutable octet string with value semantics, so that wire models can be
 * compared and hashed like the Swift SDK's `Data` values.
 */
public class Octets(bytes: ByteArray) {
    private val bytes: ByteArray = bytes.copyOf()

    public val size: Int get() = bytes.size

    public fun toByteArray(): ByteArray = bytes.copyOf()

    public operator fun get(index: Int): Byte = bytes[index]

    public fun isEmpty(): Boolean = bytes.isEmpty()

    public fun sha256(): Octets = Octets(MessageDigest.getInstance("SHA-256").digest(bytes))

    override fun equals(other: Any?): Boolean = other is Octets && bytes.contentEquals(other.bytes)

    override fun hashCode(): Int = bytes.contentHashCode()

    override fun toString(): String = "Octets(${bytes.size})"

    public companion object {
        public val EMPTY: Octets = Octets(ByteArray(0))

        public fun of(vararg values: Int): Octets = Octets(ByteArray(values.size) { values[it].toByte() })

        public fun utf8(text: String): Octets = Octets(text.encodeToByteArray())
    }
}

internal fun ByteArray.toOctets(): Octets = Octets(this)

internal val secureRandom: SecureRandom by lazy { SecureRandom() }

/** Canonical unpadded base64url (RFC 4648 §5) as required throughout CirclePost. */
public object Base64Url {
    public fun encode(bytes: ByteArray): String = Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)

    public fun encode(bytes: Octets): String = encode(bytes.toByteArray())

    /**
     * Decodes only the canonical encoding: no padding, only the URL-safe
     * alphabet, and unused trailing bits zero (decode then re-encode must
     * reproduce the input exactly).
     */
    public fun decodeCanonical(text: String): Octets? {
        if (!text.all(::isAlphabet) || text.length % 4 == 1) return null
        val bytes = try {
            Base64.getUrlDecoder().decode(text)
        } catch (_: IllegalArgumentException) {
            return null
        }
        return if (encode(bytes) == text) Octets(bytes) else null
    }

    /** Decodes a canonical value of an exact octet length. */
    public fun decodeCanonical(text: String, length: Int): Octets? =
        decodeCanonical(text)?.takeIf { it.size == length }

    private fun isAlphabet(c: Char): Boolean =
        c in 'A'..'Z' || c in 'a'..'z' || c in '0'..'9' || c == '-' || c == '_'
}

/** Standard padded base64 (RFC 4648 §4), used by RFC 9421/9530 byte sequences. */
internal fun standardBase64(bytes: ByteArray): String = Base64.getEncoder().encodeToString(bytes)

/**
 * A 16-octet random identifier carried as exactly 22 characters of canonical
 * unpadded base64url (CircleID, MemberID, keyID, nonce, formationID).
 */
public class Identifier16 private constructor(public val bytes: Octets, public val text: String) {
    override fun equals(other: Any?): Boolean = other is Identifier16 && text == other.text

    override fun hashCode(): Int = text.hashCode()

    override fun toString(): String = text

    public companion object {
        public fun of(bytes: Octets): Identifier16 {
            if (bytes.size != 16) throw CirclePostEncodingException.InvalidIdentifier("${bytes.size} octets")
            return Identifier16(bytes, Base64Url.encode(bytes))
        }

        public fun parse(text: String): Identifier16 {
            val bytes = if (text.length == 22) Base64Url.decodeCanonical(text, 16) else null
            return Identifier16(bytes ?: throw CirclePostEncodingException.InvalidIdentifier(text), text)
        }

        /** 128 bits from the system CSPRNG. */
        public fun random(): Identifier16 = of(Octets(ByteArray(16).also(secureRandom::nextBytes)))
    }
}

/** Provider-generated Circle identifier (CP-FP-001 §6.1); a client never proposes one. */
public typealias CircleId = Identifier16

/** Client-generated formation scope (CP-FP-001 §1): formation routes, MLS group_id. */
public typealias FormationId = Identifier16
public typealias MemberId = Identifier16
public typealias KeyId = Identifier16
public typealias SignatureNonce = Identifier16

/**
 * Canonical unsigned decimal used for CirclePost sequences and cursors at the JSON
 * boundary. Exact 64-bit unsigned; no leading zeros, sign or whitespace.
 */
public object CanonicalDecimal {
    public fun parse(text: String): ULong {
        if (text.isEmpty() || text.length > 20 || !text.all { it in '0'..'9' } || (text.length > 1 && text[0] == '0')) {
            throw CirclePostEncodingException.InvalidDecimal(text)
        }
        return text.toULongOrNull() ?: throw CirclePostEncodingException.InvalidDecimal(text)
    }

    public fun format(value: ULong): String = value.toString()
}

/**
 * Sender-scoped, timestamp-bound message identifier
 * `m1.<UTC Unix second>.<base64url of 16 random octets>` (CP-RT-001).
 */
public class MessageId(public val issuedAt: Long, public val random: Identifier16 = Identifier16.random()) {
    init {
        if (issuedAt !in 0..999_999_999_999) throw CirclePostEncodingException.InvalidMessageId("issuedAt $issuedAt")
    }

    public val text: String get() = "m1.$issuedAt.${random.text}"

    override fun equals(other: Any?): Boolean = other is MessageId && text == other.text

    override fun hashCode(): Int = text.hashCode()

    override fun toString(): String = text

    public companion object {
        public fun parse(text: String): MessageId {
            val parts = text.split(".")
            if (parts.size != 3 || parts[0] != "m1" || parts[1].length > 12) throw CirclePostEncodingException.InvalidMessageId(text)
            return try {
                MessageId(CanonicalDecimal.parse(parts[1]).toLong(), Identifier16.parse(parts[2]))
            } catch (_: CirclePostEncodingException) {
                throw CirclePostEncodingException.InvalidMessageId(text)
            }
        }
    }
}
