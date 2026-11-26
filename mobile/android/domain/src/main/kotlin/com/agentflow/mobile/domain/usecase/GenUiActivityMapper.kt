package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiPolicyGate
import com.agentflow.mobile.core.model.GenUiRequest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive

/**
 * Reads agent-drawn UI blocks from AG-UI `ACTIVITY_SNAPSHOT` events of type `GENUI`
 * (`content: { componentType, title, payload }`) and runs each through the policy gate.
 * Nothing is rendered unless the host sends such activities; the gate decides what may be drawn.
 */
object GenUiActivityMapper {
    const val ACTIVITY_TYPE = "GENUI"
    private val json = Json { ignoreUnknownKeys = true; isLenient = true }

    fun evaluate(botDisplayName: String, activities: Collection<AgUiActivity>): List<GenUiGateResult> =
        activities
            .filter { it.activityType == ACTIVITY_TYPE }
            .sortedBy { it.updatedAt }
            .mapNotNull { toRequest(botDisplayName, it) }
            .map(GenUiPolicyGate::evaluate)

    private fun toRequest(botDisplayName: String, activity: AgUiActivity): GenUiRequest? {
        val content: JsonObject = activity.content
        val componentType = content["componentType"]?.jsonPrimitive?.contentOrNull ?: return null
        val title = content["title"]?.jsonPrimitive?.contentOrNull.orEmpty()
        val payload = (content["payload"] as? JsonObject)?.let {
            runCatching { json.decodeFromJsonElement(GenUiPayload.serializer(), it) }.getOrNull()
        } ?: GenUiPayload()
        return GenUiRequest(
            id = activity.messageId,
            botDisplayName = botDisplayName,
            componentType = componentType,
            title = title,
            payload = payload,
        )
    }
}
