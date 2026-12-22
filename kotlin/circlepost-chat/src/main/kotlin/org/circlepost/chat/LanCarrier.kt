// The carrier of formation envelopes between devices on the same local
// network (CP-FP-001 §5.3: direct, no file service, no CirclePost mailbox).
// It works on every platform; MultipeerConnectivity exists only on Apple's.
//
// Discovery is DNS-SD: a device registers and looks for `_circle-lan._tcp`
// only while it has a formation in progress. Its instance name is random and
// its TXT entry `t` holds the rendezvous tags of those attempts. Of two
// devices the one with the smaller name connects.
//
// On the TCP connection both sides send frames: a length (4 octets, big
// endian, of what follows), a type octet and the content.
//   0  hello, first and once: name, LF, announced tags (UTF-8)
//   1  one envelope or code message
// A connection without a shared tag, or with any other frame, is closed.
//
// The connection itself is not encrypted: an envelope's content is, but
// somebody in the same network can see that two devices take part in one
// attempt, and the routing members of the envelopes. The carrier never reads,
// changes or stores an envelope: the core admits or refuses it.
package org.circlepost.chat

import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.security.SecureRandom
import java.util.concurrent.ArrayBlockingQueue
import kotlin.concurrent.thread

/** DNS-SD of the platform. Calls come one at a time. */
public interface LanDiscovery {
    /**
     * Registers `_circle-lan._tcp` as [name] on [port] with the TXT entry
     * `t` = [announced], and reports every other instance through [found], also again
     * when one changes. [found] may be called from any thread.
     */
    public fun start(name: String, port: Int, announced: String, found: (LanService) -> Unit)

    public fun stop()
}

public data class LanService(val name: String, val address: InetAddress, val port: Int, val announced: String)

/**
 * Thread-safe. The callbacks run on connection threads; they may call
 * [send] and [forward].
 */
public class LanCarrier(
    private val discovery: LanDiscovery,
    /** Each received envelope with the name of its peer. */
    private val onEnvelope: (envelope: ByteArray, peer: String) -> Unit,
    /** A peer connected: time to retransmit. */
    private val onConnected: () -> Unit = {},
    /** The names of the connected peers changed. Must only pass them on: no call back into the hub or the carrier. */
    private val onPeers: (Set<String>) -> Unit = {},
    /**
     * Makes the system notice a peer that vanished without closing (Wi-Fi
     * gone, battery empty). Java has no portable way to shorten the default
     * of two hours, so a platform should set its own times here.
     */
    private val keepAlive: (Socket) -> Unit = { it.keepAlive = true },
) : AutoCloseable {
    /** Random: never the person's label. */
    public val name: String = "cc-" + ByteArray(4).also(SecureRandom()::nextBytes).joinToString("") { "%02x".format(it) }

    private val lock = Any()
    private var tags: Set<String> = emptySet()
    private var server: ServerSocket? = null
    private val peers = LinkedHashMap<String, Peer>()

    /** Every open socket, also before its hello. */
    private val sockets = HashSet<Socket>()

    /** Found peers this device dials, by name, as last reported. */
    private val services = LinkedHashMap<String, LanService>()
    private val dialing = HashSet<String>()
    private val forwarded = EnvelopeMemory()

    public val connectedPeers: Set<String> get() = synchronized(lock) { peers.keys.toSet() }

    /** Announces and looks for exactly these attempts; an empty set stops everything. */
    public fun setTags(new: Set<String>): Unit = synchronized(lock) {
        if (new == tags) return
        if (tags.isNotEmpty()) discovery.stop()
        tags = new.toSet()
        if (tags.isEmpty()) {
            server?.close()
            server = null
            services.clear()
            sockets.toList().forEach(::closeQuietly)
            return
        }
        val socket = server ?: ServerSocket(0).also {
            server = it
            thread(name = "circle-lan-accept", isDaemon = true) { accept(it) }
        }
        discovery.start(name, socket.localPort, Rendezvous.announce(tags), ::found)
    }

    /** Sends envelopes to every connected peer. */
    public fun send(envelopes: List<ByteArray>): Unit = synchronized(lock) {
        for (envelope in envelopes) {
            forwarded.insert(envelope)
            peers.values.forEach { it.offer(envelope) }
        }
    }

    /** Passes an envelope this device cannot open on to the other peers, once. */
    public fun forward(envelope: ByteArray, from: String): Unit = synchronized(lock) {
        if (forwarded.insert(envelope)) peers.values.forEach { if (it.name != from) it.offer(envelope) }
    }

    override fun close(): Unit = setTags(emptySet())

    private fun found(service: LanService) {
        synchronized(lock) {
            if (service.name <= name || !Rendezvous.matches(service.announced, tags)) return
            if (service.name !in services && services.size == MAX_CONNECTIONS) services.remove(services.keys.first())
            services[service.name] = service
            if (!dialing.add(service.name)) return
        }
        thread(name = "circle-lan-dial", isDaemon = true) { dial(service.name) }
    }

    /**
     * Connects, and again after a lost connection: discovery does not report
     * an unchanged service twice. Ends when the service shares no attempt any more.
     */
    private fun dial(peer: String) {
        var pause = RETRY_MS
        while (true) {
            val service = synchronized(lock) {
                services[peer]?.takeIf { Rendezvous.matches(it.announced, tags) } ?: run {
                    dialing.remove(peer)
                    return
                }
            }
            val socket = Socket()
            try {
                if (admit(socket)) {
                    socket.connect(InetSocketAddress(service.address, service.port), TIMEOUT_MS)
                    pause = RETRY_MS
                    run(socket, expected = peer)
                }
            } catch (_: IOException) {
                // Not reachable, or the peer left.
            } finally {
                drop(socket)
            }
            Thread.sleep(pause)
            pause = minOf(pause * 2, MAX_RETRY_MS)
        }
    }

    private fun accept(server: ServerSocket) {
        while (true) {
            val socket = try {
                server.accept()
            } catch (_: IOException) {
                return // closed
            }
            if (!admit(socket)) {
                closeQuietly(socket)
                continue
            }
            thread(name = "circle-lan-peer", isDaemon = true) {
                try {
                    run(socket, expected = null)
                } catch (_: IOException) {
                    // The peer left or broke the framing.
                } finally {
                    drop(socket)
                }
            }
        }
    }

    private fun admit(socket: Socket): Boolean =
        synchronized(lock) { tags.isNotEmpty() && sockets.size < MAX_CONNECTIONS && sockets.add(socket) }

    private fun drop(socket: Socket) {
        closeQuietly(socket)
        synchronized(lock) { sockets.remove(socket) }
    }

    /** Hello in both directions, then envelopes until the connection ends. */
    private fun run(socket: Socket, expected: String?) {
        socket.tcpNoDelay = true
        keepAlive(socket)
        socket.soTimeout = TIMEOUT_MS
        val output = DataOutputStream(socket.getOutputStream().buffered())
        val hello = synchronized(lock) { "$name\n${Rendezvous.announce(tags)}" }
        writeFrame(output, HELLO, hello.encodeToByteArray())
        val input = DataInputStream(socket.getInputStream().buffered())
        val (type, body) = readFrame(input, MAX_HELLO)
        val parts = body.decodeToString().split('\n')
        if (type != HELLO || parts.size != 2 || !NAME.matches(parts[0])) throw IOException("no hello")
        val other = parts[0]
        // Only the smaller name dials.
        if (if (expected == null) other >= name else other != expected) throw IOException("unexpected peer")
        socket.soTimeout = 0

        val peer = Peer(other, socket)
        synchronized(lock) {
            if (!Rendezvous.matches(parts[1], tags)) return
            // A peer connects again only after it lost its connection, which
            // this side may not have noticed: the newer one counts.
            peers.put(other, peer)?.close()
            onPeers(peers.keys.toSet())
        }
        val writer = thread(name = "circle-lan-write", isDaemon = true) { peer.write(output) }
        try {
            onConnected()
            while (true) {
                val (kind, envelope) = readFrame(input, MAX_ENVELOPE)
                if (kind != ENVELOPE) throw IOException("unknown frame")
                onEnvelope(envelope, other)
            }
        } finally {
            writer.interrupt()
            synchronized(lock) {
                if (peers.remove(other, peer)) onPeers(peers.keys.toSet())
            }
        }
    }

    private class Peer(val name: String, private val socket: Socket) {
        private val queue = ArrayBlockingQueue<ByteArray>(MAX_QUEUED)

        /** A peer that stopped reading is disconnected; it gets everything again after it reconnects. */
        fun offer(envelope: ByteArray) {
            if (!queue.offer(envelope)) closeQuietly(socket)
        }

        fun close() = closeQuietly(socket)

        fun write(output: DataOutputStream) {
            try {
                while (true) writeFrame(output, ENVELOPE, queue.take())
            } catch (_: IOException) {
                closeQuietly(socket)
            } catch (_: InterruptedException) {
                // The connection ended.
            }
        }
    }

    public companion object {
        /** The DNS-SD service type. Not `_circle-chat._tcp`: MultipeerConnectivity registers that one. */
        public const val SERVICE_TYPE: String = "_circle-lan._tcp"

        /** Largest envelope a peer may send: the core's limit (MAX_ENVELOPE_BYTES). */
        public const val MAX_ENVELOPE: Int = 360_448

        private const val MAX_HELLO = 4096
        private const val MAX_QUEUED = 256
        private const val MAX_CONNECTIONS = 16
        private const val TIMEOUT_MS = 10_000
        private const val RETRY_MS = 500L
        private const val MAX_RETRY_MS = 15_000L
        private const val HELLO = 0
        private const val ENVELOPE = 1
        private val NAME = Regex("cc-[0-9a-f]{8}")

        private fun writeFrame(output: DataOutputStream, type: Int, body: ByteArray) {
            output.writeInt(body.size + 1)
            output.writeByte(type)
            output.write(body)
            output.flush()
        }

        private fun readFrame(input: DataInputStream, limit: Int): Pair<Int, ByteArray> {
            val length = input.readInt()
            if (length < 2 || length - 1 > limit) throw IOException("frame length")
            val type = input.readUnsignedByte()
            return type to ByteArray(length - 1).also(input::readFully)
        }

        private fun closeQuietly(socket: Socket) {
            try {
                socket.close()
            } catch (_: IOException) {
                // already gone
            }
        }
    }
}
