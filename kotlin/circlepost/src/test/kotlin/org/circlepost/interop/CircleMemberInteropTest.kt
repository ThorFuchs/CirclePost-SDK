// The app-facing CircleMember against a local CirclePost provider. The app
// process "dies" at the two dangerous points of a rotation (after Phase 1, and
// after the confirmation but before the key was promoted), and a fresh
// CircleMember over the reopened engine and the same store recovers. A rotation
// that expired while the app was away drops its key and the old key stays. Port
// of the Swift AppIntegrationInteropTests. Local interop evidence only; no
// conformance claim.
package org.circlepost.interop

import java.nio.file.Path
import kotlinx.coroutines.runBlocking
import org.circlepost.AuthorizationKey
import org.circlepost.AuthorizationKeySlot
import org.circlepost.CircleMember
import org.circlepost.CirclePostException
import org.circlepost.CircleSessionException
import org.circlepost.FormationId
import org.circlepost.InMemoryAuthorizationKeyStore
import org.circlepost.LeaveOutcome
import org.circlepost.SendOutcome
import org.circlepost.mls.CircleMls
import org.circlepost.mls.Phase
import org.circlepost.texts
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Tag
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir

@Tag("interop")
class CircleMemberInteropTest {
    @Test
    fun rotatesRecoversAfterCrashesAndErasesItsKeys(@TempDir dir: Path) = runBlocking {
        val harness = Harness.fromEnvironment()
        val members = harness.formed(listOf("Anna", "Ben"), dir)
        val (a, b) = members
        val circle = harness.activate(members)
        val sb = harness.session(b, circle)
        val keys = InMemoryAuthorizationKeyStore()
        val formation = FormationId.parse(a.formationId)

        /** The app starting up: the engine reopened from its file, the keys from the store. */
        fun launch() = CircleMember(
            CircleMls.open(dir.resolve("m0.sqlite").toString()), harness.client, a.credential.memberId, formation, circle, keys,
        ) { harness.clock.now }

        suspend fun says(member: CircleMember, text: String) {
            assertTrue(member.session().send(text.toByteArray()) is SendOutcome.Accepted, text)
            sb.pull()
            assertEquals(text, texts(sb).last())
        }

        fun pendingKey() = keys.load(formation, AuthorizationKeySlot.PENDING)

        // Formation hands over the key; a plain rotation promotes the new one.
        var anna = launch()
        assertFalse(anna.recover())
        anna.adopt(a.credential.key)
        says(anna, "Anna: Formationsschlüssel")
        val first = anna.rotateKey()
        assertNull(pendingKey())
        says(anna, "Anna: erste Rotation")
        val retired = assertThrows<CirclePostException.ProblemResponse> { runBlocking { harness.client.head(circle, a.credential) } }
        assertEquals("circlepost.authorization_key_inactive", retired.problem.code)

        // Crash 1: after Phase 1. The provider restarts too.
        val second = AuthorizationKey.generate()
        keys.save(second, formation, AuthorizationKeySlot.PENDING)
        val phaseOne = harness.client.registerKeyRotation(circle, second.keyId, rotationBody(second), anna.credential())
        assertEquals(first.credential.key.keyId, phaseOne.oldKeyId)
        harness.restartProvider()
        anna = launch()
        assertTrue(anna.recover())
        assertEquals(second.keyId, anna.credential().key.keyId)
        assertNull(pendingKey())
        says(anna, "Anna: nach Absturz eins")

        // Crash 2: confirmed at the provider, killed before the promotion.
        val third = AuthorizationKey.generate()
        anna.session().rotateAuthorizationKey(third) { keys.save(it, formation, AuthorizationKeySlot.PENDING) }
        assertEquals(second.keyId, anna.credential().key.keyId, "not promoted yet")
        anna = launch()
        assertTrue(anna.recover(), "Phase 1 with the retired key is refused; the confirmed retry replays")
        assertEquals(third.keyId, anna.credential().key.keyId)
        assertNull(pendingKey())
        says(anna, "Anna: nach Absturz zwei")

        // Away for more than an hour after Phase 1: the rotation expired.
        val spent = AuthorizationKey.generate()
        keys.save(spent, formation, AuthorizationKeySlot.PENDING)
        harness.client.registerKeyRotation(circle, spent.keyId, rotationBody(spent), anna.credential())
        harness.advanceClock(3600uL)
        val expired = assertThrows<CircleSessionException.RotationExpired> { runBlocking { launch().recover() } }
        assertEquals(spent.keyId.text, expired.newKeyId)
        assertNull(pendingKey(), "the spent key is dropped")
        anna = launch()
        assertFalse(anna.recover())
        assertEquals(third.keyId, anna.credential().key.keyId)
        says(anna, "Anna: alter Schlüssel gilt weiter")

        // Leave, then erase: the engine state and both key slots go.
        assertTrue(anna.leave() is LeaveOutcome.Left)
        anna.erase()
        assertEquals(Phase.ERASED, anna.engine.status(circle.text).phase)
        for (slot in AuthorizationKeySlot.entries) assertNull(keys.load(formation, slot))
    }
}
