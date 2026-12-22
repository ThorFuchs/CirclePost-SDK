// CircleSession over the Rust core against the in-process FakeProvider: paged
// Pull, own-echo acceptance, an outcome-unknown 503 with an exact resend, a
// lost slot, a self-update, Leave and closure, and a retention gap. The same
// flows run over real HTTP in the interop tests.
package org.circlepost

import java.nio.file.Path
import kotlinx.coroutines.runBlocking
import org.circlepost.ffi.SessionException
import org.circlepost.mls.IntentState
import org.circlepost.mls.Phase
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Assertions.fail
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir

class CircleSessionTest {
    @TempDir
    lateinit var dir: Path

    @Test
    fun sendsPullsInPagesAndResolvesUncertainAndLostSlots() = runBlocking {
        val pair = ActivatedPair(dir)
        val (sa, sb) = pair.sessions
        val provider = pair.provider
        assertAccepted(1uL, sa.send("eins".toByteArray(), "a-1"))
        for ((i, text) in listOf("zwei", "drei", "vier").withIndex()) assertAccepted(i.toULong() + 2uL, sb.send(text.toByteArray()))
        // The fake serves two rows per page: Pull follows hasMore.
        assertEquals(PullResult(3, 4uL, 4uL, null), sa.pull())
        assertEquals(listOf("zwei", "drei", "vier"), texts(sa))
        sa.acknowledge(4uL)
        assertTrue(sa.events().isEmpty())

        // Outcome unknown: the record stays pending until exactly it was sent again.
        provider.holdAppends = 1
        val uncertain = sa.send("fünf".toByteArray()) as SendOutcome.Pending
        assertEquals("circlepost.delivery_service_unavailable", uncertain.reason)
        val pending = assertThrows<CircleSessionException.PendingRecord> { runBlocking { sa.send("sechs".toByteArray()) } }
        assertEquals(uncertain.messageId, pending.messageId)
        assertEquals(SendOutcome.Accepted(uncertain.messageId, 5uL), sa.resumePending())
        assertNull(sa.resumePending())
        val sent = provider.seen.filter { it.path.endsWith("atHead=4") && it.member == sa.credential.memberId.text }
        assertEquals(2, sent.size)
        assertEquals(1, sent.map { it.body }.toSet().size, "resent byte for byte")

        // Lost slot: B prepared at its stale head 4; A's record took 5.
        val stale = sb.engine.prepareApplication(sb.circleId.text, 4uL, MessageId(1_796_040_000).text, "zu spät".toByteArray(), "b-late")
        assertEquals(SendOutcome.NotAccepted(stale.messageId), sb.resumePending())
        assertEquals("fünf", texts(sb).last())

        // Self-update to epoch 2, then ordinary traffic continues.
        assertAccepted(6uL, sb.selfUpdate())
        assertAccepted(7uL, sa.send("sieben".toByteArray()))
        sb.pull()
        assertEquals("sieben", texts(sb).last())
        for (s in pair.sessions) {
            val status = s.engine.status(s.circleId.text)
            assertEquals(2uL, status.epoch)
            assertEquals(7uL, status.cursor)
            assertNull(status.pending)
        }
    }

    @Test
    fun leaveClosesForEveryoneAndTheLateRecordIsRefused() = runBlocking {
        val pair = ActivatedPair(dir)
        val (sa, sb) = pair.sessions
        assertAccepted(1uL, sa.send("eins".toByteArray()))
        // A's record prepared before the closure, transmitted after it.
        val late = sa.engine.prepareApplication(sa.circleId.text, 1uL, MessageId(1_796_040_000).text, "zu spät".toByteArray(), null)

        // B leaves: the leave drains first, the engine closes at the receipt's final head.
        val left = sb.leave() as LeaveOutcome.Left
        assertEquals(1uL, left.receipt.finalHead)
        val b = sb.engine.status(sb.circleId.text)
        assertTrue(b.leaving)
        assertEquals(Phase.CLOSED, b.phase)
        assertEquals(left, sb.leave(), "an exact retry returns the original receipt")
        assertThrows<CircleSessionException.Leaving> { runBlocking { sb.send("danach".toByteArray()) } }
        val before = pair.provider.seen.size
        assertEquals(1uL, sb.pull().cursor)
        assertEquals(before, pair.provider.seen.size, "drained: the provider is not asked")

        // A's late record meets 410; Pull observes closure.
        assertEquals(1uL, assertThrows<CircleSessionException.Closed> { runBlocking { sa.resumePending() } }.finalHead)
        assertEquals(late.messageId, sa.engine.status(sa.circleId.text).pending?.messageId)
        assertThrows<CircleSessionException.PendingRecord> { runBlocking { sa.send("noch einmal".toByteArray()) } }
        assertThrows<CircleSessionException.Closed> {
            runBlocking { sa.rotateAuthorizationKey { fail<Unit>("no key retained after closure") } }
        }
        sa.erase()
        sb.erase()
        assertEquals(Phase.ERASED, sa.engine.status(sa.circleId.text).phase)
    }

    @Test
    fun aRetentionGapBlocksAtTheDurableCursorWithoutSkipping() = runBlocking {
        val pair = ActivatedPair(dir)
        val (sa, sb) = pair.sessions
        for (text in listOf("eins", "zwei", "drei")) assertTrue(sa.send(text.toByteArray()) is SendOutcome.Accepted)
        pair.provider.expire(sa.circleId, 3uL)
        val gap = sb.pull()
        assertEquals(0uL, gap.cursor)
        assertEquals("retention_gap: sequences 1..2 expired before integration", gap.blocked)
        assertTrue(sb.events().isEmpty(), "nothing after the gap is integrated")
        val before = pair.provider.seen.size
        sb.pull()
        assertEquals(before, pair.provider.seen.size, "sticky: no further fetch")
        assertThrows<CircleSessionException.Blocked> { runBlocking { sb.send("x".toByteArray()) } }
        assertAccepted(4uL, sa.send("vier".toByteArray()))
        sb.erase(abandon = true)
    }

    /** The states of CP-MLS-001 §9 stay apart, also when a send ends with an exception. */
    @Test
    fun everyIntentIsInOneState() = runBlocking {
        val pair = ActivatedPair(dir)
        val (sa, sb) = pair.sessions
        // The Pull before the send fails: nothing was prepared.
        pair.provider.script += problem(503, "circlepost.delivery_service_unavailable", emptyMap())
        assertThrows<CirclePostException.ProblemResponse> { runBlocking { sa.send("eins".toByteArray(), "i1") } }
        assertEquals(IntentState.NotSent, sa.intentState("i1"))

        pair.provider.holdAppends = 1
        val open = sa.send("eins".toByteArray(), "i1") as SendOutcome.Pending
        assertEquals(IntentState.Unresolved(open.messageId), sa.intentState("i1"))
        assertAccepted(1uL, sb.send("B".toByteArray()))
        sa.pull()
        sa.acknowledge(1uL)
        assertEquals(IntentState.NotAccepted(open.messageId), sa.intentState("i1"))
        val again = sa.send("eins".toByteArray(), "i1") as SendOutcome.Accepted
        assertEquals(IntentState.Accepted(again.messageId, 2uL), sa.intentState("i1"))

        // The fifth state belongs to the Circle.
        assertFalse(sb.engine.status(sb.circleId.text).historyIncomplete)
        assertAccepted(3uL, sa.send("zwei".toByteArray()))
        pair.provider.expire(sa.circleId, 3uL)
        sb.pull()
        assertTrue(sb.engine.status(sb.circleId.text).historyIncomplete)
    }

    /** Errors of the engine reach the caller as the core names them; a problem outside a send is the client's. */
    @Test
    fun otherErrorsKeepTheirMeaning() = runBlocking {
        val pair = ActivatedPair(dir)
        val sa = pair.sessions[0]
        pair.provider.script += problem(503, "circlepost.delivery_service_unavailable", mapOf("Retry-After" to "7"))
        val e = assertThrows<CirclePostException.ProblemResponse> { runBlocking { sa.pull() } }
        assertEquals(503 to 7uL, e.problem.status to e.retryAfterSeconds)
        val unknown = CircleSession(sa.engine, sa.client, sa.credential, CircleId.random())
        assertThrows<SessionException.Engine> { runBlocking { unknown.pull() } }
        Unit
    }
}
