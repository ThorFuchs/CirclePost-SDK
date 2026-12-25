package org.circlepost.chat

import java.io.File
import kotlinx.coroutines.runBlocking
import org.circlepost.mls.CircleMlsException
import org.circlepost.mls.FormationStage
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertInstanceOf
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir

private const val ORIGIN = "https://provider.circle.test"

class FormationHubTest {
    @TempDir
    lateinit var dir: File

    @Test
    fun threeDevicesFormOverTheMesh() {
        val names = listOf("Anna", "Ben", "Cleo")
        val mesh = ChatMesh(3, dir)
        val records = mesh.form(names, ORIGIN)
        assertEquals(1, records.map { it.formationId }.toSet().size)
        for ((i, device) in mesh.devices.withIndex()) {
            val status = device.status(records[i].formationId)
            assertEquals(FormationStage.READINESS_COMPLETE, status.stage)
            assertEquals(3u, status.readinessCount)
            val saved = device.records().single()
            assertEquals(names.toSet(), saved.labels.values.toSet())
            assertEquals(names[i], saved.ownLabel)
            assertEquals(ORIGIN, saved.deliveryOrigin)
            assertEquals(i == 0, saved.creator)
            assertEquals(null, saved.circleId, "no provider has answered yet")
            assertEquals(listOf(saved.formationId), device.formingIds())
        }
        assertTrue(EnvelopeDisposition.NotForThisDevice in mesh.dispositions, "a broadcast reaches devices without the key")

        // Re-presented envelopes change nothing.
        for (device in mesh.devices) device.hub.retransmit(device.formingIds())
        mesh.pump()
        for (device in mesh.devices) assertEquals(FormationStage.READINESS_COMPLETE, device.status(records[0].formationId).stage)
    }

    @Test
    fun garbageChangesNothing() {
        val hub = ChatMesh(1, dir).devices[0].hub
        assertInstanceOf(EnvelopeDisposition.Rejected::class.java, hub.receive("{}".toByteArray()))
        assertEquals(0, hub.deferredCount)
    }

    @Test
    fun cancellingBeforeBindingStopsLocally() {
        val mesh = ChatMesh(2, dir)
        val (creator, invitee) = mesh.devices
        val created = creator.createCircle("Anna", listOf("Ben"), ORIGIN)
        val (record, _) = invitee.scanInvitation(creator.hub.pairingQr(created.formationId, mesh.openSlot(created, "Ben")))
        invitee.stop(record.formationId)
        assertNotNull(invitee.records().single().stopped)
        assertEquals(emptyList<String>(), invitee.formingIds())
    }

    @Test
    fun twoDevicesFormByCode() {
        val mesh = ChatMesh(2, dir)
        val (creator, invitee) = mesh.devices
        val created = creator.createCircle("Anna", listOf("Ben"), ORIGIN)
        val slot = mesh.openSlot(created, "Ben")
        val offer = creator.hub.offerCode(created.formationId, slot)
        assertEquals(offer.code.take(3), offer.nameplate)
        assertFalse(invitee.enterCode(offer.code.lowercase()), "the announce is still on the carrier")
        mesh.pump()

        assertEquals(listOf(1, 0, 1, 0), mesh.codeEvents.map { it.first })
        val joined = mesh.codeEvents[2].second as CodeEvent.Joined
        assertEquals(CodeEvent.Started(offer.nameplate), mesh.codeEvents[0].second)
        assertEquals(CodeEvent.Answered(slot), mesh.codeEvents[1].second)
        assertEquals(CodeEvent.Verified(slot, joined.sas), mesh.codeEvents[3].second)
        assertEquals(created.formationId, joined.formationId)

        assertFalse(invitee.codeJoined(joined.formationId).creator)
        creator.hub.confirmCode(slot)
        mesh.pump()
        invitee.hub.consent(joined.formationId)
        mesh.pump()
        creator.hub.finalizeFormation(created.formationId)
        mesh.pump()
        for (device in mesh.devices) assertEquals(FormationStage.READINESS_COMPLETE, device.status(created.formationId).stage)
    }

    @Test
    fun aWrongCodeStoresNothing() {
        val mesh = ChatMesh(2, dir)
        val (creator, invitee) = mesh.devices
        val created = creator.createCircle("Anna", listOf("Ben"), ORIGIN)
        val slot = mesh.openSlot(created, "Ben")
        val code = creator.hub.offerCode(created.formationId, slot).code
        mesh.pump()
        assertTrue(invitee.enterCode(code.dropLast(1) + if (code.endsWith("0")) "1" else "0"), "the announce was remembered")
        mesh.pump()
        assertEquals(CodeEvent.WrongCode(null, null), mesh.codeEvents.last().second)
        assertEquals(emptyList<CircleRecord>(), invitee.records())
        assertThrows<CircleMlsException> { creator.hub.confirmCode(slot) }
    }

    @Test
    fun cancelledAndReplacedCodesEndTheirRuns() {
        val mesh = ChatMesh(2, dir)
        val (creator, invitee) = mesh.devices
        val created = creator.createCircle("Anna", listOf("Ben"), ORIGIN)
        val slot = mesh.openSlot(created, "Ben")
        val first = creator.hub.offerCode(created.formationId, slot)
        invitee.enterCode(first.code)
        invitee.cancelCodeEntry()
        mesh.pump()
        assertEquals(0, mesh.codeEvents.size)

        // A malformed code leaves a waiting entry alone; a new code replaces it.
        invitee.enterCode(first.code)
        assertThrows<CircleMlsException> { invitee.enterCode("nope") }
        invitee.enterCode(creator.hub.offerCode(created.formationId, slot).code)
        mesh.pump()
        assertInstanceOf(CodeEvent.Verified::class.java, mesh.codeEvents.last().second)

        // Showing Q1 instead ends the code run.
        creator.hub.pairingQr(created.formationId, slot)
        assertThrows<CircleMlsException> { creator.hub.confirmCode(slot) }
    }

    @Test
    fun threeRejectedRunsStopCodesUntilThePersonContinues() {
        val mesh = ChatMesh(4, dir)
        val creator = mesh.devices[0]
        val created = creator.createCircle("Anna", listOf("Ben"), ORIGIN)
        val slot = mesh.openSlot(created, "Ben")
        for (run in 1..3) {
            mesh.devices[run].enterCode(creator.hub.offerCode(created.formationId, slot).code)
            mesh.pump()
            assertEquals(run, creator.hub.rejectCode(slot))
        }
        assertThrows<CodePairingStoppedException> { creator.hub.offerCode(created.formationId, slot) }
        creator.hub.continueCodePairing(created.formationId, slot)
        creator.hub.offerCode(created.formationId, slot)
    }

    /**
     * The scan does not know the origin yet, so activation must not use the
     * record as the scan left it.
     */
    @Test
    fun anInvitedDeviceActivatesWithoutAskingForTheStatusFirst() {
        class Asked(val origin: String) : Exception()
        val mesh = ChatMesh(2, dir) { throw Asked(it) }
        val (creator, invitee) = mesh.devices
        val id = creator.createCircle("Anna", listOf("Ben"), "https://provider.circle.test").formationId
        val slot = creator.hub.status(id).slots.single { !it.own }.slotId
        val (_, q2) = invitee.scanInvitation(creator.hub.pairingQr(id, slot))
        creator.hub.scanResponse(id, q2)
        mesh.pump()
        invitee.hub.consent(id)
        mesh.pump()
        creator.hub.finalizeFormation(id)
        mesh.pump()
        val asked = assertThrows<Asked> { runBlocking { invitee.activate(id) } }
        assertEquals("https://provider.circle.test", asked.origin)
    }
}
