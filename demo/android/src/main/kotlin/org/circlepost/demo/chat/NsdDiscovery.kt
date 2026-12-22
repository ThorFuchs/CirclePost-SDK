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
class NsdDiscovery(context: Context) : LanDiscovery {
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

    private inner class Run(val name: String, val port: Int, val announced: String, val found: (LanService) -> Unit) {
        private var active = true
        private val present = mutableSetOf<String>()
        private val waiting = ArrayDeque<NsdServiceInfo>()
        private var resolving = false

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
                        present += info.serviceName
                        waiting += info
                        resolveNext()
                    }
                }
            }

            override fun onServiceLost(info: NsdServiceInfo) {
                main.post {
                    present -= info.serviceName
                    waiting.removeAll { it.serviceName == info.serviceName }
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

        @Suppress("DEPRECATION") // The replacement exists only from Android 14 on.
        private fun resolveNext() {
            if (!active || resolving) return
            val next = waiting.removeFirstOrNull() ?: return
            resolving = true
            nsd.resolveService(next, object : NsdManager.ResolveListener {
                override fun onServiceResolved(info: NsdServiceInfo) = done { resolved(info) }
                override fun onResolveFailed(info: NsdServiceInfo, error: Int) = done {
                    Log.w("NsdDiscovery", "resolve failed: $error")
                    main.postDelayed({ again(next) }, RETRY_MS)
                }
            })
        }

        private fun done(result: () -> Unit) {
            main.post {
                resolving = false
                result()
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
         * The system reports a service only once, and it refuses to resolve
         * while another discovery of this process does (before Android 14).
         */
        private fun again(info: NsdServiceInfo) {
            if (!active || info.serviceName !in present) return
            waiting += info
            resolveNext()
        }
    }

    private companion object {
        const val RETRY_MS = 1_000L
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
