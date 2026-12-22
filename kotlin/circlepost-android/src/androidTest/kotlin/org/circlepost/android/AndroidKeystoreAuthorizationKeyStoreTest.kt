package org.circlepost.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.security.KeyStore
import org.circlepost.AuthorizationKey
import org.circlepost.AuthorizationKeySlot
import org.circlepost.AuthorizationKeyStoreException
import org.circlepost.FormationId
import org.circlepost.Identifier16
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class AndroidKeystoreAuthorizationKeyStoreTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val directory = File(AndroidCircleStorage.directory(context), "keys")
    private val store = AndroidKeystoreAuthorizationKeyStore(context)
    private val formation: FormationId = Identifier16.random()

    @Before
    @After
    fun clean() {
        directory.deleteRecursively()
        keystore().deleteEntry(AndroidKeystoreAuthorizationKeyStore.ALIAS)
    }

    private fun keystore() = KeyStore.getInstance(AndroidKeystoreAuthorizationKeyStore.PROVIDER).apply { load(null) }

    private fun file(formationId: FormationId, slot: AuthorizationKeySlot) = File(directory, "${formationId.text}.${slot.rawValue}")

    @Test
    fun keysSurviveANewInstanceAndSlotsAreSeparate() {
        val active = AuthorizationKey.generate()
        val pending = AuthorizationKey.generate()
        assertNull(store.load(formation, AuthorizationKeySlot.ACTIVE))
        store.save(active, formation, AuthorizationKeySlot.ACTIVE)
        store.save(pending, formation, AuthorizationKeySlot.PENDING)

        val reopened = AndroidKeystoreAuthorizationKeyStore(context)
        val loaded = reopened.load(formation, AuthorizationKeySlot.ACTIVE)!!
        assertEquals(active.keyId, loaded.keyId)
        assertArrayEquals(active.sign("m".toByteArray()), loaded.sign("m".toByteArray()))
        assertEquals(pending.keyId, reopened.load(formation, AuthorizationKeySlot.PENDING)!!.keyId)
        assertNull(reopened.load(Identifier16.random(), AuthorizationKeySlot.ACTIVE))
    }

    @Test
    fun saveReplacesAndDeleteIsRepeatable() {
        store.save(AuthorizationKey.generate(), formation, AuthorizationKeySlot.ACTIVE)
        val next = AuthorizationKey.generate()
        store.save(next, formation, AuthorizationKeySlot.ACTIVE)
        assertEquals(next.keyId, store.load(formation, AuthorizationKeySlot.ACTIVE)!!.keyId)
        assertEquals(listOf("${formation.text}.active"), directory.list()!!.toList())
        store.delete(formation, AuthorizationKeySlot.ACTIVE)
        store.delete(formation, AuthorizationKeySlot.ACTIVE)
        assertNull(store.load(formation, AuthorizationKeySlot.ACTIVE))
    }

    @Test
    fun theFileDoesNotShowTheKeyAndIsNotBackedUp() {
        val key = AuthorizationKey.generate()
        store.save(key, formation, AuthorizationKeySlot.ACTIVE)
        val file = file(formation, AuthorizationKeySlot.ACTIVE)
        val stored = file.readBytes().toList()
        val secret = key.storageRepresentation.toList()
        assertFalse(stored.windowed(8).any { it == secret.subList(0, 8) || it == secret.subList(22, 30) })
        assertEquals(context.noBackupFilesDir, file.parentFile!!.parentFile!!.parentFile)
        assertNull("the wrapping key cannot be exported", keystore().getKey(AndroidKeystoreAuthorizationKeyStore.ALIAS, null).encoded)
    }

    @Test
    fun aChangedOrMovedFileDoesNotOpen() {
        store.save(AuthorizationKey.generate(), formation, AuthorizationKeySlot.ACTIVE)
        val file = file(formation, AuthorizationKeySlot.ACTIVE)
        val original = file.readBytes()

        file.copyTo(file(formation, AuthorizationKeySlot.PENDING))
        assertThrows(AuthorizationKeyStoreException::class.java) { store.load(formation, AuthorizationKeySlot.PENDING) }

        for (index in listOf(0, 1, 13, original.size - 1)) {
            file.writeBytes(original.copyOf().also { it[index] = (it[index].toInt() xor 1).toByte() })
            assertThrows(AuthorizationKeyStoreException::class.java) { store.load(formation, AuthorizationKeySlot.ACTIVE) }
        }
        file.writeBytes(ByteArray(0))
        assertThrows(AuthorizationKeyStoreException::class.java) { store.load(formation, AuthorizationKeySlot.ACTIVE) }
    }

    @Test
    fun aLostKeystoreKeyIsAnErrorAndNotAMissingKey() {
        store.save(AuthorizationKey.generate(), formation, AuthorizationKeySlot.ACTIVE)
        keystore().deleteEntry(AndroidKeystoreAuthorizationKeyStore.ALIAS)
        assertThrows(AuthorizationKeyStoreException::class.java) { store.load(formation, AuthorizationKeySlot.ACTIVE) }
        // A new key can be stored again.
        val next = AuthorizationKey.generate()
        store.save(next, formation, AuthorizationKeySlot.ACTIVE)
        assertEquals(next.keyId, store.load(formation, AuthorizationKeySlot.ACTIVE)!!.keyId)
    }
}
