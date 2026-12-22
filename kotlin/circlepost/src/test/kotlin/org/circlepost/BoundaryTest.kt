// The shared boundary values of CP-E09 (`wire-boundaries.json`) against the
// value types this module parses itself. Everything a Delivery Service
// answers is read by the Rust core, whose tests cover the other groups.
package org.circlepost

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

class BoundaryTest {
    private fun cases(group: String): List<Map<String, JsonValue>> {
        val all = StrictJson.parse(fixture("wire-boundaries.json")) as JsonValue.Obj
        return (all.members.getValue(group) as JsonValue.Arr).items.map { (it as JsonValue.Obj).members }.also { assertTrue(it.isNotEmpty()) }
    }

    private fun Map<String, JsonValue>.text(key: String) = (getValue(key) as JsonValue.Str).value

    private fun Map<String, JsonValue>.flag(key: String) = (getValue(key) as JsonValue.Bool).value

    private fun accepts(parse: () -> Any): Boolean = try {
        parse()
        true
    } catch (_: CirclePostEncodingException) {
        false
    }

    @Test
    fun decimalStrings() {
        for (c in cases("decimalStrings")) {
            val text = c.text("text")
            assertEquals(c.flag("cursor"), accepts { assertEquals(text, CanonicalDecimal.format(CanonicalDecimal.parse(text))) }, c.text("id"))
        }
    }

    @Test
    fun jsonIntegers() {
        for (c in cases("jsonIntegers")) {
            val token = c.text("token")
            assertEquals(c.flag("integer"), accepts { StrictJson.parse("{\"v\":$token}") }, token)
            assertEquals(c.flag("utcSecond"), accepts { MessageId.parse("m1.$token.AAAAAAAAAAAAAAAAAAAAAA") }, token)
        }
    }

    /** The form only; the clock tolerance is the Delivery Service's. */
    @Test
    fun messageIds() {
        for (c in cases("messageIDs")) {
            val accepted = (c.getValue("status") as JsonValue.Integer).value != 400L || c.text("id") == "too-far-future"
            assertEquals(accepted, accepts { MessageId.parse(c.text("messageID")) }, c.text("id"))
        }
    }
}
