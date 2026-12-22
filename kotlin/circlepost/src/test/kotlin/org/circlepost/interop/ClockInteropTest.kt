// Time-dependent lifecycle against a local CirclePost provider with a loopback
// test clock: a never accepted record is released once its admission window is
// over (CP-MLS-001 §9), a retention gap blocks the lagging endpoint at its
// durable cursor, and a closed Circle expires. Port of the Swift
// ClockInteropTests. Local interop evidence only; no conformance claim.
package org.circlepost.interop

import java.nio.file.Path
import kotlinx.coroutines.runBlocking
import org.circlepost.CirclePostClient
import org.circlepost.CirclePostException
import org.circlepost.CirclePostTransport
import org.circlepost.CircleSession
import org.circlepost.CircleSessionException
import org.circlepost.DeliveryOrigin
import org.circlepost.LeaveOutcome
import org.circlepost.SendOutcome
import org.circlepost.TransportException
import org.circlepost.assertAccepted
import org.circlepost.texts
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Tag
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir

@Tag("interop")
class ClockInteropTest {
    @Test
    fun anExpiredRecordInAQuietCircleIsReleased(@TempDir dir: Path) = runBlocking {
        val harness = Harness.fromEnvironment()
        val members = harness.formed(listOf("Anna", "Ben"), dir)
        val (a, b) = members
        val circle = harness.activate(members)
        // Loses every Append before it reaches the provider.
        val losing = CirclePostTransport { request, limit ->
            if (request.method == "POST" && "/messages?" in request.targetUri) throw TransportException.Network("lost")
            harness.transport.send(request, limit)
        }
        val offline = CirclePostClient(DeliveryOrigin(harness.origin), losing, clock = { harness.clock.now.toLong() })
        val lost = CircleSession(a.engine, offline, a.credential, circle) { harness.clock.now }.send("verloren".toByteArray())

        harness.advanceClock(86_401uL)
        val sa = harness.session(a, circle)
        val sb = harness.session(b, circle)
        assertEquals(SendOutcome.NotAccepted((lost as SendOutcome.Pending).messageId), sa.resumePending())
        assertAccepted(1uL, sa.send("neu".toByteArray()))
        assertNull(sb.pull().blocked)
        assertEquals(listOf("neu"), texts(sb))
    }

    @Test
    fun aRetentionGapBlocksTheLaggingMemberAndClosureExpires(@TempDir dir: Path) = runBlocking {
        val harness = Harness.fromEnvironment()
        val members = harness.formed(listOf("Anna", "Ben"), dir)
        val (a, b) = members
        val circle = harness.activate(members)
        val client = harness.client
        val sa = harness.session(a, circle)
        val sb = harness.session(b, circle)
        val retention = client.head(circle, a.credential).minimumRetentionSeconds.toULong()
        for ((i, text) in listOf("eins", "zwei", "drei").withIndex()) assertAccepted(i.toULong() + 1uL, sa.send(text.toByteArray()))
        // B never pulls; the three records outlive the retention period.
        harness.advanceClock(retention + 1uL)

        val gap = sb.pull()
        assertEquals(0uL, gap.cursor)
        assertEquals(0, gap.integrated)
        assertEquals("retention_gap: sequences 1..3 expired before integration", gap.blocked)
        assertNotNull(b.engine.status(circle.text).blocked)
        val head = client.head(circle, b.credential)
        assertEquals(3uL to 4uL, head.head to head.retentionFloor)
        assertThrows<CircleSessionException.Blocked> { runBlocking { sb.send("Ben".toByteArray()) } }
        // Sticky: a later Pull does not skip or resume.
        assertEquals(0uL, sb.pull().cursor)

        // A is reconciled at the head and keeps going; B can only abandon.
        assertAccepted(4uL, sa.send("vier".toByteArray()))
        sb.erase(abandon = true)
        assertEquals(4uL, (sa.leave() as LeaveOutcome.Left).receipt.finalHead)
        sa.erase()

        // After closedAt + R the Circle is a generic 404.
        harness.advanceClock(retention + 1uL)
        for (m in members) {
            val e = assertThrows<CirclePostException.ProblemResponse> { runBlocking { client.head(circle, m.credential) } }
            assertEquals(404 to "circlepost.resource_not_found", e.problem.status to e.problem.code)
        }
    }
}
