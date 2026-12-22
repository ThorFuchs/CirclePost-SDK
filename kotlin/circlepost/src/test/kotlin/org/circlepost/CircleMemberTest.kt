// CircleMember against the in-process FakeProvider: rotation promotes only
// once confirmed, recover() finishes a rotation interrupted after Phase 1 or
// after confirmation, an expired rotation drops its key, and erasing the
// Circle deletes its keys. Also the engine's storage directory.
package org.circlepost

import java.nio.file.Files
import java.nio.file.Path
import kotlinx.coroutines.runBlocking
import org.circlepost.mls.Phase
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir

class CircleMemberTest {
    @TempDir
    lateinit var dir: Path

    private val pair by lazy { ActivatedPair(dir) }
    private val session get() = pair.sessions[0]
    private val provider get() = pair.provider
    private val keys = InMemoryAuthorizationKeyStore()

    private fun member() = CircleMember(
        session.engine, session.client, session.credential.memberId, FormationId.parse(pair.members[0].formationId), session.circleId, keys,
    )

    private fun adopted() = member().also { it.adopt(session.credential.key) }

    private fun CircleMember.keyId(slot: AuthorizationKeySlot) = keys.load(formationId, slot)?.keyId

    @Test
    fun rotateKeyPromotesTheConfirmedKeyAndTheOldKeyIsRetired() = runBlocking {
        val a = adopted()
        assertFalse(a.recover(), "nothing pending")
        val rotated = a.rotateKey()
        val active = a.keyId(AuthorizationKeySlot.ACTIVE)!!
        assertNotEquals(session.credential.key.keyId, active)
        assertEquals(active, rotated.credential.key.keyId)
        assertNull(a.keyId(AuthorizationKeySlot.PENDING))
        assertEquals(mapOf(active.text to true), provider.rotations(a.circleId))
        assertAccepted(1uL, a.session().send("neu".toByteArray()))
        val refused = assertThrows<CirclePostException.ProblemResponse> { runBlocking { session.pull() } }
        assertEquals("circlepost.authorization_key_inactive", refused.problem.code)
    }

    @Test
    fun recoverFinishesARotationInterruptedAfterPhaseOne() = runBlocking {
        val a = adopted()
        // The app stored the new key and registered it, then was killed.
        val next = AuthorizationKey.generate()
        keys.save(next, a.formationId, AuthorizationKeySlot.PENDING)
        val body = """{"algorithm":"ed25519","publicKey":"${next.publicKeyBase64Url}"}""".octets()
        session.client.registerKeyRotation(a.circleId, next.keyId, body, session.credential)
        assertEquals(mapOf(next.keyId.text to false), provider.rotations(a.circleId))

        val restarted = member()
        assertTrue(restarted.recover())
        assertEquals(next.keyId, restarted.keyId(AuthorizationKeySlot.ACTIVE))
        assertNull(restarted.keyId(AuthorizationKeySlot.PENDING))
        assertEquals(mapOf(next.keyId.text to true), provider.rotations(a.circleId))
        assertFalse(restarted.recover())
    }

    @Test
    fun recoverSettlesARotationConfirmedBeforeTheKeyWasPromoted() = runBlocking {
        val a = adopted()
        val next = AuthorizationKey.generate()
        session.rotateAuthorizationKey(next) { keys.save(it, a.formationId, AuthorizationKeySlot.PENDING) }
        assertEquals(session.credential.key.keyId, a.keyId(AuthorizationKeySlot.ACTIVE))
        // Phase 1 with the retired key is refused; the confirmed retry replays.
        assertTrue(a.recover())
        assertEquals(next.keyId, a.keyId(AuthorizationKeySlot.ACTIVE))
        assertNull(a.keyId(AuthorizationKeySlot.PENDING))
        assertEquals(listOf("PUT", "POST"), provider.seen.takeLast(2).map { it.method })
        assertAccepted(1uL, a.session().send("weiter".toByteArray()))
        // Killed between promotion and clearing the pending slot.
        keys.save(next, a.formationId, AuthorizationKeySlot.PENDING)
        val before = provider.seen.size
        assertTrue(a.recover())
        assertNull(a.keyId(AuthorizationKeySlot.PENDING))
        assertEquals(before, provider.seen.size)
    }

    @Test
    fun anExpiredRotationDropsThePendingKeyAndKeepsTheActiveOne() = runBlocking {
        val a = adopted()
        val spent = AuthorizationKey.generate()
        keys.save(spent, a.formationId, AuthorizationKeySlot.PENDING)
        provider.script += problem(409, "circlepost.authorization_key_rotation_conflict")
        provider.script += problem(410, "circlepost.authorization_key_rotation_expired")
        val e = assertThrows<CircleSessionException.RotationExpired> { runBlocking { a.recover() } }
        assertEquals(spent.keyId.text, e.newKeyId)
        assertNull(a.keyId(AuthorizationKeySlot.PENDING))
        assertEquals(session.credential.key.keyId, a.keyId(AuthorizationKeySlot.ACTIVE))
        assertNotEquals(spent.keyId, a.rotateKey().credential.key.keyId)
    }

    @Test
    fun eraseDeletesTheCirclesKeys() {
        val a = adopted()
        keys.save(AuthorizationKey.generate(), a.formationId, AuthorizationKeySlot.PENDING)
        a.erase(abandon = true)
        assertEquals(Phase.ERASED, a.engine.status(a.circleId.text).phase)
        for (slot in AuthorizationKeySlot.entries) assertNull(a.keyId(slot))
        assertThrows<NoAuthorizationKeyException> { a.session() }
    }

    @Test
    fun theEngineOpensInItsOwnDirectory() {
        val directory = dir.resolve("a/Circle")
        CircleStorage.openEngine(directory.toFile()).close()
        assertTrue(Files.exists(directory.resolve("circle-mls.sqlite")))
        CircleStorage.openEngine(directory.toFile()).close() // reopens
    }
}
