// S12: two Kotlin endpoints (JVM, OkHttp, circlepost-mls over JNA) against a
// local CirclePost provider over real HTTP/1.1 on the loopback interface: formation
// activation (provision, both confirmations), Core Append/Fetch both ways, a
// self-update Commit, a head-changed conflict, an exact Append retry after a
// lost reply, closure by Leave and an authorization key rotation. Port of the
// Swift TwoEndpointInteropTests. Skipped unless scripts/circle-s04-interop.sh
// (CIRCLE_INTEROP_CLIENT=kotlin) started the provider. Local interop evidence
// only; no conformance claim.
package org.circle.core.interop

import kotlinx.coroutines.runBlocking
import org.circle.core.CircleSessionException
import org.circle.core.FormationProviderRun
import org.circle.core.LeaveOutcome
import org.circle.core.SendOutcome
import org.circle.mls.FormationStage
import org.circle.mls.Phase
import org.circle.mls.ProviderObservation
import org.circle.sdk.AuthorizationKey
import org.circle.sdk.CirclePostException
import org.circle.sdk.CircleId
import org.circle.sdk.CircleState
import org.circle.sdk.MemberCredential
import org.circle.sdk.MemberId
import org.circle.sdk.MessageId
import org.circle.sdk.Octets
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Tag
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir
import java.nio.file.Path

@Tag("interop")
class TwoEndpointInteropTest {
    private fun now() = System.currentTimeMillis() / 1000

    @Test
    fun twoEndpointsFormActivateAndExchangeOverTheLocalProvider(@TempDir dir: Path) = runBlocking {
        val harness = Harness.fromEnvironment()
        val client = harness.client
        val members = harness.formed(listOf("Anna", "Eva"), dir)
        val (a, b) = members

        // Discovery: the provider serves the draft.23 capabilities document.
        val caps = client.capabilities()
        assertEquals(100L, caps.maxLiveCircles)
        assertNull(caps.clientAdmission)

        // Activation (CP-FP-001 §6): creator provisions and confirms (202
        // pending), the invitee confirms (200 active), the creator confirms
        // again and observes active.
        val first = harness.driver(a, 0uL).run(a.formationId)
        assertTrue(first is FormationProviderRun.Deferred, first.toString())
        assertEquals(ProviderObservation.PENDING, (first as FormationProviderRun.Deferred).status.provider?.observation)
        val inviteeRun = harness.driver(b, 5uL).run(b.formationId) as FormationProviderRun.Idle
        assertEquals(FormationStage.ACTIVATED, inviteeRun.status.stage)
        val creatorRun = harness.driver(a, 5uL).run(a.formationId) as FormationProviderRun.Idle
        assertEquals(FormationStage.ACTIVATED, creatorRun.status.stage)
        assertTrue(creatorRun.status.keysErased && inviteeRun.status.keysErased)
        // E04: both learned the same Provider-assigned CircleID (creator from
        // the provision, the invitee from its own activation response).
        val circle = harness.pinnedCircle(members)

        val sa = harness.session(a)
        val sb = harness.session(b)
        assertEquals(circle, sa.circleId)
        val pinned = client.head(circle, a.credential)
        assertEquals(0uL, pinned.head)
        assertEquals(CircleState.ACTIVE, pinned.state)

        // Core both ways.
        assertEquals(1uL, (sa.send("Hallo Eva".toByteArray(), "a-1") as SendOutcome.Accepted).sequence)
        assertEquals(1uL, sb.pull().cursor)
        assertEquals(listOf("Hallo Eva"), plaintexts(sb))
        assertEquals(2uL, (sb.send("Hallo Anna".toByteArray()) as SendOutcome.Accepted).sequence)
        sa.pull()
        assertEquals(listOf("Hallo Anna"), plaintexts(sa))

        // Self-update Commit: both move to epoch 2 and keep talking.
        assertEquals(3uL, (sa.selfUpdate() as SendOutcome.Accepted).sequence)
        sb.pull()
        assertEquals(2uL, a.engine.status(circle.text).epoch)
        assertEquals(2uL, b.engine.status(circle.text).epoch)
        assertEquals(4uL, (sb.send("nach dem Update".toByteArray()) as SendOutcome.Accepted).sequence)
        sa.pull()
        assertEquals("nach dem Update", plaintexts(sa).last())

        // Conflict: B prepares at its (stale) head 4 after A took slot 5.
        assertEquals(5uL, (sa.send("zuerst".toByteArray()) as SendOutcome.Accepted).sequence)
        val stale = b.engine.prepareApplication(circle.text, 4uL, MessageId(now()).text, "zu spät".toByteArray(), "b-late")
        assertEquals(SendOutcome.NotAccepted(stale.messageId), sb.resumePending())
        assertEquals("zuerst", plaintexts(sb).last())

        // Exact retry after a lost reply: the first Append is stored, its
        // reply discarded; the retry of the same record replays (200).
        val record = a.engine.prepareApplication(circle.text, 5uL, MessageId(now()).text, "einmal".toByteArray(), "a-once")
        val id = MessageId.parse(record.messageId)
        val lost = client.append(circle, 5uL, id, Octets(record.bytes), a.credential)
        assertTrue(lost.created)
        val replay = client.append(circle, 5uL, id, Octets(record.bytes), a.credential)
        assertFalse(replay.created)
        assertEquals(lost.receipt, replay.receipt)
        assertEquals(SendOutcome.Accepted(record.messageId, 6uL), sa.resumePending())
        sb.pull()
        assertEquals(1, plaintexts(sb).count { it == "einmal" }, "stored once")

        // Both logs agree with the provider's head; nothing pending.
        assertEquals(6uL, client.head(circle, b.credential).head)
        for (m in members) {
            val status = m.engine.status(circle.text)
            assertEquals(6uL, status.cursor)
            assertNull(status.pending)
            assertNull(status.blocked)
        }

        // Authorization key rotation (CP-KL-001): the old key is refused afterwards.
        var retained: AuthorizationKey? = null
        val rotated = sb.rotateAuthorizationKey { retained = it }
        assertEquals(retained?.keyId, rotated.key.keyId)
        val oldKey = assertThrows<CirclePostException.ProblemResponse> { runBlocking { client.head(circle, b.credential) } }
        assertEquals(403, oldKey.problem.status)
        val sbRotated = sb.with(rotated)
        assertEquals(7uL, (sbRotated.send("neuer Schlüssel".toByteArray()) as SendOutcome.Accepted).sequence)
        sa.pull()
        assertEquals("neuer Schlüssel", plaintexts(sa).last())

        // Leave closes the Circle for everyone (CP-CL-001).
        val left = sa.leave() as LeaveOutcome.Left
        assertEquals(7uL, left.receipt.finalHead)
        assertEquals(Phase.CLOSED, a.engine.status(circle.text).phase)
        val pulled = sbRotated.pull()
        assertTrue(pulled.closedAt != null)
        assertEquals(Phase.CLOSED, b.engine.status(circle.text).phase)
        assertThrows<CircleSessionException.Closed> { runBlocking { sbRotated.send("zu spät".toByteArray()) } }
        Unit
    }

    @Test
    fun theProviderRefusesAForeignMemberAndAnUnknownCircle(@TempDir dir: Path) = runBlocking {
        val harness = Harness.fromEnvironment()
        val client = harness.client
        val members = harness.formed(listOf("Anna", "Eva"), dir)
        val (a, b) = members
        // Before provisioning no CircleID exists; no Circle authenticates anybody.
        val unknown = CircleId.random()
        val before = assertThrows<CirclePostException.ProblemResponse> { runBlocking { client.head(unknown, a.credential) } }
        assertEquals("circlepost.authentication_failed", before.problem.code)
        assertThrows<CircleSessionException.CircleIdNotAssigned> { harness.session(a) }
        harness.driver(a, 0uL).run(a.formationId)
        // The creator pinned the CircleID from its provision answer; the
        // invitee has not asked the provider yet and knows none.
        val circle = requireNotNull(harness.driver(a, 0uL).pinnedCircleId(a.formationId))
        assertNull(b.engine.formationStatus(b.formationId).circleId)
        // The FormationID is no ordinary address.
        val byFormation = assertThrows<CirclePostException.ProblemResponse> {
            runBlocking { client.head(CircleId.parse(a.formationId), a.credential) }
        }
        assertEquals(401, byFormation.problem.status)
        // A credential that is not on the roster is refused after provisioning.
        val foreign = MemberCredential(MemberId.parse("CQkJCQkJCQkJCQkJCQkJCQ"), AuthorizationKey.generate())
        val refused = assertThrows<CirclePostException.ProblemResponse> { runBlocking { client.head(circle, foreign) } }
        assertEquals(401, refused.problem.status)
    }

    @Test
    fun threeMembersFormAndTalkAfterAProviderRestart(@TempDir dir: Path) = runBlocking {
        val harness = Harness.fromEnvironment()
        val members = harness.formed(listOf("Anna", "Eva", "Ben"), dir)
        val circle = harness.activate(members)
        val sessions = members.map { harness.session(it, circle) }
        assertTrue(sessions[2].send("von Ben".toByteArray()) is SendOutcome.Accepted)
        harness.restartProvider()
        for (s in sessions.take(2)) {
            s.pull()
            assertEquals(listOf("von Ben"), plaintexts(s))
        }
        assertEquals(2uL, (sessions[0].send("nach dem Neustart".toByteArray()) as SendOutcome.Accepted).sequence)
        for (s in sessions.drop(1)) {
            s.pull()
            assertEquals("nach dem Neustart", plaintexts(s).last())
        }
    }
}
