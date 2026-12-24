package org.circlepost.chat

import java.io.File
import java.io.InputStream
import java.net.InetAddress
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import org.circlepost.CircleStorage
import org.circlepost.InMemoryAuthorizationKeyStore
import org.circlepost.mls.FormationStage
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.io.TempDir

private const val SERVER = "https://delivery.example"

/**
 * This side, as in the Android app, forms a Circle with `circlepost-cli --lan` over
 * the real network of the computer (SDK-D25). Needs
 * `cargo build -p circlepost-cli -p circlepost-lan --bins --examples`.
 */
class CommandLineTest {
    @TempDir
    lateinit var dir: File

    private val processes = mutableListOf<Process>()
    private val carriers = mutableListOf<LanCarrier>()

    @AfterEach
    fun close() {
        carriers.forEach { it.close() }
        processes.forEach { it.destroyForcibly().waitFor() }
    }

    private fun start(program: String, vararg arguments: String): Process =
        ProcessBuilder(listOf(File(System.getProperty("circlepost.programs"), program).path) + arguments).start().also { processes += it }

    /** Android has DNS-SD, the JVM does not: the discovery of the Rust carrier as a process. */
    private inner class ProcessDiscovery : LanDiscovery {
        private var process: Process? = null

        override fun start(name: String, port: Int, announced: String, found: (LanService) -> Unit) {
            stop()
            val started = start("examples/dns-sd", name, "$port", announced)
            process = started
            thread(isDaemon = true) {
                started.inputStream.bufferedReader().forEachLine { line ->
                    val (instance, address, itsPort, tags) = line.split(" ", limit = 4)
                    if (instance != name) found(LanService(instance, InetAddress.getByName(address), itsPort.toInt(), tags))
                }
            }
        }

        override fun stop() {
            process?.run {
                outputStream.close()
                waitFor()
            }
            process = null
        }
    }

    /** One stream of a terminal and how much of it the test has looked at. */
    private class Output(private val stream: InputStream) {
        private val text = StringBuffer()
        private var at = 0

        init {
            thread(isDaemon = true) {
                val buffer = CharArray(1024)
                val reader = stream.reader()
                while (true) {
                    val n = reader.read(buffer)
                    if (n < 0) break
                    text.append(buffer, 0, n)
                }
            }
        }

        /** What follows [marker] and has the form of [value]. */
        fun after(marker: String, value: String = ""): String {
            val pattern = Regex(Regex.escape(marker) + "($value)")
            var result = ""
            eventually({ "'$marker' in: $text" }) {
                val match = pattern.find(text, at) ?: return@eventually false
                at = match.range.last + 1
                result = match.groupValues[1]
                true
            }
            return result
        }
    }

    private class Terminal(private val process: Process) {
        /** Codes and digits. */
        val out = Output(process.inputStream)

        /** Questions and status. The order between the two is not fixed. */
        val err = Output(process.errorStream)

        fun type(line: String) = process.outputStream.run {
            write("$line\n".toByteArray())
            flush()
        }
    }

    private fun terminal(vararg arguments: String): Terminal {
        val home = File(dir, "cli").path
        val created = start(
            "circlepost-cli", "--home", home, "profile", "create", "--label", "Anna", "--server", SERVER, "--keys", "plain-file",
        )
        assertTrue(created.waitFor(20, TimeUnit.SECONDS) && created.exitValue() == 0)
        return Terminal(start("circlepost-cli", "--home", home, "circle", *arguments, "--lan"))
    }

    private inner class Phone {
        val device = File(dir, "phone").let { home ->
            ChatDevice(CircleStorage.openEngine(File(home, "engine")), FileChatStore(File(home, "chat")), InMemoryAuthorizationKeyStore(), { error("no provider") })
        }

        @Volatile
        var event: CodeEvent? = null
        val carrier: LanCarrier = LanCarrier(ProcessDiscovery(), ::received, { device.hub.retransmit(device.formingIds()) }).also { carriers += it }

        init {
            device.hub.connect(carrier::send)
        }

        private fun received(envelope: ByteArray, peer: String) {
            when (val disposition = device.hub.receive(envelope)) {
                EnvelopeDisposition.NotForThisDevice -> carrier.forward(envelope, peer)
                is EnvelopeDisposition.Code -> event = disposition.event
                else -> {}
            }
        }

        fun reaches(id: String, stage: FormationStage) = eventually({ "$stage, not ${device.status(id).stage}" }) { device.status(id).stage == stage }
    }

    @Test
    fun aPhoneJoinsACircleOfTheCommandLine() {
        val terminal = terminal("new", "Ben")
        val code = terminal.out.after("Code for Ben: ", "[0-9A-Z]{3}-[0-9A-Z]{4}-[0-9A-Z]{4}(?=\\s)")
        val phone = Phone()
        phone.device.enterCode(code)
        phone.carrier.setTags(setOf(Rendezvous.tagOfNameplate(code.take(3))))

        val digits = terminal.err.after("Does the other terminal show the digits ", "\\d{4}")
        // The terminal may be faster than the phone's own thread.
        eventually({ "joined, not ${phone.event}" }) { phone.event is CodeEvent.Joined }
        val joined = phone.event as CodeEvent.Joined
        assertEquals(joined.sas, digits)
        val id = joined.formationId
        phone.device.codeJoined(id)
        phone.carrier.setTags(setOf(Rendezvous.tagOfFormation(id)))
        terminal.type("y")
        phone.reaches(id, FormationStage.AWAITING_CONSENT)
        phone.device.hub.consent(id)
        phone.reaches(id, FormationStage.READINESS_COMPLETE)
        terminal.err.after("Registering the Circle with the server")
    }

    @Test
    fun theCommandLineJoinsACircleOfAPhone() {
        val phone = Phone()
        val id = phone.device.createCircle("Ben", listOf("Anna"), SERVER).formationId
        val slot = phone.device.status(id).slots.single { !it.own }.slotId
        val offer = phone.device.hub.offerCode(id, slot)
        phone.carrier.setTags(setOf(Rendezvous.tagOfFormation(id), Rendezvous.tagOfNameplate(offer.nameplate)))
        val terminal = terminal("join")
        terminal.type(offer.code)

        eventually({ "verified, not ${phone.event}" }) { phone.event is CodeEvent.Verified }
        val digits = (phone.event as CodeEvent.Verified).sas
        phone.device.hub.confirmCode(slot)
        phone.carrier.setTags(setOf(Rendezvous.tagOfFormation(id)))
        assertEquals(digits, terminal.out.after("Digits to compare with the other terminal: ", "\\d{4}"))
        terminal.err.after("Do both terminals show the same digits")
        terminal.type("y")
        phone.reaches(id, FormationStage.ALL_BOUND)
        phone.device.hub.finalizeFormation(id)
        phone.reaches(id, FormationStage.READINESS_COMPLETE)
        terminal.err.after("Registering the Circle with the server")
    }
}

private fun eventually(what: () -> String, condition: () -> Boolean) {
    val end = System.nanoTime() + 30_000_000_000
    while (!condition()) {
        assertTrue(System.nanoTime() < end) { "timed out: ${what()}" }
        Thread.sleep(20)
    }
}
