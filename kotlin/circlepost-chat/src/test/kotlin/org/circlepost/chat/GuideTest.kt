package org.circlepost.chat

import java.io.File
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import org.circlepost.CirclePostClient
import org.circlepost.CircleStorage
import org.circlepost.DeliveryOrigin
import org.circlepost.InMemoryAuthorizationKeyStore
import org.circlepost.LeaveOutcome
import org.circlepost.NoAuthorizationKeyException
import org.circlepost.OkHttpTransport
import org.circlepost.SendOutcome
import org.circlepost.mls.EventKind
import org.circlepost.mls.FormationStage
import org.circlepost.mls.IntentState
import org.circlepost.mls.Phase
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertInstanceOf
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.condition.EnabledIfEnvironmentVariable
import org.junit.jupiter.api.io.TempDir

/**
 * The code of the guides in docs/guides, against a local Delivery Service that
 * scripts/guide-tests.sh starts. docs/build.sh compares every part between
 * "guide:" lines with its page.
 */
@EnabledIfEnvironmentVariable(named = "CIRCLEPOST_S04_PORT", matches = ".+")
class GuideTest {
    @TempDir
    lateinit var dir: File

    @Test
    fun firstCircle(): Unit = runBlocking {
        val server = System.getenv("CIRCLEPOST_S04_ORIGIN")
        val transport = OkHttpTransport.loopback(System.getenv("CIRCLEPOST_S04_PORT").toInt())!!
        val mesh = ChatMesh(2, dir) { CirclePostClient(DeliveryOrigin(it), transport) }
        val (anna, eva) = mesh.devices

        val directory = File(dir, "open")
        val keys = InMemoryAuthorizationKeyStore()
        // guide: open
        val device = ChatDevice(
            engine = CircleStorage.openEngine(File(directory, "engine")),
            store = FileChatStore(File(directory, "chat")),
            keys = keys,
            makeClient = { origin -> CirclePostClient(DeliveryOrigin(origin), transport) },
        )
        // guide: end
        assertEquals(0, device.records().size)

        // guide: create
        val circle = anna.createCircle(ownLabel = "Anna", otherLabels = listOf("Eva"), deliveryOrigin = server)
        val slot = anna.status(circle.formationId).slots.first { !it.own }
        val invitation = anna.hub.pairingQr(circle.formationId, slot.slotId)
        // guide: end

        // guide: join
        val (joined, answer) = eva.scanInvitation(invitation)
        // guide: end

        // guide: answer
        anna.hub.scanResponse(circle.formationId, answer)
        // guide: end
        mesh.pump()

        // guide: consent
        if (eva.status(joined.formationId).stage == FormationStage.AWAITING_CONSENT) {
            eva.hub.consent(joined.formationId)
        }
        // guide: end
        mesh.pump()

        // guide: finalize
        if (anna.status(circle.formationId).stage == FormationStage.ALL_BOUND) {
            anna.hub.finalizeFormation(circle.formationId)
        }
        // guide: end
        mesh.pump()

        val evaActivation = async { eva.activateUntilSettled(joined.formationId) }
        // guide: activate
        val progress = anna.activateUntilSettled(circle.formationId)
        check(progress == ActivationProgress.Activated) { "not active: $progress" }
        // guide: end
        assertEquals(ActivationProgress.Activated, evaActivation.await())

        val evaMember = eva.chat(joined.formationId).member
        // guide: member
        val member = anna.chat(circle.formationId).member
        member.recover()
        val session = member.session()
        // guide: end

        // guide: send
        when (val outcome = session.send("Hello Eva".encodeToByteArray(), intentRef = "message-1")) {
            is SendOutcome.Accepted -> println("stored as number ${outcome.sequence}")
            is SendOutcome.NotAccepted -> println("somebody else was faster: send it again")
            is SendOutcome.Pending -> println("no answer yet: call resumePending() later")
        }
        // guide: end
        assertInstanceOf(IntentState.Accepted::class.java, session.intentState("message-1"))

        val received = mutableListOf<String>()
        val store = { text: String -> received += text }
        evaMember.session().let { session ->
            // guide: pull
            session.pull()
            for (event in session.events()) {
                val text = event.plaintext
                if (event.kind == EventKind.APPLICATION && text != null) store(text.decodeToString())
                session.acknowledge(event.sequence)
            }
            // guide: end
            assertEquals(0, session.events().size)
        }
        assertEquals(listOf("Hello Eva"), received)

        // guide: state
        when (session.intentState("message-1")) {
            is IntentState.Accepted -> println("stored on the server")
            is IntentState.NotSent, is IntentState.NotAccepted -> println("not sent: the person may send it again")
            is IntentState.Unresolved -> println("being sent: nobody knows yet")
        }
        // guide: end

        // guide: resume
        session.resumePending()?.let { println("the open message is settled: $it") }
        // guide: end

        // guide: rotate
        val renewed = member.rotateKey()
        // guide: end
        assertInstanceOf(SendOutcome.Accepted::class.java, renewed.send("with a new key".encodeToByteArray()))

        // guide: leave
        when (val outcome = member.leave()) {
            is LeaveOutcome.Left -> println("closed at number ${outcome.receipt.finalHead}")
            is LeaveOutcome.Pending -> println("no answer yet: call leave() again")
        }
        // guide: end
        evaMember.session().pull()
        assertEquals(Phase.CLOSED, evaMember.engine.status(evaMember.circleId.text).phase)

        // guide: erase
        member.erase()
        // guide: end
        assertThrows<NoAuthorizationKeyException> { member.session() }
    }
}
