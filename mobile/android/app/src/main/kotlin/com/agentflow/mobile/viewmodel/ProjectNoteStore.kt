package com.agentflow.mobile.viewmodel

import android.content.Context
import androidx.lifecycle.ViewModel
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import dagger.hilt.android.lifecycle.HiltViewModel
import dagger.hilt.android.qualifiers.ApplicationContext
import java.security.MessageDigest
import javax.inject.Inject
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal fun noteKey(host: HostProfile, projectId: String): String {
    val identity = listOf(host.id, host.baseUrl, host.environmentId.orEmpty(), host.pairedAtEpochMs.toString(), host.scope, projectId)
        .joinToString("") { it.length.toString() + ":" + it }
    return MessageDigest.getInstance("SHA-256").digest(identity.toByteArray()).joinToString("") { "%02x".format(it) }
}

@HiltViewModel
internal class ProjectNoteStore @Inject constructor(
    @ApplicationContext context: Context,
    private val cipher: KeystoreTokenCipher,
) : ViewModel() {
    private val notes = context.getSharedPreferences("private_project_notes", Context.MODE_PRIVATE)

    suspend fun read(id: String): Result<String> = withContext(Dispatchers.IO) {
        runCatching {
            val saved = notes.getString(id, null) ?: return@runCatching ""
            val text = requireNotNull(cipher.decrypt(saved))
            require(text.startsWith(id))
            text.removePrefix(id)
        }
    }

    suspend fun save(id: String, value: String): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val editor = notes.edit()
            if (value.isBlank()) editor.remove(id)
            else editor.putString(id, cipher.encrypt(id + value))
            check(editor.commit())
        }
    }
}
