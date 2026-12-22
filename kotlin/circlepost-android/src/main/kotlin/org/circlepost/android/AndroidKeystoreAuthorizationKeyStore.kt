// Authorization keys at rest on Android (SDK-D22 §3.3). Each Ed25519 key is a
// file under `noBackupFilesDir`, encrypted with an AES-256-GCM key that never
// leaves the Android Keystore. The Ed25519 key itself is in app memory while
// it signs: Ed25519 inside the Keystore depends on the device.
//
// File: one version octet, the 12-octet nonce, the ciphertext with its tag.
// The file name (FormationID and slot) is authenticated, so a file moved to
// another Circle or slot does not open.
package org.circlepost.android

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.system.Os
import android.system.OsConstants
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.file.Files
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import org.circlepost.AuthorizationKey
import org.circlepost.AuthorizationKeySlot
import org.circlepost.AuthorizationKeyStore
import org.circlepost.AuthorizationKeyStoreException
import org.circlepost.FormationId

/**
 * The [AuthorizationKeyStore] for Android. A key that exists but cannot be
 * read (changed file, lost Keystore key) is an [AuthorizationKeyStoreException],
 * never "no key". Usable while the device is locked, so that an app can
 * receive in the background.
 */
public class AndroidKeystoreAuthorizationKeyStore(context: Context) : AuthorizationKeyStore {
    private val directory = File(AndroidCircleStorage.directory(context), "keys")

    override fun save(key: AuthorizationKey, formationId: FormationId, slot: AuthorizationKeySlot): Unit =
        synchronized(lock) {
            storing("save") {
                val file = file(formationId, slot)
                val plaintext = key.storageRepresentation
                val sealed = try {
                    val cipher = Cipher.getInstance(TRANSFORMATION)
                    cipher.init(Cipher.ENCRYPT_MODE, wrappingKey() ?: createWrappingKey())
                    cipher.updateAAD(file.name.encodeToByteArray())
                    val ciphertext = cipher.doFinal(plaintext)
                    check(cipher.iv.size == NONCE_SIZE) { "unexpected nonce size ${cipher.iv.size}" }
                    byteArrayOf(VERSION) + cipher.iv + ciphertext
                } finally {
                    plaintext.fill(0)
                }
                Files.createDirectories(directory.toPath())
                val temporary = File(directory, file.name + ".tmp")
                FileOutputStream(temporary).use {
                    it.write(sealed)
                    it.fd.sync()
                }
                Os.rename(temporary.path, file.path)
                syncDirectory()
            }
        }

    override fun load(formationId: FormationId, slot: AuthorizationKeySlot): AuthorizationKey? =
        synchronized(lock) {
            storing("load") {
                val file = file(formationId, slot)
                if (!file.exists()) return null
                val sealed = file.readBytes()
                if (sealed.size <= 1 + NONCE_SIZE || sealed[0] != VERSION) throw AuthorizationKeyStoreException("corrupt")
                val wrappingKey = wrappingKey() ?: throw AuthorizationKeyStoreException("the Keystore key is gone")
                val cipher = Cipher.getInstance(TRANSFORMATION)
                cipher.init(Cipher.DECRYPT_MODE, wrappingKey, GCMParameterSpec(TAG_BITS, sealed, 1, NONCE_SIZE))
                cipher.updateAAD(file.name.encodeToByteArray())
                val plaintext = cipher.doFinal(sealed, 1 + NONCE_SIZE, sealed.size - 1 - NONCE_SIZE)
                try {
                    AuthorizationKey.fromStorage(plaintext)
                } finally {
                    plaintext.fill(0)
                }
            }
        }

    override fun delete(formationId: FormationId, slot: AuthorizationKeySlot): Unit =
        synchronized(lock) {
            storing("delete") {
                if (Files.deleteIfExists(file(formationId, slot).toPath())) syncDirectory()
            }
        }

    private fun file(formationId: FormationId, slot: AuthorizationKeySlot) =
        File(directory, formationId.text + "." + slot.rawValue)

    /** A rename or removal is durable only once its directory is. */
    private fun syncDirectory() {
        val descriptor = Os.open(directory.path, OsConstants.O_RDONLY, 0)
        try {
            Os.fsync(descriptor)
        } finally {
            Os.close(descriptor)
        }
    }

    private fun wrappingKey(): SecretKey? =
        KeyStore.getInstance(PROVIDER).apply { load(null) }.getKey(ALIAS, null) as SecretKey?

    private fun createWrappingKey(): SecretKey =
        KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER).run {
            init(
                KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setKeySize(256)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .build(),
            )
            generateKey()
        }

    private inline fun <T> storing(action: String, block: () -> T): T = try {
        block()
    } catch (e: AuthorizationKeyStoreException) {
        throw e
    } catch (e: GeneralSecurityException) {
        throw failure(action, e)
    } catch (e: IOException) {
        throw failure(action, e)
    } catch (e: android.system.ErrnoException) {
        throw failure(action, e)
    }

    private fun failure(action: String, cause: Exception) =
        AuthorizationKeyStoreException("$action: $cause").apply { initCause(cause) }

    internal companion object {
        const val PROVIDER = "AndroidKeyStore"
        const val ALIAS = "org.circlepost.authorization-keys"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val VERSION: Byte = 1
        private const val NONCE_SIZE = 12
        private const val TAG_BITS = 128

        /** One lock for all instances: they share the files and the Keystore key. */
        private val lock = Any()
    }
}
