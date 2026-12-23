package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.SessionWorkJsonParser
import com.agentflow.mobile.core.model.SessionWorkRow
import com.agentflow.mobile.core.network.dto.SessionItemDto
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

internal object SessionWorkMapper {
    private val ANSWER_KINDS = setOf("assistant_message", "agent_message", "error")

    fun weave(
        items: List<SessionItemDto>,
        message: (SessionItemDto) -> ProjectSessionMessage?,
    ): List<ProjectSessionMessage> {
        val woven = ArrayList<ProjectSessionMessage>(items.size)
        val pending = LinkedHashMap<String, SessionWorkRow>()
        var pendingTurn = ""
        var pendingAt = 0L

        fun flush() {
            val first = pending.keys.firstOrNull() ?: return
            woven += ProjectSessionMessage(
                messageId = "work-$first",
                role = BotChatRole.SYSTEM,
                content = "",
                createdAtEpochMs = pendingAt,
                work = pending.values.toList().toImmutableList(),
            )
            pending.clear()
        }

        fun hold(entry: SessionItemDto, rows: List<SessionWorkRow>) {
            if (pending.isEmpty()) {
                pendingTurn = entry.turnId
                pendingAt = DeskMappers.parseInstantMs(entry.createdAt)
                    ?: DeskMappers.parseInstantMs(entry.updatedAt)
                    ?: 0L
            }
            rows.forEach { pending[it.rowId] = it }
        }

        for (entry in items) {
            val obj = entry.item as? JsonObject ?: continue
            if (entry.turnId != pendingTurn) flush()
            val fallbackId = "${entry.turnId}-${entry.position}"
            val row = SessionWorkJsonParser.parseItem(obj, fallbackId)
            if (row != null) {
                hold(entry, listOf(row))
                continue
            }
            val mapped = message(entry)
            val kind = (obj["kind"] as? JsonPrimitive)?.content?.trim()?.lowercase().orEmpty()
            if (kind !in ANSWER_KINDS) {
                if (mapped != null) {
                    flush()
                    woven += mapped
                }
                continue
            }
            val itemId = (obj["id"] as? JsonPrimitive)?.content?.takeIf { it.isNotBlank() } ?: fallbackId
            val files = SessionWorkJsonParser.parseFileEvidence(obj, itemId)
            if (files.isNotEmpty()) hold(entry, files)
            if (mapped != null) {
                woven += mapped.copy(work = pending.values.toList().toImmutableList())
                pending.clear()
            } else if (files.isNotEmpty()) {
                flush()
            }
        }
        flush()
        return woven
    }
}
