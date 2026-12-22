// The plaintext of one chat message inside an MLS application record.
//
// Demo format "circle-chat/1", the same as in Sources/CircleChatKit: the UTF-8
// bytes of {"v":1,"type":"text","text":<string>} with exactly these keys in
// this order and no whitespace. A receiver accepts only that form; anything
// else is shown as an unsupported message, never guessed at.
package org.circlepost.chat

import org.circlepost.JsonValue
import org.circlepost.StrictJson
import org.circlepost.isWellFormedUtf8

public object ChatPayload {
    /** Largest message text in UTF-8 octets. */
    public const val MAX_TEXT_BYTES: Int = 4096

    public sealed class InvalidText(message: String) : Exception(message) {
        public class Empty : InvalidText("empty")

        public class TooLong(public val bytes: Int) : InvalidText("$bytes octets")

        /** An unpaired surrogate: the text has no UTF-8 form. */
        public class NotUnicode : InvalidText("not Unicode")
    }

    /** The exact record plaintext for [text]. */
    public fun encode(text: String): ByteArray {
        if (text.isEmpty()) throw InvalidText.Empty()
        val size = try {
            text.encodeToByteArray(throwOnInvalidSequence = true).size
        } catch (_: CharacterCodingException) {
            throw InvalidText.NotUnicode()
        }
        if (size > MAX_TEXT_BYTES) throw InvalidText.TooLong(size)
        return """{"v":1,"type":"text","text":${jsonString(text)}}""".encodeToByteArray()
    }

    /** The text of a record plaintext, or `null` when it is not exactly the format this demo writes. */
    public fun decode(data: ByteArray): String? {
        if (data.size > MAX_TEXT_BYTES * 6 + 64 || !isWellFormedUtf8(data)) return null
        return try {
            val text = (StrictJson.parse(data)["text"] as? JsonValue.Str)?.value ?: return null
            text.takeIf { encode(it).contentEquals(data) }
        } catch (_: Exception) {
            null
        }
    }

    /** RFC 8785 string serialization. */
    private fun jsonString(s: String): String = buildString {
        append('"')
        for (c in s) {
            when (c) {
                '"' -> append("\\\"")
                '\\' -> append("\\\\")
                '\b' -> append("\\b")
                '\u000C' -> append("\\f")
                '\n' -> append("\\n")
                '\r' -> append("\\r")
                '\t' -> append("\\t")
                else -> if (c < ' ') append("\\u%04x".format(java.util.Locale.ROOT, c.code)) else append(c)
            }
        }
        append('"')
    }
}
