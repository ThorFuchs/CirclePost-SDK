package org.circlepost.chat

import java.io.File
import kotlinx.coroutines.runBlocking
import org.circlepost.CirclePostClient
import org.circlepost.CircleSessionException
import org.circlepost.DeliveryOrigin
import org.circlepost.FAKE_ORIGIN
import org.circlepost.FakeProvider
import org.circlepost.LeaveOutcome
import org.circlepost.chat.ChatMessage.Delivery
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertInstanceOf
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir

/** Two devices from pairing to chat, against the in-memory provider. */
class CircleChatTest {
    @TempDir
    lateinit var dir: File

    private val provider = FakeProvider()
    private lateinit var devices: List<ChatDevice>
    private lateinit var formationId: String
    private val anna get() = devices[0].chat(formationId)
    private val eva get() = devices[1].chat(formationId)

    @BeforeEach
    fun form(): Unit = runBlocking {
        // Every look at the clock is ten seconds later, so the core's waits are over at once.
        var now = (System.currentTimeMillis() / 1000 - 900).toULong()
        val mesh = ChatMesh(2, dir, clock = { now }) { CirclePostClient(DeliveryOrigin(it), provider) }
        devices = mesh.devices
        formationId = mesh.form(listOf("Anna", "Eva"), FAKE_ORIGIN)[0].formationId
        assertThrows<UnknownFormationException> { devices[0].chat(formationId) }
        val sleep: suspend (ULong) -> Unit = { now += it }
        assertInstanceOf(ActivationProgress.Waiting::class.java, devices[0].activate(formationId, maxWait = 0uL))
        assertEquals(ActivationProgress.Activated, devices[1].activateUntilSettled(formationId, sleep = sleep))
        now += 60uL
        assertEquals(ActivationProgress.Activated, devices[0].activateUntilSettled(formationId, sleep = sleep))
        val records = devices.map { it.records().single() }
        assertTrue(records.all { it.activated && it.circleId != null })
        assertEquals(records[0].circleId, records[1].circleId)
        assertEquals(listOf("Eva", "Anna"), records.map { it.title })
        assertEquals(emptyList<String>(), devices[0].formingIds())
    }

    private fun CircleChat.lines() = messages().map { Triple(it.own, it.text, it.delivery) }

    @Test
    fun messagesGoBothWaysInLogOrder() = runBlocking {
        anna.send("Hallo Eva")
        eva.send("Hallo Anna")
        val state = anna.refresh()
        assertFalse(state.closed || state.pending || state.historyIncomplete || state.leaving)
        assertNull(state.blocked)
        assertEquals(
            listOf(Triple(true, "Hallo Eva", Delivery.STORED), Triple(false, "Hallo Anna", Delivery.STORED)), anna.lines(),
        )
        assertEquals(setOf(1uL, 2uL), eva.messages().map { it.sequence }.toSet())
        // Nothing is shown twice.
        anna.refresh()
        assertEquals(2, anna.messages().size)
    }

    @Test
    fun anUnknownOutcomeIsSendingUntilTheRetryStoresIt() = runBlocking {
        provider.holdAppends = 1
        anna.send("vielleicht")
        assertEquals(Delivery.SENDING, anna.messages().single().delivery)
        assertTrue(anna.state().pending)
        anna.refresh()
        assertEquals(Delivery.STORED, anna.messages().single().delivery)
        assertFalse(anna.state().pending)
        eva.refresh()
        assertEquals("vielleicht", eva.messages().single().text)
    }

    @Test
    fun aSecondTextBehindAStuckOneIsNotSent() = runBlocking {
        provider.holdAppends = 2
        anna.send("eins")
        assertThrows<CircleSessionException.PendingRecord> { runBlocking { anna.send("zwei") } }
        assertEquals(listOf(Delivery.SENDING, Delivery.NOT_SENT), anna.messages().map { it.delivery })
    }

    @Test
    fun sendingAgainKeepsOneMessage() = runBlocking {
        provider.holdAppends = 2
        anna.send("eins")
        assertThrows<CircleSessionException.PendingRecord> { runBlocking { anna.send("zwei") } }
        val (first, second) = anna.messages()
        // An attempt that may still succeed is left alone.
        anna.sendAgain(first.id)
        assertEquals(Delivery.SENDING, anna.messages().first().delivery)
        anna.refresh()
        anna.sendAgain(second.id)
        anna.sendAgain(second.id)
        assertEquals(listOf(first.id, second.id), anna.messages().map { it.id })
        assertEquals(listOf(Delivery.STORED, Delivery.STORED), anna.messages().map { it.delivery })
        eva.refresh()
        assertEquals(listOf("eins", "zwei"), eva.messages().map { it.text })
        assertThrows<UnknownMessageException> { runBlocking { anna.sendAgain("never") } }
        Unit
    }

    @Test
    fun leavingClosesTheChatForBothAndItStaysReadable() = runBlocking {
        anna.send("Tschüss")
        eva.refresh()
        assertInstanceOf(LeaveOutcome.Left::class.java, anna.leave())
        assertTrue(anna.state().closed)
        assertTrue(eva.refresh().closed)
        devices[1].markClosed(formationId)
        assertTrue(devices[1].records().single().closed)
        assertEquals("Tschüss", eva.messages().single().text)
    }
}
