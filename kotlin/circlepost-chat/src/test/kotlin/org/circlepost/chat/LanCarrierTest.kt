package org.circlepost.chat

import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.net.InetAddress
import java.net.Socket
import java.util.concurrent.CopyOnWriteArrayList
import org.circlepost.CircleStorage
import org.circlepost.InMemoryAuthorizationKeyStore
import org.circlepost.mls.FormationStage
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.io.TempDir

/** DNS-SD of one test network. [hidden] pairs never see each other. */
private class TestNetwork {
    private class Entry(val service: LanService, val found: (LanService) -> Unit)

    private val entries = LinkedHashMap<LanDiscovery, Entry>()
    var hidden: (LanDiscovery, LanDiscovery) -> Boolean = { _, _ -> false }

    fun discovery() = object : LanDiscovery {
        override fun start(name: String, port: Int, announced: String, found: (LanService) -> Unit) {
            val own = Entry(LanService(name, InetAddress.getLoopbackAddress(), port, announced), found)
            val others = synchronized(entries) {
                entries[this] = own
                entries.filterKeys { it !== this && !hidden(this, it) && !hidden(it, this) }.values.toList()
            }
            for (other in others) {
                other.found(own.service)
                found(other.service)
            }
        }

        override fun stop() {
            synchronized(entries) { entries.remove(this) }
        }
    }
}

class LanCarrierTest {
    @TempDir
    lateinit var dir: File

    private val network = TestNetwork()
    private val carriers = mutableListOf<LanCarrier>()

    private inner class Node(discovery: LanDiscovery = network.discovery()) {
        val received = CopyOnWriteArrayList<Pair<String, String>>()
        val carrier = LanCarrier(discovery, { envelope, peer -> received += envelope.decodeToString() to peer }).also { carriers += it }
        val texts get() = received.map { it.first }
    }

    @AfterEach
    fun close() = carriers.forEach { it.close() }

    private fun eventually(what: String, condition: () -> Boolean) {
        val end = System.nanoTime() + 10_000_000_000
        while (!condition()) {
            assertTrue(System.nanoTime() < end, "timed out: $what")
            Thread.sleep(5)
        }
    }

    @Test
    fun onlyDevicesOfTheSameAttemptConnectAndOnce() {
        val (a, b, c) = List(3) { Node() }
        a.carrier.setTags(setOf("one", "two"))
        b.carrier.setTags(setOf("two"))
        c.carrier.setTags(setOf("three"))
        eventually("a and b connect") { a.carrier.connectedPeers == setOf(b.carrier.name) && b.carrier.connectedPeers == setOf(a.carrier.name) }
        a.carrier.send(listOf("x", "y").map { it.toByteArray() })
        b.carrier.send(listOf("z".toByteArray()))
        eventually("envelopes arrive") { b.texts == listOf("x", "y") && a.received == listOf("z" to b.carrier.name) }
        assertEquals(emptySet<String>(), c.carrier.connectedPeers)

        // The last attempt ends: connections close; a new one connects again.
        b.carrier.setTags(emptySet())
        eventually("b leaves") { a.carrier.connectedPeers.isEmpty() }
        b.carrier.setTags(setOf("one"))
        eventually("b is back") { a.carrier.connectedPeers == setOf(b.carrier.name) }
    }

    @Test
    fun anEnvelopeIsForwardedOnceAndNotBack() {
        val (a, b, c) = List(3) { Node() }
        for (node in listOf(a, b, c)) node.carrier.setTags(setOf("t"))
        eventually("all connect") { listOf(a, b, c).all { it.carrier.connectedPeers.size == 2 } }
        val e = "e".toByteArray()
        b.carrier.forward(e, from = a.carrier.name)
        b.carrier.forward(e, from = a.carrier.name)
        b.carrier.send(listOf("end".toByteArray()))
        eventually("c has both") { c.texts == listOf("e", "end") }
        eventually("a has only the end") { a.texts == listOf("end") }
    }

    /** What a stranger in the network sends closes the connection and reaches nobody. */
    @Test
    fun strangersAndBrokenFramesAreDisconnected() {
        var port = 0
        val node = Node(object : LanDiscovery {
            override fun start(name: String, port: Int, announced: String, found: (LanService) -> Unit) = run { setPort(port) }
            private fun setPort(value: Int) { port = value }
            override fun stop() {}
        })
        node.carrier.setTags(setOf("t"))

        fun frame(type: Int, body: String, length: Int = body.length + 1): (DataOutputStream) -> Unit = {
            it.writeInt(length)
            it.writeByte(type)
            it.writeBytes(body)
        }
        val hello = frame(0, "cc-00000000\nt")
        for (frames in listOf(
            listOf(frame(1, "envelope without hello")), listOf(frame(0, "cc-00000000\nother")), listOf(frame(0, "nobody\nt")),
            listOf(frame(0, "cc-ffffffff\nt")), listOf(hello, frame(7, "x")), listOf(hello, frame(1, "x", length = LanCarrier.MAX_ENVELOPE + 2)),
            listOf(hello, frame(1, "", length = 1)), listOf(hello, frame(1, "x", length = -1)),
        )) Socket(InetAddress.getLoopbackAddress(), port).use { socket ->
            socket.soTimeout = 5000
            val out = DataOutputStream(socket.getOutputStream().buffered())
            frames.forEach { it(out) }
            out.flush()
            try {
                DataInputStream(socket.getInputStream()).readAllBytes() // returns only when the carrier closes
            } catch (e: java.net.SocketException) {
                // reset: closed as well
            }
        }
        eventually("nobody is left") { node.carrier.connectedPeers.isEmpty() }
        assertEquals(emptyList<String>(), node.texts)
    }

    @Test
    fun aLostConnectionIsDialedAgain() {
        java.net.ServerSocket(0, 5, InetAddress.getLoopbackAddress()).use { server ->
            server.soTimeout = 5000
            // The peer with the larger name: found once, then it drops the first connection.
            val node = Node(object : LanDiscovery {
                override fun start(name: String, port: Int, announced: String, found: (LanService) -> Unit) =
                    found(LanService("cc-ffffffff", server.inetAddress, server.localPort, "t"))
                override fun stop() {}
            })
            node.carrier.setTags(setOf("t"))
            server.accept().close()
            server.accept().use { socket ->
                val out = DataOutputStream(socket.getOutputStream())
                val hello = "cc-ffffffff\nt"
                out.writeInt(hello.length + 1)
                out.writeByte(0)
                out.writeBytes(hello)
                eventually("connected again") { node.carrier.connectedPeers == setOf("cc-ffffffff") }
            }
        }
    }

    /** The peer vanished without closing and is back: its new connection replaces the dead one. */
    @Test
    fun aNewerConnectionReplacesTheOldOne() {
        var port = 0
        val node = Node(object : LanDiscovery {
            override fun start(name: String, port: Int, announced: String, found: (LanService) -> Unit) = setPort(port)
            private fun setPort(value: Int) { port = value }
            override fun stop() {}
        })
        node.carrier.setTags(setOf("t"))
        fun connect() = Socket(InetAddress.getLoopbackAddress(), port).also { socket ->
            socket.soTimeout = 5000
            val hello = "cc-00000000\nt"
            DataOutputStream(socket.getOutputStream()).run {
                writeInt(hello.length + 1)
                writeByte(0)
                writeBytes(hello)
            }
        }
        fun read(socket: Socket) = DataInputStream(socket.getInputStream()).run { ByteArray(readInt()).also(::readFully).drop(1).toByteArray().decodeToString() }

        connect().use { old ->
            read(old)
            eventually("connected") { node.carrier.connectedPeers == setOf("cc-00000000") }
            connect().use { new ->
                read(new)
                assertEquals(-1, old.getInputStream().read(), "the old connection is closed")
                Thread.sleep(100) // its end must not remove the new one
                assertEquals(setOf("cc-00000000"), node.carrier.connectedPeers)
                node.carrier.send(listOf("x".toByteArray()))
                assertEquals("x", read(new))
            }
        }
        eventually("nobody is left") { node.carrier.connectedPeers.isEmpty() }
    }

    /** Three devices form a Circle over TCP although Ben and Cleo never see each other. */
    @Test
    fun aCircleFormsOverTheNetworkThroughTheCreator() {
        val discoveries = List(3) { network.discovery() }
        network.hidden = { x, y -> x === discoveries[1] && y === discoveries[2] }
        val devices = List(3) { i ->
            val home = File(dir, "device$i")
            ChatDevice(CircleStorage.openEngine(File(home, "engine")), FileChatStore(File(home, "chat")), InMemoryAuthorizationKeyStore(), { error("no provider") })
        }
        val nodes = devices.mapIndexed { i, device ->
            lateinit var carrier: LanCarrier
            carrier = LanCarrier(
                discoveries[i],
                { envelope, peer -> if (device.hub.receive(envelope) == EnvelopeDisposition.NotForThisDevice) carrier.forward(envelope, peer) },
                { device.hub.retransmit(device.formingIds()) },
            )
            device.hub.connect(carrier::send)
            carriers += carrier
            carrier
        }
        fun stage(i: Int, id: String) = devices[i].status(id).stage

        val created = devices[0].createCircle("Anna", listOf("Ben", "Cleo"), "https://provider.circle.test")
        val id = created.formationId
        nodes[0].setTags(setOf(Rendezvous.tagOfFormation(id)))
        for ((i, label) in listOf(1 to "Ben", 2 to "Cleo")) {
            val slot = devices[0].status(id).slots.single { it.displayLabel == label }.slotId
            val (_, q2) = devices[i].scanInvitation(devices[0].hub.pairingQr(id, slot))
            // The challenge may go out before the devices are connected.
            devices[0].hub.scanResponse(id, q2)
            nodes[i].setTags(setOf(Rendezvous.tagOfFormation(id)))
            eventually("$label got the challenge") { stage(i, id) == FormationStage.AWAITING_CONSENT }
            devices[i].hub.consent(id)
            eventually("$label is bound") { stage(i, id) == FormationStage.BOUND }
        }
        eventually("all are bound") { stage(0, id) == FormationStage.ALL_BOUND }
        devices[0].hub.finalizeFormation(id)
        eventually("everybody is ready") { (0..2).all { stage(it, id) == FormationStage.READINESS_COMPLETE } }
        assertEquals(setOf(nodes[0].name), nodes[1].connectedPeers)
    }
}
