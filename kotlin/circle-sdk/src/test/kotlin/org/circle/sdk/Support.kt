package org.circle.sdk

import java.util.concurrent.ConcurrentLinkedQueue

/** Byte-exact specification fixture shared with the Swift SDK (Tests/CircleSDKTests/Fixtures). */
fun fixture(name: String): ByteArray =
    requireNotNull(Fixtures::class.java.getResourceAsStream("/$name")) { "fixture $name" }.use { it.readBytes() }

fun fixtureText(name: String): String = fixture(name).decodeToString()

private object Fixtures

fun hex(text: String): ByteArray = ByteArray(text.length / 2) { text.substring(it * 2, it * 2 + 2).toInt(16).toByte() }

fun String.octets(): Octets = Octets.utf8(this)

/** Records sent requests and answers from a queue of canned results. */
class MockTransport(results: List<Result<HttpResponse>>) : CirclePostTransport {
    private val queue = ConcurrentLinkedQueue(results)
    val sent = mutableListOf<Pair<SignedRequest, Int>>()

    override suspend fun send(request: SignedRequest, responseLimit: Int): HttpResponse {
        synchronized(sent) { sent += request to responseLimit }
        val next = queue.poll() ?: Result.failure(TransportException.Network("mock exhausted"))
        return next.getOrThrow()
    }
}

/** A CirclePost-conforming JSON response with Cache-Control: no-store. */
fun json(status: Int, body: ByteArray, media: String = "application/json", extra: Map<String, String> = emptyMap()): HttpResponse {
    val headers = linkedMapOf("Cache-Control" to "no-store", "Content-Type" to media)
    headers.putAll(extra)
    return HttpResponse(status, headers, Octets(body))
}

fun json(status: Int, text: String, media: String = "application/json", extra: Map<String, String> = emptyMap()): HttpResponse =
    json(status, text.encodeToByteArray(), media, extra)

fun problem(status: Int, code: String, extra: Map<String, String> = emptyMap(), fields: String = ""): HttpResponse =
    json(status, """{"type":"about:blank","title":"t","status":$status,"code":"$code"$fields}""", "application/problem+json", extra)

/** Converts a parsed fixture to a mutable tree, and back, for negative cases. */
fun JsonValue.toMutable(): Any? = when (this) {
    JsonValue.Null -> null
    is JsonValue.Bool -> value
    is JsonValue.Integer -> value
    is JsonValue.Str -> value
    is JsonValue.Arr -> items.map { it.toMutable() }.toMutableList()
    is JsonValue.Obj -> members.mapValuesTo(LinkedHashMap()) { it.value.toMutable() }
}

fun Any?.toJsonValue(): JsonValue = when (this) {
    null -> JsonValue.Null
    is Boolean -> JsonValue.Bool(this)
    is Int -> JsonValue.Integer(toLong())
    is Long -> JsonValue.Integer(this)
    is String -> JsonValue.Str(this)
    is List<*> -> JsonValue.Arr(map { it.toJsonValue() })
    is Map<*, *> -> JsonValue.Obj(entries.associate { it.key as String to it.value.toJsonValue() })
    else -> error("unsupported $this")
}

@Suppress("UNCHECKED_CAST")
fun mutate(name: String, change: (MutableMap<String, Any?>) -> Unit): JsonValue {
    val obj = StrictJson.parse(fixture(name)).toMutable() as MutableMap<String, Any?>
    change(obj)
    // Round-trip through bytes so the strict parser sees exactly what a provider would send.
    return StrictJson.parse(Jcs.canonicalize(obj.toJsonValue()))
}

@Suppress("UNCHECKED_CAST")
fun MutableMap<String, Any?>.child(key: String): MutableMap<String, Any?> = this[key] as MutableMap<String, Any?>
