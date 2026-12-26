package com.agentflow.mobile.core.network.realtime

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.FollowupsJsonParser
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

internal fun parseFollowupsEvent(
    type: String,
    payload: JsonObject,
    envelopeSessionId: String?,
    timestampMs: Long,
): DeskRealtimeEvent.SessionFollowupsUpdated? {
    if (type != "agent.item.completed") return null
    val item = payload["item"] as? JsonObject ?: return null
    val followups = FollowupsJsonParser.parse(item) ?: return null
    val sessionId = (payload["sessionId"] as? JsonPrimitive)?.takeIf { it.isString }?.content?.trim()
        ?.takeIf { it.isNotEmpty() }
        ?: envelopeSessionId
        ?: return null
    return DeskRealtimeEvent.SessionFollowupsUpdated(
        sessionId = sessionId,
        followups = followups,
        timestampEpochMs = timestampMs,
    )
}
