// CSDK-CA-001 (PROPOSED) over real loopback HTTP: the candidate optional
// profile CP-CA-001 with the enrollment-token attester against a local
// provider started by CIRCLE_INTEROP_CLIENT=kotlin
// CIRCLE_INTEROP_ADMISSION=provision|provision,activation
// scripts/circle-s04-interop.sh. Port of the Swift AdmissionInteropTests.
// Skipped without an admission configuration. Local interop evidence only; no
// conformance claim (CP-CA-001 §9 stays NOT_RUN).
package org.circle.core.interop

import kotlinx.coroutines.runBlocking
import org.circle.core.AdmissionAttester
import org.circle.core.AdmissionWallet
import org.circle.core.EnrollmentTokenAttester
import org.circle.core.FormationProviderRun
import org.circle.mls.FormationStage
import org.circle.sdk.CirclePostException
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Assumptions.assumeTrue
import org.junit.jupiter.api.Tag
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir
import java.nio.file.Files
import java.nio.file.Path

@Tag("interop")
class AdmissionInteropTest {
    @Test
    fun enrollmentTokensAdmitAFormationAndAMissingTokenIsRefused(@TempDir dir: Path) = runBlocking {
        val harness = Harness.fromEnvironment()
        val enrollment = System.getenv("CIRCLEPOST_S04_ENROLLMENT")
        assumeTrue(enrollment != null, "no admission configuration (CIRCLE_INTEROP_ADMISSION)")
        val client = harness.client
        val capability = client.capabilities().clientAdmission
        assertNotNull(capability, "the provider advertises clientAdmission")
        capability!!
        val attester = EnrollmentTokenAttester.fromBase64Url(enrollment!!)
        fun profile(name: String): Path = Files.createDirectories(dir.resolve("profile-$name"))
        fun wallet(name: String, attesters: List<AdmissionAttester> = listOf(attester)) =
            AdmissionWallet(profile(name).toFile(), client, capability, attesters, clock = { harness.clock.now })

        // A wrong enrollment token gets no tokens.
        val stranger = wallet("stranger", listOf(EnrollmentTokenAttester(ByteArray(32) { 1 })))
        val rejected = assertThrows<CirclePostException.ProblemResponse> { runBlocking { stranger.prepare() } }
        assertEquals(403, rejected.problem.status)
        assertEquals("circlepost.admission_rejected", rejected.problem.code)
        assertEquals(0, stranger.available())

        // Without a token the provision is refused and the core pauses.
        val refused = harness.formed(listOf("Eve", "Finn"), profile("refused"))
        val run = harness.driver(refused[0], 0uL).run(refused[0].formationId)
        assertTrue(run is FormationProviderRun.Idle, run.toString())
        val paused = (run as FormationProviderRun.Idle).status
        assertNull(paused.circleId, "nothing was reserved")
        assertNotEquals(FormationStage.ACTIVATED, paused.stage)

        // With one wallet per member profile the formation activates.
        val members = harness.formed(listOf("Anna", "Ben"), profile("admitted"))
        val wallets = listOf(wallet("anna"), wallet("ben"))
        val circle = harness.activate(members, wallets)
        val max = minOf(capability.maxTokensPerRequest, 64L).toInt()
        val activation = capability.requiredForActivation
        assertEquals(if (activation) max - 2 else max - 1, wallets[0].available(), "one token for provision, one more if activation requires it")
        assertEquals(if (activation) max - 1 else 0, wallets[1].available(), "the invitee spends a token only when activation requires one")

        // The admitted Circle serves Core as usual.
        harness.session(members[0], circle).send("admitted".toByteArray())
        val other = harness.session(members[1], circle)
        other.pull()
        assertEquals(listOf("admitted"), plaintexts(other))
    }
}
