package org.circlepost.demo.chat

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.system.Os
import android.system.OsConstants
import android.util.Log
import java.net.Socket
import org.circlepost.chat.LanCarrier
import org.circlepost.chat.LanDiscovery
import org.circlepost.chat.LanService

/**
 * DNS-SD for [LanCarrier] with Android's NsdManager. Everything runs on the
 * main thread, because NsdManager registers, unregisters and (before Android
 * 14) resolves one service at a time and reports each end later.
 */
class NsdDiscovery(
    private val context: Context,
    /** For lookups only, see [Run.resolveNext]. */
    private var resolver: NsdManager = newManager(context),
) : LanDiscovery {
    private val nsd = context.getSystemService(Context.NSD_SERVICE) as NsdManager
    private val main = Handler(Looper.getMainLooper())
    private var run: Run? = null

    override fun start(name: String, port: Int, announced: String, found: (LanService) -> Unit) {
        main.post {
            run?.stop()
            run = Run(name, port, announced, found).also { it.start() }
        }
    }

    override fun stop() {
        main.post {
            run?.stop()
            run = null
        }
    }

    /** A service from when the system reports it until it is lost. */
    private class Seen(val info: NsdServiceInfo)

    private inner class Run(val name: String, val port: Int, val announced: String, val found: (LanService) -> Unit) {
        private var active = true
        private val present = mutableMapOf<String, Seen>()
        private val waiting = ArrayDeque<Seen>()

        /** The lookup that runs. */
        private var resolving: Seen? = null

        private val registration = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(info: NsdServiceInfo) {}
            override fun onServiceUnregistered(info: NsdServiceInfo) {}
            override fun onRegistrationFailed(info: NsdServiceInfo, error: Int) {}
            override fun onUnregistrationFailed(info: NsdServiceInfo, error: Int) {}
        }

        private val discovery = object : NsdManager.DiscoveryListener {
            override fun onServiceFound(info: NsdServiceInfo) {
                main.post {
                    // After a restart the system may append a number: "cc-0123abcd (2)".
                    if (active && !info.serviceName.startsWith(name)) {
                        val seen = Seen(info)
                        present[info.serviceName] = seen
                        lookUp(seen)
                    }
                }
            }

            override fun onServiceLost(info: NsdServiceInfo) {
                main.post {
                    present -= info.serviceName
                    waiting.removeAll { it.info.serviceName == info.serviceName }
                }
            }

            override fun onDiscoveryStarted(type: String) {}
            override fun onDiscoveryStopped(type: String) {}
            override fun onStartDiscoveryFailed(type: String, error: Int) {}
            override fun onStopDiscoveryFailed(type: String, error: Int) {}
        }

        fun start() {
            val info = NsdServiceInfo().apply {
                serviceName = name
                serviceType = LanCarrier.SERVICE_TYPE
                port = this@Run.port
                setAttribute("t", announced)
            }
            nsd.registerService(info, NsdManager.PROTOCOL_DNS_SD, registration)
            nsd.discoverServices(LanCarrier.SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, discovery)
        }

        fun stop() {
            active = false
            for (end in listOf({ nsd.unregisterService(registration) }, { nsd.stopServiceDiscovery(discovery) })) {
                try {
                    end()
                } catch (_: IllegalArgumentException) {
                    // It never started.
                }
            }
        }

        /**
         * Before Android 14 a lookup of a service that has just left never
         * ends, cannot be stopped and blocks every later one of the same
         * [NsdManager]. A new one takes over after [LOOKUP_MS], or when the
         * system says that another lookup is still active.
         */
        @Suppress("DEPRECATION") // The replacement exists only from Android 14 on.
        private fun resolveNext() {
            if (!active || resolving != null) return
            val next = waiting.removeFirstOrNull() ?: return
            resolving = next
            val used = resolver
            used.resolveService(next.info, object : NsdManager.ResolveListener {
                override fun onServiceResolved(info: NsdServiceInfo) = done(next, REFRESH_MS) { resolved(info) }
                override fun onResolveFailed(info: NsdServiceInfo, error: Int) = done(next, RETRY_MS) {
                    Log.w("NsdDiscovery", "resolve failed: $error")
                    if (error == NsdManager.FAILURE_ALREADY_ACTIVE) replace(used)
                }
            })
            main.postDelayed({
                // Also after a stop: the next run uses the same manager.
                if (resolving === next) {
                    Log.w("NsdDiscovery", "resolve did not end")
                    done(next, RETRY_MS) { replace(used) }
                }
            }, LOOKUP_MS)
        }

        private fun replace(used: NsdManager) {
            if (resolver === used) resolver = newManager(context)
        }

        /** Ends the lookup of [seen], and repeats it after [pause] while the service is present. */
        private fun done(seen: Seen, pause: Long, result: () -> Unit) {
            main.post {
                if (resolving !== seen) return@post // Given up before.
                resolving = null
                result()
                main.postDelayed({ lookUp(seen) }, pause)
                resolveNext()
            }
        }

        private fun resolved(info: NsdServiceInfo) {
            val address = info.host
            val tags = info.attributes["t"]?.decodeToString()
            if (active && address != null && tags != null) {
                found(LanService(info.serviceName.take(name.length), address, info.port, tags))
            }
        }

        /**
         * The system reports a service only once, also when its tags change:
         * a peer that announces another attempt keeps its name. So every
         * present service is looked up again and again.
         */
        private fun lookUp(seen: Seen) {
            if (!active || present[seen.info.serviceName] !== seen) return
            waiting += seen
            resolveNext()
        }
    }

    companion object {
        private const val RETRY_MS = 1_000L
        private const val REFRESH_MS = 5_000L
        private const val LOOKUP_MS = 10_000L

        /** A connection to the system service of its own; a context always returns the same one. */
        fun newManager(context: Context): NsdManager =
            context.createConfigurationContext(context.resources.configuration).getSystemService(Context.NSD_SERVICE) as NsdManager
    }
}

/** A vanished peer is noticed after about 25 seconds: 10 s idle, then 3 probes 5 s apart, as in the iOS app. */
fun shortKeepAlive(socket: Socket) {
    socket.keepAlive = true
    ParcelFileDescriptor.fromSocket(socket).use { descriptor ->
        // TCP_KEEPIDLE, TCP_KEEPINTVL and TCP_KEEPCNT of Linux; OsConstants does not name them.
        for ((option, value) in listOf(4 to 10, 5 to 5, 6 to 3)) {
            Os.setsockoptInt(descriptor.fileDescriptor, OsConstants.IPPROTO_TCP, option, value)
        }
    }
}
