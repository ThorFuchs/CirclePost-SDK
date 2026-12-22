package org.circlepost.chat

import java.io.File
import org.circlepost.chat.ChatMessage.Delivery
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir

class ChatFormatsTest {
    @TempDir
    lateinit var dir: File

    /** The same text and bytes as in the Swift test. */
    @Test
    fun thePayloadIsExactAndRoundTrips() {
        val text = "Hallo \"Welt\"\n\u0001€"
        val data = ChatPayload.encode(text)
        assertEquals("""{"v":1,"type":"text","text":"Hallo \"Welt\"\n\u0001€"}""", data.decodeToString())
        assertEquals(text, ChatPayload.decode(data))
        assertEquals("👋🏽", ChatPayload.decode(ChatPayload.encode("👋🏽")))
    }

    @Test
    fun anyOtherPayloadIsUnsupported() {
        for (text in listOf(
            """{"v":1, "type":"text","text":"a"}""", """{"type":"text","v":1,"text":"a"}""",
            """{"v":true,"type":"text","text":"a"}""", """{"v":2,"type":"text","text":"a"}""",
            """{"v":1,"type":"image","text":"a"}""", """{"v":1,"type":"text","text":"a","x":0}""",
            """{"v":1,"type":"text","text":"\u00e4"}""", "Hallo", "",
        )) assertNull(ChatPayload.decode(text.toByteArray()), text)
        assertNull(ChatPayload.decode(byteArrayOf(-1)))
    }

    @Test
    fun emptyOversizedAndBrokenTextIsRefused() {
        assertThrows<ChatPayload.InvalidText.Empty> { ChatPayload.encode("") }
        assertThrows<ChatPayload.InvalidText.NotUnicode> { ChatPayload.encode("\uD83D") }
        val e = assertThrows<ChatPayload.InvalidText.TooLong> { ChatPayload.encode("ä".repeat(ChatPayload.MAX_TEXT_BYTES / 2 + 1)) }
        assertEquals(ChatPayload.MAX_TEXT_BYTES + 2, e.bytes)
        ChatPayload.encode("a".repeat(ChatPayload.MAX_TEXT_BYTES))
    }

    @Test
    fun rendezvousTagsMatchOnlyTheirAttempt() {
        val a = Rendezvous.tagOfFormation("AAAAAAAAAAAAAAAAAAAAAA")
        val b = Rendezvous.tagOfFormation("BBBBBBBBBBBBBBBBBBBBBB")
        // SHA-256("circle-chat/rendezvous/1" 0x00 "AAAAAAAAAAAAAAAAAAAAAA"), base64url, 12 characters.
        assertEquals("DALB3gpdyhT0", a)
        assertTrue(Rendezvous.matches(Rendezvous.announce(setOf(a, b)), setOf(b)))
        assertFalse(Rendezvous.matches(Rendezvous.announce(setOf(a)), setOf(b)))
        assertFalse(Rendezvous.matches("", setOf(b)))
        val memory = EnvelopeMemory(2)
        assertEquals(listOf(true, false, true, true, true), listOf(1, 1, 2, 3, 1).map { memory.insert(byteArrayOf(it.toByte())) })
    }

    @Test
    fun theStoreSurvivesReopeningAndKeepsEveryField() {
        val record = CircleRecord("F", null, "M", true, "https://a.test", mapOf("M" to "Anna \"A\"", "N" to "Ben"), 7uL)
        val store = FileChatStore(dir)
        store.save(record.copy(stopped = "x"))
        store.save(record.copy(circleId = "C", activated = true, closed = true))
        store.save(record.copy(formationId = "G"))
        val own = ChatMessage("i", null, "M", true, "zwei\nZeilen €", Delivery.NOT_SENT, null)
        val received = ChatMessage("m1", ULong.MAX_VALUE - 1uL, "N", false, null, Delivery.STORED, 3uL)
        store.apply(listOf(ChatStoreChange.Append(own), ChatStoreChange.Append(received)), "C")

        val reopened = FileChatStore(dir)
        assertEquals(listOf(record.copy(circleId = "C", activated = true, closed = true), record.copy(formationId = "G")), reopened.records())
        assertEquals("Ben", reopened.record("F")!!.title)
        assertEquals(listOf(own, received), reopened.messages("C"))
        reopened.apply(
            listOf(
                ChatStoreChange.Append(received.copy(text = "again")), ChatStoreChange.Append(received.copy(id = "other id, same sequence")),
                ChatStoreChange.SetDelivery("i", Delivery.SENDING), ChatStoreChange.SetDelivery("unknown", Delivery.FAILED),
                ChatStoreChange.OwnEcho("i", 5uL, 2uL), ChatStoreChange.OwnEcho("m1", 6uL, 2uL),
            ),
            "C",
        )
        assertEquals(listOf(own.copy(sequence = 5uL, epoch = 2uL, delivery = Delivery.STORED), received), store.messages("C"))
        store.remove("F")
        store.eraseMessages("C")
        store.eraseMessages("C")
        assertEquals(listOf("G"), store.records().map { it.formationId })
        assertEquals(emptyList<ChatMessage>(), store.messages("C"))
    }

    @Test
    fun anUnreadableStoreIsAnErrorAndNotAnEmptyChat() {
        val store = FileChatStore(dir)
        store.apply(listOf(ChatStoreChange.Append(ChatMessage("i", null, "M", true, "a", Delivery.NOT_SENT, null))), "C")
        File(dir, "C.messages").appendText("{\"id\":")
        assertThrows<Exception> { store.messages("C") }
        assertThrows<Exception> { store.apply(emptyList(), "C") }
        assertTrue(File(dir, "C.messages").readText().contains("\"i\""))
    }
}
