package com.agentflow.mobile.data.repository

import android.content.Context
import android.content.SharedPreferences
import com.agentflow.mobile.domain.usecase.GenUiHoldArchive
import com.agentflow.mobile.domain.usecase.GenUiHoldRecord
import com.agentflow.mobile.domain.usecase.GenUiThread
import dagger.hilt.android.qualifiers.ApplicationContext
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive

@Singleton
class SharedPrefsGenUiHoldArchive internal constructor(private val prefs: SharedPreferences) : GenUiHoldArchive {
    @Inject
    constructor(@ApplicationContext context: Context) :
        this(context.getSharedPreferences("agentflow_genui_holds", Context.MODE_PRIVATE))

    override fun load(thread: GenUiThread): GenUiHoldRecord? {
        val raw = prefs.getString(keyOf(thread) ?: return null, null) ?: return null
        val saved = runCatching { Json.decodeFromString(SavedHold.serializer(), raw) }.getOrNull()
            ?: return GenUiHoldRecord(isThreadHeld = true)
        return GenUiHoldRecord(saved.isThreadHeld, saved.heldBlockIds, saved.submittedBlockIds)
    }

    override fun save(thread: GenUiThread, record: GenUiHoldRecord?) {
        val key = keyOf(thread) ?: return
        val editor = prefs.edit()
        if (record == null) {
            editor.remove(key)
        } else {
            val saved = SavedHold(record.isThreadHeld, record.heldBlockIds, record.submittedBlockIds)
            editor.putString(key, Json.encodeToString(SavedHold.serializer(), saved))
        }
        editor.apply()
    }

    private fun keyOf(thread: GenUiThread): String? = thread.host?.let { host ->
        JsonArray(
            listOf(
                JsonPrimitive(host.hostId),
                JsonPrimitive(host.baseUrl),
                JsonPrimitive(host.pairedAtEpochMs),
                JsonPrimitive(thread.botId),
            ),
        ).toString()
    }
}

@Serializable
private data class SavedHold(
    val isThreadHeld: Boolean,
    val heldBlockIds: Set<String>,
    val submittedBlockIds: Set<String>,
)
