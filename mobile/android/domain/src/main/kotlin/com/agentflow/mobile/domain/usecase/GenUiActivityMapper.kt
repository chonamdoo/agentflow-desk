package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.A2UiRawJson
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
import kotlinx.serialization.json.contentOrNull

data class CoreGenUiBlock(val fenceIndex: Int, val result: GenUiGateResult)

/**
 * Reads agent-drawn UI blocks from AG-UI `ACTIVITY_SNAPSHOT` events of type `genui` (any letter case),
 * supporting both legacy `{ componentType, title, payload }` and finalized A2UI v1.0 surfaces,
 * and runs each through the policy gate. Nothing is rendered unless the host sends such activities.
 */
object GenUiActivityMapper {
    const val ACTIVITY_TYPE = "genui"
    private const val MESSAGE_ID_PREFIX = "genui:"
    private const val UNSUPPORTED_KIND = "unsupported"
    private val surfaceKeys = setOf("a2ui", "components", "messages")
    private val json = Json { ignoreUnknownKeys = true; isLenient = true }

    fun evaluate(botDisplayName: String, activities: Collection<AgUiActivity>): List<GenUiGateResult> =
        activities
            .filter { it.activityType.equals(ACTIVITY_TYPE, ignoreCase = true) }
            .sortedBy { it.updatedAt }
            .mapNotNull { activity ->
                if (isUsable(activity.content)) {
                    toRequest(botDisplayName, activity)
                } else {
                    val safeId = exactId(activity.content["blockId"]) ?: exactMessageId(activity.messageId) ?: rejectedId(activity.messageId)
                    malformedRequest(botDisplayName, safeId, activity.content)
                }
            }
            .map(GenUiPolicyGate::evaluate)

    private fun isUsable(content: JsonObject): Boolean = !A2UiRawJson.isRejected(content) && A2UiRawJson.accepts(content)

    private fun exactId(raw: JsonElement?): String? = (A2UiIdentity.classify(raw) as? A2UiIdentity.Exact)?.value

    private fun exactMessageId(messageId: String): String? =
        (A2UiIdentity.classify(messageId.removePrefix(MESSAGE_ID_PREFIX)) as? A2UiIdentity.Exact)?.value

    private fun malformedRequest(botDisplayName: String, safeId: String, block: JsonObject): GenUiRequest =
        GenUiRequest(
            id = "$MESSAGE_ID_PREFIX$safeId",
            botDisplayName = botDisplayName,
            componentType = "a2ui_rejected:malformed_json",
            title = "",
            payload = GenUiPayload(fallbackText = "유효하지 않은 A2UI 블록입니다."),
            blockId = safeId,
            conversationId = block.text("conversationId")?.trim()?.takeIf { it.isNotEmpty() },
        )

    fun evaluateStoredBlocks(botDisplayName: String, rawBlocks: List<JsonObject>): List<GenUiGateResult> =
        rawBlocks.mapIndexedNotNull { index, block ->
            if (!isUsable(block)) {
                val safeId = exactId(block["blockId"]) ?: rejectedId("stored:$index")
                return@mapIndexedNotNull malformedRequest(botDisplayName, safeId, block)
            }
            val rawId = block.scalar("blockId")?.takeIf { A2UiIdentity.fits(it) && it.isNotBlank() }
                ?: return@mapIndexedNotNull null
            val identity = A2UiIdentity.classify(block["blockId"])
            if (identity is A2UiIdentity.Exact) {
                val content = storedContent(block)
                toRequest(botDisplayName, AgUiActivity("$MESSAGE_ID_PREFIX${identity.value}", ACTIVITY_TYPE, content, index.toLong()))
            } else {
                rejectedStoredRequest(botDisplayName, rejectedId(rawId), block)
            }
        }.map(GenUiPolicyGate::evaluate)

    private fun rejectedStoredRequest(botDisplayName: String, safeId: String, block: JsonObject): GenUiRequest =
        GenUiRequest(
            id = "$MESSAGE_ID_PREFIX$safeId",
            botDisplayName = botDisplayName,
            componentType = "a2ui_rejected:invalid_block_id",
            title = block.scalar("title").orEmpty(),
            payload = GenUiPayload(fallbackText = block.text("fallback") ?: "유효하지 않은 A2UI 블록입니다."),
            blockId = safeId,
            status = block.scalar("status")?.lowercase() ?: GenUiStatus.OPEN,
            conversationId = block.scalar("conversationId")?.trim()?.takeIf { it.isNotEmpty() },
            approvalId = block.scalar("approvalId")?.trim()?.takeIf { it.isNotEmpty() },
        )

    fun mergeMonotonic(
        existing: List<GenUiGateResult>,
        incoming: List<GenUiGateResult>,
        activeConversationId: String?,
    ): List<GenUiGateResult> {
        val normalizedConv = activeConversationId?.trim()?.takeIf { it.isNotEmpty() }
        val byKey = LinkedHashMap<String, GenUiGateResult>()

        fun accept(result: GenUiGateResult) {
            val blockConv = when (result) {
                is GenUiGateResult.Allowed -> result.conversationId
                is GenUiGateResult.DegradedToProse -> result.conversationId
            }?.trim()?.takeIf { it.isNotEmpty() }
            if (normalizedConv != null && blockConv != null && blockConv != normalizedConv) {
                return
            }
            val key = when (result) {
                is GenUiGateResult.Allowed -> result.blockId
                is GenUiGateResult.DegradedToProse -> result.id.removePrefix(MESSAGE_ID_PREFIX)
            }
            val prev = byKey[key]
            when {
                prev is GenUiGateResult.Allowed && result is GenUiGateResult.Allowed -> {
                    val prevRank = GenUiStatus.rank(prev.status)
                    val nextRank = GenUiStatus.rank(result.status)
                    byKey[key] = if (prevRank > nextRank) {
                        prev.copy(
                            approvalId = prev.approvalId ?: result.approvalId,
                            conversationId = prev.conversationId ?: result.conversationId,
                        )
                    } else {
                        result.copy(
                            approvalId = result.approvalId ?: prev.approvalId,
                            conversationId = result.conversationId ?: prev.conversationId,
                        )
                    }
                }
                prev is GenUiGateResult.Allowed &&
                    GenUiStatus.rank(prev.status) >= GenUiStatus.rank(GenUiStatus.SUBMITTED) &&
                    result is GenUiGateResult.DegradedToProse -> {
                    byKey[key] = prev
                }
                else -> {
                    byKey[key] = result
                }
            }
        }

        existing.forEach(::accept)
        incoming.forEach(::accept)
        return byKey.values.toList()
    }

    fun evaluateCoreBlocks(botDisplayName: String, itemId: String, item: JsonObject, updatedAt: Long): List<CoreGenUiBlock> =
        (item["genuiBlocks"] as? JsonArray).orEmpty().mapNotNull { entry ->
            val entryObj = entry as? JsonObject ?: return@mapNotNull null
            val fenceIndex = (entryObj["fenceIndex"] as? JsonPrimitive)?.contentOrNull?.toIntOrNull() ?: return@mapNotNull null
            if (!isUsable(entryObj)) {
                val safeId = exactId(entryObj["blockId"]) ?: rejectedId("$itemId:$fenceIndex")
                val rejected = malformedRequest(botDisplayName, safeId, entryObj)
                return@mapNotNull CoreGenUiBlock(fenceIndex, GenUiPolicyGate.evaluate(rejected))
            }
            val block = entryObj["block"] as? JsonObject ?: return@mapNotNull null
            val blockId = when (val identity = A2UiIdentity.classify(entryObj["blockId"])) {
                A2UiIdentity.Absent, A2UiIdentity.Null -> "$itemId:$fenceIndex"
                is A2UiIdentity.Exact -> identity.value
                A2UiIdentity.Blank, A2UiIdentity.Malformed -> {
                    val safeId = rejectedId("$itemId:$fenceIndex:${entryObj.text("blockId").orEmpty()}")
                    val rejected = rejectedStoredRequest(botDisplayName, safeId, block)
                    return@mapNotNull CoreGenUiBlock(fenceIndex, GenUiPolicyGate.evaluate(rejected))
                }
            }
            val content = JsonObject(storedContent(block) + ("blockId" to JsonPrimitive(blockId)))
            val request = toRequest(botDisplayName, AgUiActivity("$MESSAGE_ID_PREFIX$blockId", ACTIVITY_TYPE, content, updatedAt))
                ?: return@mapNotNull null
            CoreGenUiBlock(fenceIndex, GenUiPolicyGate.evaluate(request))
        }

    private fun storedContent(block: JsonObject): JsonObject =
        if (isStoredChoice(block)) JsonObject(withoutSurface(block)) else block

    private fun isStoredChoice(block: JsonObject): Boolean {
        val kind = A2UiIdentity.classify(block["kind"]) as? A2UiIdentity.Exact ?: return false
        if (!kind.value.equals("choice_list", ignoreCase = true)) return false
        val nested = block["content"] as? JsonObject
        val containers = listOfNotNull(nested?.get("payload") as? JsonObject, nested, block["payload"] as? JsonObject, block)
        return containers.any { it["options"] is JsonArray || it["items"] is JsonArray }
    }

    private fun rejectedId(raw: String): String {
        val digest = raw.encodeToByteArray().fold(0xCBF29CE484222325uL) { hash, byte ->
            (hash xor byte.toUByte().toULong()) * 0x100000001B3uL
        }
        return "rejected-" + digest.toString(16)
    }

    internal fun withoutSurface(block: JsonObject): Map<String, JsonElement> {
        val removedKeys = surfaceKeys + A2UiSurfaceReader.operationNames
        val outer = block.filterKeys { it !in removedKeys }
        return when (val nested = block["content"]) {
            is JsonArray -> outer.filterKeys { it != "content" }
            is JsonObject -> outer + ("content" to JsonObject(nested.filterKeys { it !in removedKeys }))
            else -> outer
        }
    }

    private fun toRequest(botDisplayName: String, activity: AgUiActivity): GenUiRequest? {
        val content: JsonObject = activity.content
        val messageBlockId = activity.messageId.removePrefix(MESSAGE_ID_PREFIX)
        val declaredBlockId = content.scalar("blockId")
        val rawBlockId = declaredBlockId ?: messageBlockId
        val visibleBlockId = rawBlockId.ifBlank { messageBlockId }
        val hasBoundedId = A2UiIdentity.fits(rawBlockId) && A2UiIdentity.fits(visibleBlockId)
        val blockId = if (hasBoundedId) visibleBlockId else rejectedId(rawBlockId)
        val status = content.scalar("status")?.lowercase() ?: GenUiStatus.OPEN
        val conversationId = content.scalar("conversationId")?.trim()?.takeIf { it.isNotEmpty() }
        val approvalId = content.scalar("approvalId")?.trim()?.takeIf { it.isNotEmpty() }
        val rawComponentType = ((content["componentType"] ?: content["kind"]) as? JsonPrimitive)?.contentOrNull
            ?.let { if (hasBoundedId && A2UiIdentity.fits(it)) it else UNSUPPORTED_KIND }

        val submissionId = exactSubmissionId(content, activity.messageId)
        val safeId = submissionId ?: exactMessageId(activity.messageId) ?: rejectedId(rawBlockId)
        val read = A2UiSurfaceReader.read(content, safeId)
        if (read != A2UiReadResult.Absent) {
            val ready = (read as? A2UiReadResult.Ready)?.takeIf { submissionId != null }
            val checked = validateSurface(ready?.surface)
            val labeled = if (checked is A2UiValidationResult.Valid && ready?.replayed == false) {
                A2UiSurfaceValidator.relabel(checked, content.text("title"), content.text("submitLabel"))
            } else {
                checked
            }
            when (val validated = labeled) {
                is A2UiValidationResult.Rejected -> {
                    return GenUiRequest(
                        id = "$MESSAGE_ID_PREFIX$safeId",
                        botDisplayName = botDisplayName,
                        componentType = "a2ui_rejected:${validated.code}",
                        title = content.scalar("title").orEmpty(),
                        payload = GenUiPayload(fallbackText = validated.fallbackText),
                        blockId = safeId,
                        status = status,
                        conversationId = conversationId,
                        approvalId = approvalId,
                    )
                }
                is A2UiValidationResult.Valid -> {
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
                        title = validated.title,
                        payload = enrichedPayload,
                        blockId = safeId,
                        status = status,
                        submitLabel = validated.submitLabel,
                        conversationId = conversationId,
                        approvalId = approvalId,
                    )
                }
            }
        }

        val componentType = rawComponentType ?: return null
        val declaredId = A2UiIdentity.classify(content["blockId"])
        if (declaredId == A2UiIdentity.Malformed || declaredId == A2UiIdentity.Blank) {
            return rejectedStoredRequest(botDisplayName, safeId, content)
        }
        val title = content.scalar("title").orEmpty()
        val nestedContent = content["content"] as? JsonObject
        val payloadObj = content["payload"] as? JsonObject
        val basePayloadObj = (nestedContent?.get("payload") as? JsonObject) ?: payloadObj ?: nestedContent ?: content
        val basePayload = decodeBasePayload(basePayloadObj)
        val allowOptions = GenUiAllowedKind.fromWire(componentType) == GenUiAllowedKind.SELECT_LIST
        val payload = attachDecisionEvidence(
            basePayload = basePayload,
            content = content,
            payloadObj = payloadObj,
            allowOptions = allowOptions,
        )
        return GenUiRequest(
            id = if (hasBoundedId) activity.messageId else "$MESSAGE_ID_PREFIX$blockId",
            botDisplayName = botDisplayName,
            componentType = componentType,
            title = title,
            payload = payload,
            blockId = blockId,
            status = status,
            submitLabel = content.scalar("submitLabel")?.takeIf { it.isNotBlank() },
            conversationId = conversationId,
            approvalId = approvalId,
        )
    }

    private fun JsonObject.scalar(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull

    private fun JsonObject.text(key: String): String? = (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content

    private fun exactSubmissionId(content: JsonObject, messageId: String): String? {
        val declared = A2UiIdentity.classify(content["blockId"])
        val identity = if (declared == A2UiIdentity.Absent || declared == A2UiIdentity.Null) {
            A2UiIdentity.classify(messageId.removePrefix(MESSAGE_ID_PREFIX))
        } else {
            declared
        }
        return (identity as? A2UiIdentity.Exact)?.value
    }

    private fun validateSurface(surface: A2UiSurface?): A2UiValidationResult {
        val invalid = A2UiValidationResult.Rejected("invalid_surface", "Unreadable A2UI surface", "유효하지 않은 A2UI 블록입니다.")
        val validated = surface?.let(A2UiSurfaceValidator::validate) ?: return invalid
        val declared = surface.kindHint
        val agrees = validated !is A2UiValidationResult.Valid || declared == null ||
            GenUiAllowedKind.fromWire(declared) == validated.kind
        return if (agrees) validated else invalid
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
        return array.mapNotNull { elem ->
            val obj = elem as? JsonObject ?: return@mapNotNull null
            val idPrim = obj["id"] as? JsonPrimitive
            val id = DecisionEvidenceSanitizer.cleanId(idPrim?.takeIf { it.isString }?.contentOrNull).takeIf(String::isNotEmpty) ?: return@mapNotNull null
            val title = obj.firstCleanString("title", "label").orEmpty()
            val subtitle = obj.firstCleanString("subtitle", "detail").orEmpty()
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
                    val baseIdCounts = basePayload.options.groupingBy { DecisionEvidenceSanitizer.cleanId(it.id) }.eachCount()
                    val queues = mutableMapOf<String, ArrayDeque<GenUiSelectOption>>()
                    parsedOptions.forEach { queues.getOrPut(it.id, ::ArrayDeque).addLast(it) }
                    basePayload.options.map { o ->
                        val cleanId = DecisionEvidenceSanitizer.cleanId(o.id)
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
}
