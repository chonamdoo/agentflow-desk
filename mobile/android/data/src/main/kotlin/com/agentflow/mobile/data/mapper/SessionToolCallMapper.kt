package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.SessionToolCall
import com.agentflow.mobile.core.model.SessionToolChange
import com.agentflow.mobile.core.model.SessionToolStatus
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

internal object SessionToolCallMapper {
    fun map(item: JsonObject, fallbackId: String): SessionToolCall? {
        if (item.string("kind") != "tool_call") return null
        val toolName = item.string("toolName")
        val server = item.string("server")
        val tool = item.string("tool")
        val target = listOf(
            item.string("command"),
            item.string("path"),
            item.string("query"),
            item.string("url"),
            listOf(server, tool).filter { it.isNotEmpty() }.joinToString(" · "),
            item.string("action"),
        ).firstOrNull { it.isNotEmpty() }.orEmpty()
        val output = item["output"] as? JsonObject
        return SessionToolCall(
            id = item.string("id").ifEmpty { fallbackId },
            toolKind = item.string("toolKind"),
            title = item.string("title").ifEmpty { toolName },
            target = target,
            status = when (item.string("status")) {
                "in_progress", "running" -> SessionToolStatus.RUNNING
                "cancelled" -> SessionToolStatus.CANCELLED
                "failed" -> SessionToolStatus.FAILED
                "declined" -> SessionToolStatus.DECLINED
                else -> SessionToolStatus.SUCCEEDED
            },
            changes = (item["changes"] as? JsonArray).orEmpty().mapNotNull { element ->
                val change = element as? JsonObject ?: return@mapNotNull null
                val path = change.string("path").ifEmpty { return@mapNotNull null }
                SessionToolChange(
                    path = path,
                    change = change.string("change"),
                    previousPath = change.string("previousPath").ifEmpty { null },
                    additions = change.string("additions").toIntOrNull(),
                    deletions = change.string("deletions").toIntOrNull(),
                )
            }.toImmutableList(),
            exitCode = item.string("exitCode").toIntOrNull(),
            output = output?.string("text").orEmpty(),
            outputTruncated = output?.string("truncated") == "true",
            error = (item["error"] as? JsonObject)?.string("message").orEmpty(),
        )
    }

    private fun JsonObject.string(key: String): String =
        (this[key] as? JsonPrimitive)?.takeIf { it !is JsonNull }?.contentOrNull?.trim().orEmpty()
}
