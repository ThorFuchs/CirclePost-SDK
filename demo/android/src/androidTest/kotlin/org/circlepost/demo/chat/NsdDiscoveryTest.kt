package org.circlepost.demo.chat

import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.net.ServerSocket
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import org.circlepost.chat.LanCarrier
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class NsdDiscoveryTest {
    /**
     * Before Android 14 the system resolves one service at a time per
     * NsdManager. Two discoveries that share one refuse each other, and both
     * must still find the other's service, every time.
     */
    @Test
    fun twoDiscoveriesAtOnceFindEachOther() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val shared = NsdDiscovery.newManager(context)
        val a = NsdDiscovery(context, shared)
        val b = NsdDiscovery(context, shared)
        ServerSocket(0).use { socket ->
            repeat(5) { round ->
                val foundByA = CountDownLatch(1)
                val foundByB = CountDownLatch(1)
                a.start("cc-0000000$round", socket.localPort, "tag") { if (it.name == "cc-1111111$round") foundByA.countDown() }
                b.start("cc-1111111$round", socket.localPort, "tag") { if (it.name == "cc-0000000$round") foundByB.countDown() }
                try {
                    assertTrue("round $round: a finds b", foundByA.await(60, TimeUnit.SECONDS))
                    assertTrue("round $round: b finds a", foundByB.await(60, TimeUnit.SECONDS))
                } finally {
                    a.stop()
                    b.stop()
                }
            }
        }
    }

    /**
     * A device announces itself again under its name when its attempts
     * change. Another one that already knows it must learn the new tags.
     */
    @Test
    fun aChangedAnnouncementIsReported() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val a = NsdDiscovery(context)
        val b = NsdDiscovery(context)
        ServerSocket(0).use { socket ->
            val seen = LinkedBlockingQueue<String>()
            fun await(tags: String) {
                val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(60)
                do {
                    val next = seen.poll(end - System.nanoTime(), TimeUnit.NANOSECONDS)
                    assertNotNull("$tags was not reported", next)
                } while (next != tags)
            }
            a.start("cc-44444444", socket.localPort, "none") { if (it.name == "cc-55555555") seen += it.announced }
            try {
                for (tags in listOf("one", "one,two", "two")) {
                    b.start("cc-55555555", socket.localPort, tags) {}
                    await(tags)
                }
            } finally {
                a.stop()
                b.stop()
            }
        }
    }

    /** Before Android 14 a lookup of a service that left never ends. It must not keep others from being found. */
    @Test
    fun aLookupThatNeverEndsBlocksNobody() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val blocked = NsdDiscovery.newManager(context)
        val gone = NsdServiceInfo().apply {
            serviceName = "cc-99999999"
            serviceType = LanCarrier.SERVICE_TYPE
        }
        @Suppress("DEPRECATION")
        blocked.resolveService(gone, object : NsdManager.ResolveListener {
            override fun onServiceResolved(info: NsdServiceInfo) {}
            override fun onResolveFailed(info: NsdServiceInfo, error: Int) {}
        })
        val a = NsdDiscovery(context, blocked)
        val b = NsdDiscovery(context)
        ServerSocket(0).use { socket ->
            val found = CountDownLatch(1)
            a.start("cc-66666666", socket.localPort, "tag") { if (it.name == "cc-77777777") found.countDown() }
            b.start("cc-77777777", socket.localPort, "tag") {}
            try {
                assertTrue(found.await(60, TimeUnit.SECONDS))
            } finally {
                a.stop()
                b.stop()
            }
        }
    }
}
