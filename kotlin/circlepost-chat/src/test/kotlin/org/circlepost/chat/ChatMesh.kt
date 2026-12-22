// An in-memory carrier for tests: every envelope a device emits goes to every
// other device, as a nearby mesh would deliver it.
package org.circlepost.chat

import java.io.File
import org.circlepost.CirclePostClient
import org.circlepost.CircleStorage
import org.circlepost.InMemoryAuthorizationKeyStore
import org.circlepost.mls.FormationStage
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.fail

class ChatMesh(
    count: Int,
    directory: File,
    clock: () -> ULong = { (System.currentTimeMillis() / 1000).toULong() },
    makeClient: (String) -> CirclePostClient = { error("no provider in this test") },
) {
    val devices: List<ChatDevice> = List(count) { i ->
        val dir = File(directory, "device$i")
        ChatDevice(CircleStorage.openEngine(File(dir, "engine")), FileChatStore(File(dir, "chat")), InMemoryAuthorizationKeyStore(), makeClient, clock)
    }
    private val queue = ArrayDeque<Pair<Int, ByteArray>>()
    val dispositions = mutableListOf<EnvelopeDisposition>()

    /** Code-pairing events by device, in delivery order. */
    val codeEvents = mutableListOf<Pair<Int, CodeEvent>>()

    init {
        for ((i, device) in devices.withIndex()) device.hub.connect { envelopes -> envelopes.forEach { queue += i to it } }
    }

    /** Delivers until no device emits anything more. */
    fun pump() {
        repeat(1000) {
            val (from, envelope) = queue.removeFirstOrNull() ?: return
            for ((i, device) in devices.withIndex()) {
                if (i == from) continue
                val disposition = device.hub.receive(envelope)
                dispositions += disposition
                when (disposition) {
                    is EnvelopeDisposition.Code -> codeEvents += i to disposition.event
                    is EnvelopeDisposition.Rejected, EnvelopeDisposition.Conflict -> fail("device $i: $disposition")
                    else -> {}
                }
            }
        }
        fail<Unit>("the mesh did not settle")
    }

    fun openSlot(record: CircleRecord, label: String) =
        devices[0].status(record.formationId).slots.single { !it.own && it.displayLabel == label }.slotId

    /** Creator (device 0) forms a Circle with everyone else over directly shown QR texts, up to readiness. */
    fun form(labels: List<String>, origin: String): List<CircleRecord> {
        val creator = devices[0]
        val created = creator.createCircle(labels[0], labels.drop(1), origin)
        val records = mutableListOf(created)
        for (i in 1 until labels.size) {
            val (record, q2) = devices[i].scanInvitation(creator.hub.pairingQr(created.formationId, openSlot(created, labels[i])))
            creator.hub.scanResponse(created.formationId, q2)
            pump()
            assertEquals(FormationStage.AWAITING_CONSENT, devices[i].status(record.formationId).stage)
            devices[i].hub.consent(record.formationId)
            pump()
            assertEquals(FormationStage.BOUND, devices[i].status(record.formationId).stage)
            records += record
        }
        assertEquals(FormationStage.ALL_BOUND, creator.status(created.formationId).stage)
        creator.hub.finalizeFormation(created.formationId)
        pump()
        return records
    }
}
