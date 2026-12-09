package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.A2UiComponentNode
import com.agentflow.mobile.core.model.A2UiSurface
import com.agentflow.mobile.core.model.A2UiSurfaceValidator
import com.agentflow.mobile.core.model.A2UiValidationResult
import com.agentflow.mobile.core.model.DecisionEvidenceJsonParser
import com.agentflow.mobile.core.model.DecisionEvidenceSanitizer
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiPolicyGate
import com.agentflow.mobile.core.model.GenUiRequest
import com.agentflow.mobile.core.model.GenUiSelectOption
import com.agentflow.mobile.core.model.GenUiStatus
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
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

data class CoreGenUiBlock(val fenceIndex: Int, val result: GenUiGateResult)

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

    fun evaluateCoreBlocks(botDisplayName: String, itemId: String, item: JsonObject, updatedAt: Long): List<CoreGenUiBlock> =
        (item["genuiBlocks"] as? JsonArray).orEmpty().mapNotNull { entry ->
            val entryObj = entry as? JsonObject ?: return@mapNotNull null
            val block = entryObj["block"] as? JsonObject ?: return@mapNotNull null
            val fenceIndex = (entryObj["fenceIndex"] as? JsonPrimitive)?.contentOrNull?.toIntOrNull() ?: return@mapNotNull null
            val blockId = (entryObj["blockId"] as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotBlank() } ?: "$itemId:$fenceIndex"
            val content = JsonObject(withRootKind(block).filterKeys { it != "a2ui" } + ("blockId" to JsonPrimitive(blockId)))
            val request = toRequest(botDisplayName, AgUiActivity("$MESSAGE_ID_PREFIX$blockId", ACTIVITY_TYPE, content, updatedAt))
                ?: return@mapNotNull null
            CoreGenUiBlock(fenceIndex, GenUiPolicyGate.evaluate(request))
        }

    private fun withRootKind(block: JsonObject): JsonObject {
        if (block["kind"] != null || block["componentType"] != null) return block
        val nested = ((block["content"] as? JsonObject)?.get("kind") ?: (block["payload"] as? JsonObject)?.get("kind")) ?: return block
        return JsonObject(block + ("kind" to nested))
    }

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
                        val enrichedPayload = attachDecisionEvidence(
                            basePayload = validated.payload,
                            content = content,
                            payloadObj = content["payload"] as? JsonObject,
                            allowOptions = validated.kind == GenUiAllowedKind.SELECT_LIST,
                        )
                        return GenUiRequest(
                            id = activity.messageId,
                            botDisplayName = botDisplayName,
                            componentType = validated.kind.wireType,
                            title = content["title"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
                                ?: validated.title,
                            payload = enrichedPayload,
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
        val nestedContent = content["content"] as? JsonObject
        val payloadObj = content["payload"] as? JsonObject
        val basePayloadObj = (nestedContent?.get("payload") as? JsonObject) ?: payloadObj ?: nestedContent
        val basePayload = decodeBasePayload(basePayloadObj)
        val allowOptions = GenUiAllowedKind.fromWire(componentType) == GenUiAllowedKind.SELECT_LIST
        val payload = attachDecisionEvidence(
            basePayload = basePayload,
            content = content,
            payloadObj = payloadObj,
            allowOptions = allowOptions,
        )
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

    private fun decodeBasePayload(payloadObj: JsonObject?): GenUiPayload {
        if (payloadObj == null) return GenUiPayload()
        val excluded = setOf("options", "items", "impact", "pros", "cons", "recommendation", "unverified", "unverifiedOverflow", "triangulation", "groundingSkipped")
        return runCatching { json.decodeFromJsonElement(GenUiPayload.serializer(), JsonObject(payloadObj.filterKeys { it !in excluded })) }
            .getOrDefault(GenUiPayload())
    }

    private fun hasNonEmptyOptions(obj: JsonObject?): Boolean =
        ((obj?.get("options") as? JsonArray)?.isNotEmpty() == true) ||
            ((obj?.get("items") as? JsonArray)?.isNotEmpty() == true)

    private fun resolveDecisionContainer(content: JsonObject, payloadObj: JsonObject?, allowOptions: Boolean): JsonObject? {
        val nestedContent = content["content"] as? JsonObject
        if (nestedContent != null) {
            val nestedPayload = nestedContent["payload"] as? JsonObject
            return when {
                allowOptions && hasNonEmptyOptions(nestedPayload) -> nestedPayload
                allowOptions && hasNonEmptyOptions(nestedContent) -> nestedContent
                nestedPayload != null && DecisionEvidenceJsonParser.hasAnyEvidenceKey(nestedPayload) -> nestedPayload
                DecisionEvidenceJsonParser.hasAnyEvidenceKey(nestedContent) -> nestedContent
                else -> nestedPayload ?: nestedContent
            }
        }
        return when {
            allowOptions && hasNonEmptyOptions(payloadObj) -> payloadObj
            allowOptions && hasNonEmptyOptions(content) -> content
            DecisionEvidenceJsonParser.hasAnyEvidenceKey(payloadObj) -> payloadObj
            DecisionEvidenceJsonParser.hasAnyEvidenceKey(content) -> content
            else -> payloadObj ?: content
        }
    }

    private fun JsonObject.firstCleanString(vararg keys: String): String? = keys.firstNotNullOfOrNull { key ->
        val prim = this[key] as? JsonPrimitive ?: return@firstNotNullOfOrNull null
        if (prim is JsonNull || !prim.isString) return@firstNotNullOfOrNull null
        DecisionEvidenceSanitizer.cleanText(prim.contentOrNull).takeIf(String::isNotEmpty)
    }

    private fun parseSelectOptionsLossy(container: JsonObject?): ImmutableList<GenUiSelectOption> {
        val optionsArr = (container?.get("options") as? JsonArray)?.takeIf(JsonArray::isNotEmpty)
        val itemsArr = (container?.get("items") as? JsonArray)?.takeIf(JsonArray::isNotEmpty)
        val array = optionsArr ?: itemsArr ?: return persistentListOf()
        return array.mapIndexedNotNull { idx, elem ->
            val obj = elem as? JsonObject ?: return@mapIndexedNotNull null
            val id = obj.firstCleanString("id", "optionId") ?: "opt-${idx + 1}"
            val title = obj.firstCleanString("title", "label").orEmpty()
            val subtitle = obj.firstCleanString("subtitle", "detail", "description").orEmpty()
            val claims = DecisionEvidenceJsonParser.parseOptionClaims(obj)
            GenUiSelectOption(id, title.ifBlank { id }, subtitle, claims.impact, claims.pros, claims.cons)
        }.toImmutableList()
    }

    private fun attachDecisionEvidence(
        basePayload: GenUiPayload,
        content: JsonObject,
        payloadObj: JsonObject?,
        allowOptions: Boolean,
    ): GenUiPayload {
        val container = resolveDecisionContainer(content, payloadObj, allowOptions)
        val mergedOptions: ImmutableList<GenUiSelectOption> = if (!allowOptions) {
            persistentListOf()
        } else {
            val parsedOptions = parseSelectOptionsLossy(container)
            when {
                basePayload.options.isNotEmpty() && parsedOptions.isNotEmpty() -> {
                    val baseIdCounts = basePayload.options.groupingBy { DecisionEvidenceSanitizer.cleanText(it.id) }.eachCount()
                    val queues = mutableMapOf<String, ArrayDeque<GenUiSelectOption>>()
                    parsedOptions.forEach { queues.getOrPut(it.id, ::ArrayDeque).addLast(it) }
                    basePayload.options.map { o ->
                        val cleanId = DecisionEvidenceSanitizer.cleanText(o.id)
                        val q = queues[cleanId]
                        if (q.isNullOrEmpty()) {
                            o
                        } else if ((baseIdCounts[cleanId] ?: 0) == 1 && q.size > 1) {
                            val all = q.toList().also { q.clear() }
                            o.copy(
                                impact = all.flatMap { it.impact }.toImmutableList(),
                                pros = all.flatMap { it.pros }.toImmutableList(),
                                cons = all.flatMap { it.cons }.toImmutableList(),
                            )
                        } else {
                            val matched = q.removeFirst()
                            o.copy(impact = matched.impact, pros = matched.pros, cons = matched.cons)
                        }
                    }.toImmutableList()
                }
                parsedOptions.isNotEmpty() -> parsedOptions
                else -> basePayload.options
            }
        }
        val blockClaims = DecisionEvidenceJsonParser.parseOptionClaims(container)
        val cardEvidence = DecisionEvidenceJsonParser.parseCardEvidence(container)
        return DecisionEvidenceSanitizer.normalizeStoredPayload(
            payload = basePayload.copy(
                options = mergedOptions,
                impact = blockClaims.impact,
                pros = blockClaims.pros,
                cons = blockClaims.cons,
                recommendation = cardEvidence.recommendation,
                unverified = cardEvidence.unverified,
                unverifiedOverflow = cardEvidence.unverifiedOverflow,
                groundingSkipped = cardEvidence.groundingSkipped,
                triangulation = cardEvidence.triangulation,
            ),
            allowOptions = allowOptions,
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
