package org.circlepost.demo.chat

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.net.ServerSocket
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class NsdDiscoveryTest {
    /**
     * Before Android 14 the system resolves one service at a time for all of a
     * process, so two discoveries that run at once refuse each other. Both must
     * still find the other's service, every time.
     */
    @Test
    fun twoDiscoveriesAtOnceFindEachOther() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val a = NsdDiscovery(context)
        val b = NsdDiscovery(context)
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
}
