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
        message: (Int, SessionItemDto) -> ProjectSessionMessage?,
    ): List<ProjectSessionMessage> {
        val woven = ArrayList<Pair<String, ProjectSessionMessage>>(items.size)
        val pending = LinkedHashMap<String, SessionWorkRow>()
        var pendingTurn = ""
        var pendingAt = 0L

        fun flush() {
            val first = pending.keys.firstOrNull() ?: return
            val block = ProjectSessionMessage(
                messageId = "work-$first",
                role = BotChatRole.SYSTEM,
                content = "",
                createdAtEpochMs = pendingAt,
                work = pending.values.toList().toImmutableList(),
            )
            woven.add(endOfTurn(woven, pendingTurn), pendingTurn to block)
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

        for ((index, entry) in items.withIndex()) {
            val obj = entry.item as? JsonObject ?: continue
            if (entry.turnId != pendingTurn) flush()
            val fallbackId = "${entry.turnId}-${entry.position}"
            val row = SessionWorkJsonParser.parseItem(obj, fallbackId)
            if (row != null) {
                hold(entry, listOf(row))
                continue
            }
            val mapped = message(index, entry)
            val kind = (obj["kind"] as? JsonPrimitive)?.content?.trim()?.lowercase().orEmpty()
            if (kind !in ANSWER_KINDS) {
                if (mapped != null) {
                    flush()
                    woven += entry.turnId to mapped
                }
                continue
            }
            val itemId = (obj["id"] as? JsonPrimitive)?.takeIf { it.isString }?.content?.takeIf { it.isNotBlank() } ?: fallbackId
            val files = SessionWorkJsonParser.parseFileEvidence(obj, itemId)
            if (files.isNotEmpty()) hold(entry, files)
            if (mapped != null) {
                woven += entry.turnId to mapped.copy(work = pending.values.toList().toImmutableList())
                pending.clear()
            } else if (files.isNotEmpty()) {
                flush()
            }
        }
        flush()
        return woven.map { it.second }
    }

    private fun endOfTurn(woven: List<Pair<String, ProjectSessionMessage>>, turnId: String): Int {
        val own = woven.indexOfLast { it.first == turnId }
        if (turnId.isBlank() || own < 0) return woven.size
        val next = (own + 1 until woven.size).firstOrNull { woven[it].first.isNotBlank() && woven[it].first != turnId }
        return next ?: woven.size
    }
}
