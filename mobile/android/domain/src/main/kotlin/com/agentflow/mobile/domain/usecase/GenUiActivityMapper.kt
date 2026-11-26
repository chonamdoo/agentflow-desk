package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiPolicyGate
import com.agentflow.mobile.core.model.GenUiRequest
import com.agentflow.mobile.core.model.GenUiStatus
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive

/**
 * Reads agent-drawn UI blocks from AG-UI `ACTIVITY_SNAPSHOT` events of type `genui` (any letter case)
 * (`content: { blockId, status, componentType, title, submitLabel, payload }`, the shape the host emits)
 * and runs each through the policy gate. Nothing is rendered unless the host sends such activities.
 */
object GenUiActivityMapper {
    const val ACTIVITY_TYPE = "genui"
    private const val MESSAGE_ID_PREFIX = "genui:"
    private val json = Json { ignoreUnknownKeys = true; isLenient = true }

    fun evaluate(botDisplayName: String, activities: Collection<AgUiActivity>): List<GenUiGateResult> =
        activities
            .filter { it.activityType.equals(ACTIVITY_TYPE, ignoreCase = true) }
            .sortedBy { it.updatedAt }
            .mapNotNull { toRequest(botDisplayName, it) }
            .map(GenUiPolicyGate::evaluate)

    private fun toRequest(botDisplayName: String, activity: AgUiActivity): GenUiRequest? {
        val content: JsonObject = activity.content
        val componentType = (content["componentType"] ?: content["kind"])?.jsonPrimitive?.contentOrNull ?: return null
        val title = content["title"]?.jsonPrimitive?.contentOrNull.orEmpty()
        val payload = (content["payload"] as? JsonObject)?.let {
            runCatching { json.decodeFromJsonElement(GenUiPayload.serializer(), it) }.getOrNull()
        } ?: GenUiPayload()
        val blockId = content["blockId"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
            ?: activity.messageId.removePrefix(MESSAGE_ID_PREFIX)
        return GenUiRequest(
            id = activity.messageId,
            botDisplayName = botDisplayName,
            componentType = componentType,
            title = title,
            payload = payload,
            blockId = blockId,
            status = content["status"]?.jsonPrimitive?.contentOrNull?.lowercase() ?: GenUiStatus.OPEN,
            submitLabel = content["submitLabel"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() },
        )
    }
}
