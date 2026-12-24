package com.agentflow.mobile.core.network.realtime

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.ReportedTodoJsonParser
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

private val TODO_ITEM_EVENTS = setOf("agent.item.started", "agent.item.updated", "agent.item.completed")

internal fun parseReportedTodoEvent(
    type: String,
    payload: JsonObject,
    envelopeSessionId: String?,
    timestampMs: Long,
): DeskRealtimeEvent.ReportedTodoUpdated? {
    if (type !in TODO_ITEM_EVENTS) return null
    val todoList = (payload["item"] as? JsonObject)?.let(ReportedTodoJsonParser::parse) ?: return null
    val sessionId = (payload["sessionId"] as? JsonPrimitive)?.takeIf { it.isString }?.content?.trim()
        ?.takeIf { it.isNotEmpty() }
        ?: envelopeSessionId
        ?: return null
    return DeskRealtimeEvent.ReportedTodoUpdated(
        sessionId = sessionId,
        todoList = todoList,
        timestampEpochMs = timestampMs,
    )
}
