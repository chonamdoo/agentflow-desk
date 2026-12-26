package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

@Immutable
data class FollowupSuggestion(
    val prompt: String,
    val label: String? = null,
) {
    val displayText: String
        get() = label?.trim()?.takeIf { it.isNotEmpty() } ?: prompt
}

@Immutable
data class FollowupList(
    val itemId: String,
    val source: String,
    val suggestions: ImmutableList<FollowupSuggestion>,
)

object FollowupsJsonParser {
    const val MAX_SUGGESTIONS = 4

    fun parse(obj: JsonObject, fallbackItemId: String = ""): FollowupList? {
        val kind = obj["kind"].stringOrNull()?.trim() ?: return null
        if (kind != "followups") return null
        val rawSuggestions = obj["suggestions"] as? JsonArray ?: return null
        val parsed = buildList {
            for (element in rawSuggestions) {
                val entry = element as? JsonObject ?: continue
                val prompt = entry["prompt"].stringOrNull()?.trim()?.takeIf { it.isNotEmpty() } ?: continue
                val label = entry["label"].stringOrNull()?.trim()?.takeIf { it.isNotEmpty() }
                add(FollowupSuggestion(prompt = prompt, label = label))
                if (size >= MAX_SUGGESTIONS) break
            }
        }
        if (parsed.isEmpty()) return null
        val itemId = obj["id"].stringOrNull()?.trim()?.takeIf { it.isNotEmpty() } ?: fallbackItemId
        val source = obj["source"].stringOrNull()?.trim()?.takeIf { it.isNotEmpty() } ?: "utility"
        return FollowupList(
            itemId = itemId,
            source = source,
            suggestions = parsed.toImmutableList(),
        )
    }

    private fun kotlinx.serialization.json.JsonElement?.stringOrNull(): String? =
        (this as? JsonPrimitive)?.takeIf { it !is JsonNull && it.isString }?.contentOrNull
}
