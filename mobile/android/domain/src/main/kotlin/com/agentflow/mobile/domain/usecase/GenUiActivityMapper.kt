package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.A2UiComponentNode
import com.agentflow.mobile.core.model.A2UiSurface
import com.agentflow.mobile.core.model.A2UiSurfaceValidator
import com.agentflow.mobile.core.model.A2UiValidationResult
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiPolicyGate
import com.agentflow.mobile.core.model.GenUiRequest
import com.agentflow.mobile.core.model.GenUiStatus
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

/**
 * Reads agent-drawn UI blocks from AG-UI `ACTIVITY_SNAPSHOT` events of type `genui` (any letter case),
 * supporting both legacy `{ componentType, title, payload }` and finalized A2UI v1.0 surfaces,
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
        val blockId = content["blockId"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
            ?: activity.messageId.removePrefix(MESSAGE_ID_PREFIX)
        val status = content["status"]?.jsonPrimitive?.contentOrNull?.lowercase() ?: GenUiStatus.OPEN
        val rawComponentType = (content["componentType"] ?: content["kind"])?.jsonPrimitive?.contentOrNull

        val a2uiSource = (content["a2ui"] as? JsonObject)
            ?: content.takeIf { it["components"] is JsonArray || it["messages"] is JsonArray }
        if (a2uiSource != null) {
            val surface = parseA2UiSurface(a2uiSource, blockId)
            when (val validated = A2UiSurfaceValidator.validate(surface)) {
                is A2UiValidationResult.Rejected -> {
                    return GenUiRequest(
                        id = activity.messageId,
                        botDisplayName = botDisplayName,
                        componentType = "a2ui_rejected:${validated.code}",
                        title = content["title"]?.jsonPrimitive?.contentOrNull.orEmpty(),
                        payload = GenUiPayload(fallbackText = validated.fallbackText),
                        blockId = blockId,
                        status = status,
                    )
                }
                is A2UiValidationResult.Valid -> {
                    if (rawComponentType.isNullOrBlank()) {
                        return GenUiRequest(
                            id = activity.messageId,
                            botDisplayName = botDisplayName,
                            componentType = validated.kind.wireType,
                            title = content["title"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
                                ?: validated.title,
                            payload = validated.payload,
                            blockId = blockId,
                            status = status,
                            submitLabel = content["submitLabel"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
                                ?: validated.submitLabel,
                        )
                    }
                }
            }
        }

        val componentType = rawComponentType ?: return null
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
            blockId = blockId,
            status = status,
            submitLabel = content["submitLabel"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() },
        )
    }

    private fun parseA2UiSurface(obj: JsonObject, fallbackSurfaceId: String): A2UiSurface {
        val surfaceId = obj["surfaceId"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
            ?: fallbackSurfaceId
        val root = (obj["root"] ?: obj["rootId"])?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
            ?: "root"
        val kindHint = (obj["kindHint"] ?: obj["kind"])?.jsonPrimitive?.contentOrNull
        val rawComponents = (obj["components"] as? JsonArray).orEmpty()
        val components = rawComponents.mapNotNull { parseNode(it as? JsonObject ?: return@mapNotNull null) }
        val dataModel = (obj["dataModel"] as? JsonObject)?.let { toPlainMap(it) } ?: emptyMap()
        return A2UiSurface(
            surfaceId = surfaceId,
            root = root,
            kindHint = kindHint,
            components = components,
            dataModel = dataModel,
        )
    }

    private fun parseNode(obj: JsonObject): A2UiComponentNode? {
        val id = obj["id"]?.jsonPrimitive?.contentOrNull?.trim().orEmpty()
        val comp = (obj["component"] ?: obj["type"])?.jsonPrimitive?.contentOrNull?.trim().orEmpty()
        if (id.isEmpty() || comp.isEmpty()) return null
        val propsObj = (obj["props"] as? JsonObject) ?: obj
        val child = (obj["child"] ?: propsObj["child"])?.jsonPrimitive?.contentOrNull
        val rawChildren = (obj["children"] ?: propsObj["children"]) as? JsonArray
        val children = rawChildren?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull } ?: emptyList()
        val props = toPlainMap(propsObj).filterKeys { it !in setOf("id", "component", "type", "child", "children", "props") }
        return A2UiComponentNode(id = id, component = comp, child = child, children = children, props = props)
    }

    private fun toPlainMap(obj: JsonObject): Map<String, Any?> =
        obj.mapValues { (_, v) -> toPlainValue(v) }

    private fun toPlainValue(element: JsonElement): Any? = when (element) {
        is JsonNull -> null
        is JsonPrimitive -> when {
            element.isString -> element.content
            element.booleanOrNull != null -> element.booleanOrNull
            element.longOrNull != null -> element.longOrNull
            element.doubleOrNull != null -> element.doubleOrNull
            else -> element.content
        }
        is JsonObject -> toPlainMap(element)
        is JsonArray -> element.map { toPlainValue(it) }
    }
}
