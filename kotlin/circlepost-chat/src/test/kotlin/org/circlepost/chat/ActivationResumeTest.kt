package org.circlepost.chat

import java.io.File
import kotlinx.coroutines.runBlocking
import org.circlepost.CirclePostClient
import org.circlepost.DeliveryOrigin
import org.circlepost.FAKE_ORIGIN
import org.circlepost.FakeProvider
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertInstanceOf
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.io.TempDir

/** An invitee that asked in vain until its attempts were used up, because the creator reached the server late. */
class ActivationResumeTest {
    @TempDir
    lateinit var dir: File

    @Test
    fun aLaterRunGoesOnAfterTheAttemptsWereUsedUp() = runBlocking {
        val provider = FakeProvider()
        var now = (System.currentTimeMillis() / 1000 - 3000).toULong()
        val mesh = ChatMesh(2, dir, clock = { now }) { CirclePostClient(DeliveryOrigin(it), provider) }
        val (creator, invitee) = mesh.devices
        val id = mesh.form(listOf("Anna", "Eva"), FAKE_ORIGIN)[0].formationId

        // The creator has not registered the Circle yet.
        var last: ActivationProgress = ActivationProgress.Activated
        repeat(40) {
            last = invitee.activate(id, maxWait = 0uL)
            now += 60uL
        }
        val waiting = assertInstanceOf(ActivationProgress.Waiting::class.java, last)
        assertTrue("episode budget" in waiting.reason, waiting.reason)

        assertInstanceOf(ActivationProgress.Waiting::class.java, creator.activate(id, maxWait = 0uL))
        var sleeps = 0
        val sleep: suspend (ULong) -> Unit = {
            now += it
            check(++sleeps < 20) { "still waiting" }
        }
        assertEquals(ActivationProgress.Activated, invitee.activateUntilSettled(id, sleep = sleep))
        now += 60uL
        assertEquals(ActivationProgress.Activated, creator.activateUntilSettled(id, sleep = sleep))
    }
}
