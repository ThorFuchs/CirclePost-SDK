// Formation abort after provisioning (CP-FP-001 §6), expiry of a pending
// authorization key rotation (CP-KL-001, 3600 s), the per-Member rate limits
// with Retry-After, and a Circle of the maximum size, 8 members, against a
// local CirclePost provider. Port of the Swift GapClosingInteropTests. Local
// interop evidence only; no conformance claim.
package org.circlepost.interop

import java.nio.file.Path
import kotlinx.coroutines.runBlocking
import org.circlepost.AuthorizationKey
import org.circlepost.AuthorizationKeyRotationStatus
import org.circlepost.CircleId
import org.circlepost.CirclePostException
import org.circlepost.CircleSessionException
import org.circlepost.CircleState
import org.circlepost.FormationDeliveryRun
import org.circlepost.LeaveOutcome
import org.circlepost.MemberCredential
import org.circlepost.MessageId
import org.circlepost.SendOutcome
import org.circlepost.assertAccepted
import org.circlepost.mls.DeliveryObservation
import org.circlepost.mls.FormationStage
import org.circlepost.mls.Phase
import org.circlepost.texts
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Tag
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir

@Tag("interop")
class GapClosingInteropTest {
    /** Calls [request] until the provider refuses with a rate limit; the number of answers and the refusal. */
    private suspend fun untilLimited(most: Int, request: suspend () -> Unit): Pair<Long, CirclePostException.ProblemResponse> {
        for (answered in 0L..most) {
            try {
                request()
            } catch (e: CirclePostException.ProblemResponse) {
                if (e.problem.code != "circlepost.rate_limited") throw e
                assertEquals(429, e.problem.status)
                return answered to e
            }
        }
        error("no rate limit after $most requests")
    }

    @Test
    fun theCreatorAbortsAfterProvisioningAndBothSidesStop(@TempDir dir: Path) = runBlocking {
        val harness = Harness.fromEnvironment()
        val members = harness.formed(listOf("Anna", "Ben"), dir)
        val (a, b) = members
        val pending = (harness.fastDriver(a, 0uL).run(a.formationId) as FormationDeliveryRun.Deferred).status
        assertEquals(DeliveryObservation.PENDING, pending.delivery?.observation)
        val circle = CircleId.parse(pending.circleId!!)

        // The creator changes their mind before the invitee confirms. The
        // core schedules the provider abort; waits advance the test clock.
        assertNotNull(a.engine.formationAbort(a.formationId, "changed my mind", true, harness.clock.now).status.stopped)
        val creator = (harness.fastDriver(a, 600uL).run(a.formationId) as FormationDeliveryRun.Idle).status
        assertEquals(DeliveryObservation.ABORTED, creator.delivery?.observation)
        assertTrue(creator.mlsStateErased, "an aborted formation discards keys and MLS state")
        val invitee = (harness.fastDriver(b, 600uL).run(b.formationId) as FormationDeliveryRun.Idle).status
        assertEquals(DeliveryObservation.ABORTED, invitee.delivery?.observation)
        assertNotEquals(FormationStage.ACTIVATED, invitee.stage)

        // The Circle was never activated: Core is not served.
        for (m in members) {
            val e = assertThrows<CirclePostException.ProblemResponse> { runBlocking { harness.client.head(circle, m.credential) } }
            assertEquals(404 to "circlepost.resource_not_found", e.problem.status to e.problem.code)
        }
    }

    @Test
    fun aPendingRotationExpiresAndTheOldKeyStays(@TempDir dir: Path) = runBlocking {
        val harness = Harness.fromEnvironment()
        val members = harness.formed(listOf("Anna", "Ben"), dir)
        val circle = harness.activate(members)
        val a = members[0]
        val client = harness.client
        val sa = harness.session(a, circle)

        // Phase 1 succeeds; the app crashes before Phase 2 and comes back after more than an hour.
        val retained = AuthorizationKey.generate()
        val pending = client.registerKeyRotation(circle, retained.keyId, rotationBody(retained), a.credential)
        assertEquals(AuthorizationKeyRotationStatus.State.PENDING, pending.state)
        harness.advanceClock(3600uL)
        val expired = assertThrows<CircleSessionException.RotationExpired> { runBlocking { sa.rotateAuthorizationKey(retained) {} } }
        assertEquals(retained.keyId.text, expired.newKeyId)

        // The old key is still the active key; the expired one is never accepted.
        assertEquals(CircleState.ACTIVE, client.head(circle, a.credential).state)
        val refused = assertThrows<CirclePostException.ProblemResponse> {
            runBlocking { client.head(circle, MemberCredential(a.credential.memberId, retained)) }
        }
        assertEquals("circlepost.authorization_key_inactive", refused.problem.code)
        val rotated = sa.rotateAuthorizationKey {}
        assertNotEquals(retained.keyId, rotated.key.keyId)
        assertAccepted(1uL, sa.with(rotated).send("nach der Rotation".toByteArray()))
    }

    @Test
    fun rateLimitsDeferTheExactRecordUntilTheWindowPasses(@TempDir dir: Path) = runBlocking {
        val harness = Harness.fromEnvironment()
        val members = harness.formed(listOf("Anna", "Ben"), dir)
        val (a, b) = members
        val circle = harness.activate(members)
        val client = harness.client
        val sa = harness.session(a, circle)
        val sb = harness.session(b, circle)
        val limits = client.capabilities().limits
        // One second into a fresh minute window, so that the loops stay inside it.
        harness.advanceClock(61uL - harness.clock.now % 60uL)

        val (reads, limited) = untilLimited(100) { client.head(circle, a.credential) }
        assertEquals(limits.dataRequestsPerMemberPerMinute, reads)
        val wait = limited.retryAfterSeconds!!
        assertTrue(wait in 1uL..60uL)

        // Pull is refused too; a record prepared now stays pending with the
        // provider's Retry-After, and goes out exactly once the window passed.
        val pull = assertThrows<CirclePostException.ProblemResponse> { runBlocking { sa.pull() } }
        assertEquals("circlepost.rate_limited", pull.problem.code)
        val record = a.engine.prepareApplication(
            circle.text, 0uL, MessageId(harness.clock.now.toLong()).text, "nach der Pause".toByteArray(), "a-limited",
        )
        val deferred = sa.resumePending() as SendOutcome.Pending
        assertEquals(record.messageId to "circlepost.rate_limited", deferred.messageId to deferred.reason)
        // Retry-After counts down in whole seconds: one second less is the same window.
        assertTrue(deferred.retryAfter == wait || deferred.retryAfter == wait - 1uL, "${deferred.retryAfter} after $wait")

        // The control lane is separate: A registers a rotation meanwhile, B
        // repeats an exact pending one until the provider refuses.
        val key = AuthorizationKey.generate()
        client.registerKeyRotation(circle, key.keyId, rotationBody(key), a.credential)
        val bKey = AuthorizationKey.generate()
        val (control, _) = untilLimited(30) { client.registerKeyRotation(circle, bKey.keyId, rotationBody(bKey), b.credential) }
        assertEquals(limits.controlRequestsPerMemberPerMinute, control)
        sb.pull() // B's data lane is untouched

        harness.advanceClock(wait)
        assertEquals(SendOutcome.Accepted(record.messageId, 1uL), sa.resumePending())
        sb.pull()
        assertEquals(listOf("nach der Pause"), texts(sb))
    }

    @Test
    fun eightMembersFormActivateTalkUpdateAndClose(@TempDir dir: Path) = runBlocking {
        val harness = Harness.fromEnvironment()
        val names = listOf("Anna", "Ben", "Cleo", "Dina", "Emil", "Finn", "Greta", "Hugo")
        val members = harness.formed(names, dir)
        val circle = harness.activate(members)
        val sessions = members.map { harness.session(it, circle) }
        for ((i, s) in sessions.withIndex()) assertAccepted(i.toULong() + 1uL, s.send("${names[i]}: Hallo".toByteArray()))
        assertAccepted(9uL, sessions[4].selfUpdate())
        assertAccepted(10uL, sessions[7].send("Hugo: in Epoche 2".toByteArray()))
        for ((s, name) in sessions.zip(names)) {
            s.pull()
            val others = names.filter { it != name }.map { "$it: Hallo" } + if (name == "Hugo") emptyList() else listOf("Hugo: in Epoche 2")
            assertEquals(others, texts(s), name)
            val status = s.engine.status(circle.text)
            assertEquals(2uL to 10uL, status.epoch to status.cursor)
        }
        assertEquals(10uL, (sessions[2].leave() as LeaveOutcome.Left).receipt.finalHead)
        for (s in sessions) {
            assertEquals(10uL, s.pull().cursor)
            assertEquals(Phase.CLOSED, s.engine.status(circle.text).phase)
            s.erase()
        }
    }
}
