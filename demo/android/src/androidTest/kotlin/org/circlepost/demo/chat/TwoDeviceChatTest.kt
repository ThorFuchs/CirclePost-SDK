package org.circlepost.demo.chat

import android.graphics.Bitmap
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeTimeoutException
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import org.circlepost.CirclePostClient
import org.circlepost.CircleStorage
import org.circlepost.DeliveryOrigin
import org.circlepost.FAKE_ORIGIN
import org.circlepost.FakeProvider
import org.circlepost.InMemoryAuthorizationKeyStore
import org.circlepost.chat.ActivationProgress
import org.circlepost.chat.ChatDevice
import org.circlepost.chat.CodeEvent
import org.circlepost.chat.EnvelopeDisposition
import org.circlepost.chat.FileChatStore
import org.circlepost.chat.LanCarrier
import org.circlepost.chat.Rendezvous
import org.circlepost.ffi.codeNameplate
import org.circlepost.mls.FormationStage
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The app (Anna, driven through its screens) and a second device in the same
 * process (Ben) form a Circle by code over the system's DNS-SD and TCP, then
 * chat through the in-memory provider.
 */
@OptIn(ExperimentalTestApi::class)
@RunWith(AndroidJUnit4::class)
class TwoDeviceChatTest {
    @get:Rule
    val screen = createEmptyComposeRule()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val provider = FakeProvider()
    private val home = File(context.cacheDir, "ben").also { it.deleteRecursively() }
    private val codeEvents = LinkedBlockingQueue<CodeEvent>()
    private val ben = ChatDevice(
        CircleStorage.openEngine(File(home, "engine")), FileChatStore(File(home, "chat")), InMemoryAuthorizationKeyStore(),
        { CirclePostClient(DeliveryOrigin(it), provider) },
    )
    private val carrier: LanCarrier = LanCarrier(NsdDiscovery(context), ::received, { ben.hub.retransmit(ben.formingIds()) }, keepAlive = ::shortKeepAlive)

    private fun received(envelope: ByteArray, peer: String) {
        when (val disposition = ben.hub.receive(envelope)) {
            EnvelopeDisposition.NotForThisDevice -> carrier.forward(envelope, peer)
            is EnvelopeDisposition.Code -> codeEvents += disposition.event
            else -> {}
        }
    }

    @After
    fun close() = carrier.close()

    private fun await(tag: String) = screen.waitUntilAtLeastOneExists(hasTestTag(tag), TIMEOUT)

    /** A message that stays away is an error of the app as often as a slow emulator: the failure says what is there instead. */
    private fun awaitText(text: String, substring: Boolean = false) = try {
        screen.waitUntilAtLeastOneExists(hasText(text, substring = substring), TIMEOUT)
    } catch (e: ComposeTimeoutException) {
        val shown = screen.onAllNodes(hasText("", substring = true)).fetchSemanticsNodes()
            .flatMap { it.config.getOrElse(SemanticsProperties.Text) { emptyList() } }.map { it.text }
        throw AssertionError("no \"$text\" on the screen, but $shown", e)
    }

    private fun tap(tag: String) {
        await(tag)
        screen.onNodeWithTag(tag).performClick()
    }

    private fun type(tag: String, text: String) {
        await(tag)
        screen.onNodeWithTag(tag).performTextInput(text)
    }

    private fun text(tag: String): String {
        await(tag)
        return screen.onNodeWithTag(tag).fetchSemanticsNode().config[SemanticsProperties.Text].joinToString("")
    }

    private fun shot(name: String) {
        screen.waitForIdle()
        val image = InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot() ?: return
        // Gradle copies this directory from its emulators into build/outputs.
        val directory = InstrumentationRegistry.getArguments().getString("additionalTestOutputDir")?.let(::File) ?: context.getExternalFilesDir(null)
        File(directory, "$name.png").outputStream().use { image.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    @Test
    fun aCircleFormsByCodeAndChats() {
        val app = context.applicationContext as CircleChatApplication
        app.transport = { provider }
        context.getSharedPreferences("settings", 0).edit().putString("deliveryOrigin", FAKE_ORIGIN).commit()
        ben.hub.connect(carrier::send)

        ActivityScenario.launch(MainActivity::class.java).use {
            tap("new")
            type("own-label", "Anna")
            type("other-0", "Ben")
            shot("1-neu")
            tap("create")
            tap("circle-row")
            tap("pair")
            tap("pair-by-code")
            val code = text("pair-code")
            shot("2-code")

            ben.enterCode(code)
            carrier.setTags(setOf(Rendezvous.tagOfNameplate(codeNameplate(code))))
            val joined = generateSequence { codeEvents.poll(TIMEOUT, TimeUnit.MILLISECONDS) }.first { it !is CodeEvent.Started } as CodeEvent.Joined
            val id = ben.codeJoined(joined.formationId).formationId
            carrier.setTags(setOf(Rendezvous.tagOfFormation(id)))
            assertEquals(joined.sas, text("sas"))
            shot("3-ziffern")
            tap("sas-confirm")

            screen.waitUntil(TIMEOUT) { ben.status(id).stage == FormationStage.AWAITING_CONSENT }
            ben.hub.consent(id)
            tap("start")
            screen.waitUntil(TIMEOUT) { ben.status(id).stage == FormationStage.READINESS_COMPLETE }
            // The app activates by itself; both sides wait for each other.
            val activation = CoroutineScope(Dispatchers.IO).async { ben.activateUntilSettled(id) }
            type("draft", "Hallo Ben")
            tap("send")
            awaitText("gespeichert")
            runBlocking {
                assertEquals(ActivationProgress.Activated, activation.await())
                ben.chat(id).refresh()
                assertEquals("Hallo Ben", ben.chat(id).messages().single().text)
                ben.chat(id).send("Hallo Anna")
            }
            awaitText("Hallo Anna")
            shot("4-chat")

            tap("leave")
            screen.onNodeWithText("Verlassen und schließen").performClick()
            awaitText("Dieser Circle ist geschlossen", substring = true)
            shot("5-geschlossen")
            assertTrue(runBlocking { ben.chat(id).refresh() }.closed)
        }
    }

    private companion object {
        /** An emulator without hardware virtualization is slow. */
        const val TIMEOUT = 240_000L
    }
}
