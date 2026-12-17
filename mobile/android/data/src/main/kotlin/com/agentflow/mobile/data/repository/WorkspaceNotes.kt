package com.agentflow.mobile.data.repository

import android.content.Context
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import dagger.hilt.android.qualifiers.ApplicationContext
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.NoSuchFileException
import java.nio.file.StandardCopyOption
import java.security.GeneralSecurityException
import java.security.MessageDigest
import java.security.ProviderException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

internal fun noteSlot(host: HostProfile, project: String): String {
    val key = listOf("workspace-v1", host.id, host.baseUrl, host.environmentId, host.pairedAtEpochMs.toString(), host.scope, project)
    return MessageDigest.getInstance("SHA-256").digest(Json.encodeToString(key).toByteArray()).joinToString("") { "%02x".format(it) }
}

@Singleton
class WorkspaceNotes internal constructor(
    private val directory: File,
    private val seal: (String) -> String,
    private val open: (String) -> String?,
) {
    @Inject constructor(@ApplicationContext context: Context, cipher: KeystoreTokenCipher) :
        this(File(context.noBackupFilesDir, "workspace-notes"), cipher::encrypt, cipher::decrypt)

    private val mutex = Mutex()

    internal suspend fun access(
        slot: String,
        text: String?,
        expected: String?,
        checkConnection: () -> Unit,
    ): String = withContext(Dispatchers.IO) {
        mutex.withLock {
            val target = directory.toPath().resolve(slot)
            val prefix = "note:$slot:"
            try {
                checkConnection()
                val saved = try {
                    val value = open(Files.readAllBytes(target).decodeToString())
                    if (value == null || !value.startsWith(prefix)) throw IOException()
                    value.removePrefix(prefix)
                } catch (_: NoSuchFileException) {
                    ""
                }
                if (text == null) return@withLock saved
                if (saved != expected) throw IOException()
                Files.createDirectories(directory.toPath())
                val temp = Files.createTempFile(directory.toPath(), "draft", ".tmp")
                try {
                    val bytes = seal(prefix + text).toByteArray()
                    temp.toFile().outputStream().use { it.write(bytes); it.fd.sync() }
                    ensureActive()
                    checkConnection()
                    Files.move(temp, target, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
                } finally {
                    Files.deleteIfExists(temp)
                }
                text
            } catch (error: GeneralSecurityException) {
                throw IOException(error)
            } catch (error: ProviderException) {
                throw IOException(error)
            }
        }
    }
}
