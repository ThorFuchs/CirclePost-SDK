// The whole stack on an Android system: the native core over JNA, its database
// on app storage, MLS formation, sending, receiving and a key rotation with
// keys from the Android Keystore, against the in-memory provider of the JVM
// tests.
package org.circlepost.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.runBlocking
import org.circlepost.ActivatedPair
import org.circlepost.AuthorizationKeySlot
import org.circlepost.CircleMember
import org.circlepost.FormationId
import org.circlepost.assertAccepted
import org.circlepost.mls.Phase
import org.circlepost.texts
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CircleOnDeviceTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun aCircleFormsSendsReceivesRotatesAndIsErased() = runBlocking {
        val pair = ActivatedPair(Files.createTempDirectory(context.noBackupFilesDir.toPath(), "circle"))
        val (anna, eva) = pair.sessions
        val formation = FormationId.parse(pair.members[0].formationId)
        val keys = AndroidKeystoreAuthorizationKeyStore(context)
        val member = CircleMember(anna.engine, anna.client, anna.credential.memberId, formation, anna.circleId, keys)
        member.adopt(anna.credential.key)

        assertAccepted(1uL, member.session().send("Hallo aus Android".toByteArray()))
        eva.pull()
        assertEquals(listOf("Hallo aus Android"), texts(eva))

        val before = keys.load(formation, AuthorizationKeySlot.ACTIVE)!!.keyId
        member.rotateKey()
        assertNotEquals(before, keys.load(formation, AuthorizationKeySlot.ACTIVE)!!.keyId)
        assertNull(keys.load(formation, AuthorizationKeySlot.PENDING))
        assertFalse(member.recover())
        assertAccepted(2uL, member.session().send("neuer Schlüssel".toByteArray()))
        eva.pull()
        assertEquals(listOf("Hallo aus Android", "neuer Schlüssel"), texts(eva))

        member.erase(abandon = true)
        assertEquals(Phase.ERASED, member.engine.status(member.circleId.text).phase)
        assertNull(keys.load(formation, AuthorizationKeySlot.ACTIVE))
    }

    @Test
    fun theEngineDatabaseIsNotBackedUp() {
        AndroidCircleStorage.openEngine(context).close()
        AndroidCircleStorage.openEngine(context).close() // reopens
        val directory = AndroidCircleStorage.directory(context)
        assertEquals(context.noBackupFilesDir, directory.parentFile)
        assertTrue(File(directory, "circle-mls.sqlite").exists())
    }
}
