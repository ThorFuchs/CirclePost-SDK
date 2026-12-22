package org.circlepost

/**
 * The bounded CirclePost JSON value domain (CP-0001 Appendix G): strict UTF-8,
 * no duplicate member names after unescaping, numbers are canonical
 * nonnegative integers up to 2^53-1, at most 16 nesting levels and at most
 * 128 members or items per container.
 */
public sealed class JsonValue {
    public data object Null : JsonValue()
    public data class Bool(val value: Boolean) : JsonValue()
    public data class Integer(val value: Long) : JsonValue()
    public data class Str(val value: String) : JsonValue()
    public data class Arr(val items: List<JsonValue>) : JsonValue()
    public data class Obj(val members: Map<String, JsonValue>) : JsonValue()

    public operator fun get(key: String): JsonValue? = (this as? Obj)?.members?.get(key)

    public companion object {
        public const val MAX_SAFE_INTEGER: Long = 9_007_199_254_740_991
        public const val MAX_DEPTH: Int = 16
        public const val MAX_CONTAINER_ENTRIES: Int = 128
    }
}

/** Strict parser for the CirclePost JSON domain. */
public object StrictJson {
    public fun parse(bytes: ByteArray): JsonValue = Parser(bytes).parseDocument()

    public fun parse(bytes: Octets): JsonValue = parse(bytes.toByteArray())

    public fun parse(text: String): JsonValue = parse(text.encodeToByteArray())

    private class Parser(val bytes: ByteArray) {
        var index = 0

        fun at(i: Int): Int = bytes[i].toInt() and 0xFF

        fun fail(reason: String) = CirclePostEncodingException.InvalidJson("$reason at $index")

        fun parseDocument(): JsonValue {
            if (bytes.size >= 3 && at(0) == 0xEF && at(1) == 0xBB && at(2) == 0xBF) throw fail("byte order mark")
            if (!isWellFormedUtf8(bytes)) throw fail("invalid UTF-8")
            skipWhitespace()
            val value = parseValue(1)
            skipWhitespace()
            if (index != bytes.size) throw fail("trailing data")
            return value
        }

        fun skipWhitespace() {
            while (index < bytes.size && at(index).let { it == 0x20 || it == 0x09 || it == 0x0A || it == 0x0D }) index++
        }

        fun expect(literal: String) {
            val lit = literal.encodeToByteArray()
            if (bytes.size - index < lit.size || (lit.indices).any { bytes[index + it] != lit[it] }) {
                throw fail("expected $literal")
            }
            index += lit.size
        }

        fun parseValue(depth: Int): JsonValue {
            if (index >= bytes.size) throw fail("unexpected end")
            return when (at(index).toChar()) {
                '{' -> parseObject(depth)
                '[' -> parseArray(depth)
                '"' -> JsonValue.Str(parseString())
                't' -> { expect("true"); JsonValue.Bool(true) }
                'f' -> { expect("false"); JsonValue.Bool(false) }
                'n' -> { expect("null"); JsonValue.Null }
                in '0'..'9' -> JsonValue.Integer(parseInteger())
                else -> throw fail("unsupported token")
            }
        }

        fun parseObject(depth: Int): JsonValue {
            if (depth > JsonValue.MAX_DEPTH) throw fail("nesting too deep")
            index++
            val members = LinkedHashMap<String, JsonValue>()
            skipWhitespace()
            if (index < bytes.size && at(index) == '}'.code) { index++; return JsonValue.Obj(members) }
            while (true) {
                skipWhitespace()
                if (index >= bytes.size || at(index) != '"'.code) throw fail("expected name")
                val name = parseString()
                if (members.containsKey(name)) throw fail("duplicate member name")
                skipWhitespace()
                expect(":")
                skipWhitespace()
                members[name] = parseValue(depth + 1)
                if (members.size > JsonValue.MAX_CONTAINER_ENTRIES) throw fail("too many members")
                skipWhitespace()
                if (index >= bytes.size) throw fail("unterminated object")
                when (at(index)) {
                    ','.code -> index++
                    '}'.code -> { index++; return JsonValue.Obj(members) }
                    else -> throw fail("expected , or }")
                }
            }
        }

        fun parseArray(depth: Int): JsonValue {
            if (depth > JsonValue.MAX_DEPTH) throw fail("nesting too deep")
            index++
            val items = ArrayList<JsonValue>()
            skipWhitespace()
            if (index < bytes.size && at(index) == ']'.code) { index++; return JsonValue.Arr(items) }
            while (true) {
                skipWhitespace()
                items.add(parseValue(depth + 1))
                if (items.size > JsonValue.MAX_CONTAINER_ENTRIES) throw fail("too many items")
                skipWhitespace()
                if (index >= bytes.size) throw fail("unterminated array")
                when (at(index)) {
                    ','.code -> index++
                    ']'.code -> { index++; return JsonValue.Arr(items) }
                    else -> throw fail("expected , or ]")
                }
            }
        }

        fun parseInteger(): Long {
            val start = index
            while (index < bytes.size && at(index) in 0x30..0x39) index++
            if (index < bytes.size && at(index).toChar().let { it == '.' || it == 'e' || it == 'E' }) {
                throw fail("non-integer number")
            }
            val digits = String(bytes, start, index - start, Charsets.US_ASCII)
            if (digits.length > 1 && digits[0] == '0') throw fail("leading zero")
            if (digits.length > 16) throw fail("integer out of range")
            val value = digits.toLong()
            if (value > JsonValue.MAX_SAFE_INTEGER) throw fail("integer out of range")
            return value
        }

        fun parseHex4(): Int {
            if (bytes.size - index < 4) throw fail("bad unicode escape")
            var v = 0
            repeat(4) {
                val d = Character.digit(at(index + it), 16)
                if (d < 0) throw fail("bad unicode escape")
                v = v * 16 + d
            }
            index += 4
            return v
        }

        fun parseString(): String {
            index++
            val out = StringBuilder()
            var rawStart = index
            fun flush(end: Int) {
                if (end > rawStart) out.append(String(bytes, rawStart, end - rawStart, Charsets.UTF_8))
            }
            while (true) {
                if (index >= bytes.size) throw fail("unterminated string")
                val c = at(index)
                if (c == '"'.code) { flush(index); index++; return out.toString() }
                if (c < 0x20) throw fail("control character in string")
                if (c != '\\'.code) { index++; continue }
                flush(index)
                index++
                if (index >= bytes.size) throw fail("bad escape")
                val e = at(index).toChar()
                index++
                when (e) {
                    '"' -> out.append('"')
                    '\\' -> out.append('\\')
                    '/' -> out.append('/')
                    'b' -> out.append('\b')
                    'f' -> out.append('\u000C')
                    'n' -> out.append('\n')
                    'r' -> out.append('\r')
                    't' -> out.append('\t')
                    'u' -> {
                        val unit = parseHex4()
                        when (unit) {
                            in 0xD800..0xDBFF -> {
                                if (bytes.size - index < 2 || at(index) != '\\'.code || at(index + 1) != 'u'.code) {
                                    throw fail("unpaired surrogate")
                                }
                                index += 2
                                val low = parseHex4()
                                if (low !in 0xDC00..0xDFFF) throw fail("unpaired surrogate")
                                out.append(unit.toChar()).append(low.toChar())
                            }
                            in 0xDC00..0xDFFF -> throw fail("unpaired surrogate")
                            else -> out.append(unit.toChar())
                        }
                    }
                    else -> throw fail("bad escape")
                }
                rawStart = index
            }
        }
    }
}

/** RFC 8785 JSON Canonicalization Scheme for the CirclePost JSON domain (integers only). */
public object Jcs {
    public fun canonicalize(value: JsonValue): ByteArray =
        StringBuilder().also { write(value, it) }.toString().encodeToByteArray()

    public fun canonicalize(bytes: ByteArray): ByteArray = canonicalize(StrictJson.parse(bytes))

    private fun write(value: JsonValue, out: StringBuilder) {
        when (value) {
            JsonValue.Null -> out.append("null")
            is JsonValue.Bool -> out.append(if (value.value) "true" else "false")
            is JsonValue.Integer -> out.append(value.value)
            is JsonValue.Str -> writeString(value.value, out)
            is JsonValue.Arr -> {
                out.append('[')
                value.items.forEachIndexed { i, item ->
                    if (i > 0) out.append(',')
                    write(item, out)
                }
                out.append(']')
            }
            is JsonValue.Obj -> {
                out.append('{')
                // RFC 8785 §3.2.3: String.compareTo orders by UTF-16 code units.
                value.members.keys.sorted().forEachIndexed { i, key ->
                    if (i > 0) out.append(',')
                    writeString(key, out)
                    out.append(':')
                    write(value.members.getValue(key), out)
                }
                out.append('}')
            }
        }
    }

    private fun writeString(s: String, out: StringBuilder) {
        out.append('"')
        for (c in s) {
            when (c) {
                '"' -> out.append("\\\"")
                '\\' -> out.append("\\\\")
                '\b' -> out.append("\\b")
                '\u000C' -> out.append("\\f")
                '\n' -> out.append("\\n")
                '\r' -> out.append("\\r")
                '\t' -> out.append("\\t")
                else -> if (c.code < 0x20) out.append("\\u%04x".format(c.code)) else out.append(c)
            }
        }
        out.append('"')
    }
}

/** RFC 3629 well-formedness: shortest form only, no surrogates, at most U+10FFFF. */
public fun isWellFormedUtf8(bytes: ByteArray): Boolean {
    var i = 0
    val n = bytes.size
    while (i < n) {
        val b0 = bytes[i].toInt() and 0xFF
        if (b0 < 0x80) { i++; continue }
        var lower = 0x80
        var upper = 0xBF
        val count = when (b0) {
            in 0xC2..0xDF -> 1
            0xE0 -> { lower = 0xA0; 2 }
            in 0xE1..0xEC, 0xEE, 0xEF -> 2
            0xED -> { upper = 0x9F; 2 }
            0xF0 -> { lower = 0x90; 3 }
            in 0xF1..0xF3 -> 3
            0xF4 -> { upper = 0x8F; 3 }
            else -> return false
        }
        if (n - i <= count) return false
        if ((bytes[i + 1].toInt() and 0xFF) !in lower..upper) return false
        for (k in 2..count) {
            if ((bytes[i + k].toInt() and 0xFF) !in 0x80..0xBF) return false
        }
        i += count + 1
    }
    return true
}

/** Builds JSON objects for request bodies; serialize with [Jcs.canonicalize]. */
public fun jsonObject(vararg members: Pair<String, JsonValue>): JsonValue.Obj = JsonValue.Obj(linkedMapOf(*members))

public fun String.json(): JsonValue.Str = JsonValue.Str(this)

public fun Long.json(): JsonValue.Integer = JsonValue.Integer(this)
