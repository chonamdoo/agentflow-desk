package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.model.A2UiComposer
import com.agentflow.mobile.core.model.ComposedType
import com.agentflow.mobile.core.model.ComposedVerdict
import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.A2UiIdentity
import com.agentflow.mobile.core.model.A2UiRawJson
import com.agentflow.mobile.core.model.A2UiReadResult
import com.agentflow.mobile.core.model.A2UiSurface
import com.agentflow.mobile.core.model.A2UiSurfaceReader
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
import com.agentflow.mobile.core.model.NaraInlineReportParser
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

data class CoreGenUiBlock(
    val fenceIndex: Int,
    val result: GenUiGateResult,
    val stripFence: Boolean = true,
)

/**
 * Reads agent-drawn UI blocks from AG-UI `ACTIVITY_SNAPSHOT` events of type `genui` (any letter case),
 * supporting both legacy `{ componentType, title, payload }` and finalized A2UI v1.0 surfaces,
 * and runs each through the policy gate. Nothing is rendered unless the host sends such activities.
 */
object GenUiActivityMapper {
    const val ACTIVITY_TYPE = "genui"
    private const val MESSAGE_ID_PREFIX = "genui:"
    private const val UNSUPPORTED_KIND = "unsupported"
    private const val FALLBACK_KIND = "fallback"
    private val surfaceKeys = setOf("a2ui", "components", "messages")
    private val json = Json { ignoreUnknownKeys = true; isLenient = true }

    fun evaluate(botDisplayName: String, activities: Collection<AgUiActivity>): List<GenUiGateResult> =
        activities
            .filter { A2UiRawJson.isGenUiActivity(it.activityType) }
            .sortedBy { it.updatedAt }
            .mapNotNull { activity ->
                if (activity.rejection == null && A2UiRawJson.acceptsBlock(activity.content)) {
                    toRequest(botDisplayName, activity)
                } else {
                    val safeId = activity.rejection?.lastValidBlockId
                        ?: exactId(activity.content["blockId"])
                        ?: exactMessageId(activity.messageId)
                        ?: rejectedId(activity.messageId)
                    malformedRequest(botDisplayName, safeId, activity.content, activity.rejectedSurface)
                }
            }
            .map(GenUiPolicyGate::evaluate)

    private fun exactId(raw: JsonElement?): String? = (A2UiIdentity.classify(raw) as? A2UiIdentity.Exact)?.value

    private fun exactMessageId(messageId: String): String? =
        (A2UiIdentity.classify(messageId.removePrefix(MESSAGE_ID_PREFIX)) as? A2UiIdentity.Exact)?.value

    private fun malformedRequest(
        botDisplayName: String,
        safeId: String,
        block: JsonObject,
        rejected: A2UiValidationResult.Rejected? = null,
    ): GenUiRequest =
        GenUiRequest(
            id = "$MESSAGE_ID_PREFIX$safeId",
            botDisplayName = botDisplayName,
            componentType = "a2ui_rejected:${rejected?.code ?: "malformed_json"}",
            title = "",
            payload = GenUiPayload(fallbackText = rejected?.fallbackText ?: "유효하지 않은 A2UI 블록입니다."),
            blockId = safeId,
            conversationId = block.text("conversationId")?.trim()?.takeIf { it.isNotEmpty() },
        )

    fun boundBlockId(messageId: String, activity: AgUiActivity?): String? =
        activity?.rejection?.lastValidBlockId
            ?: A2UiRawJson.submissionId(messageId, activity?.content ?: JsonObject(emptyMap()))

    fun cardKey(card: GenUiGateResult): String = when (card) {
        is GenUiGateResult.Allowed -> card.blockId
        is GenUiGateResult.DegradedToProse -> card.id.removePrefix(MESSAGE_ID_PREFIX)
    }

    fun evaluateStoredBlocks(botDisplayName: String, rawBlocks: List<JsonObject>): List<GenUiGateResult> =
        rawBlocks.mapIndexedNotNull { index, block ->
            if (!A2UiRawJson.acceptsBlock(block)) {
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
            val key = cardKey(result)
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

    fun withoutClosedCards(stored: List<GenUiGateResult>, shown: List<GenUiGateResult>): List<GenUiGateResult> {
        val closedIds = shown.filterIsInstance<GenUiGateResult.DegradedToProse>().mapTo(mutableSetOf()) { it.id.removePrefix(MESSAGE_ID_PREFIX) }
        return stored.filterNot { it is GenUiGateResult.Allowed && it.blockId in closedIds }
    }

    fun evaluateCoreBlocks(botDisplayName: String, itemId: String, item: JsonObject, updatedAt: Long): List<CoreGenUiBlock> =
        (item["genuiBlocks"] as? JsonArray).orEmpty().mapNotNull { entry ->
            val entryObj = entry as? JsonObject ?: return@mapNotNull null
            val fenceIndex = (entryObj["fenceIndex"] as? JsonPrimitive)?.contentOrNull?.toIntOrNull() ?: return@mapNotNull null
            val block = entryObj["block"] as? JsonObject
            val flatA2ui = entryObj["a2ui"] as? JsonObject
            val isUsable = !A2UiRawJson.isRejected(entryObj) &&
                A2UiRawJson.acceptsSessionEntry(entryObj) &&
                A2UiRawJson.hasValidBotId(entryObj) &&
                (block == null || A2UiRawJson.acceptsBlock(block))
            if (!isUsable) {
                val safeId = exactId(entryObj["blockId"]) ?: rejectedId("$itemId:$fenceIndex")
                val rejected = malformedRequest(botDisplayName, safeId, entryObj)
                return@mapNotNull CoreGenUiBlock(fenceIndex, GenUiPolicyGate.evaluate(rejected))
            }
            if (block == null) {
                if (flatA2ui == null) return@mapNotNull null
                val entryId = A2UiIdentity.classify(entryObj["blockId"])
                val blockId = when (entryId) {
                    A2UiIdentity.Absent, A2UiIdentity.Null -> "$itemId:$fenceIndex"
                    is A2UiIdentity.Exact -> entryId.value
                    else -> {
                        val safeId = rejectedId("$itemId:$fenceIndex:${entryObj.text("blockId").orEmpty()}")
                        val rejected = rejectedStoredRequest(botDisplayName, safeId, flatA2ui)
                        return@mapNotNull CoreGenUiBlock(fenceIndex, GenUiPolicyGate.evaluate(rejected))
                    }
                }
                val content = JsonObject(
                    buildMap {
                        put("blockId", JsonPrimitive(blockId))
                        put("a2ui", flatA2ui)
                        entryObj["status"]?.let { put("status", it) }
                        entryObj["conversationId"]?.let { put("conversationId", it) }
                        entryObj["approvalId"]?.let { put("approvalId", it) }
                        entryObj["botId"]?.let { put("botId", it) }
                    },
                )
                val activity = AgUiActivity("$MESSAGE_ID_PREFIX$blockId", ACTIVITY_TYPE, content, updatedAt)
                val request = toRequest(botDisplayName, activity, isPastSession = true) ?: return@mapNotNull null
                return@mapNotNull CoreGenUiBlock(fenceIndex, GenUiPolicyGate.evaluate(request))
            }
            val innerId = A2UiIdentity.classify(block["blockId"])
            val hasValidInnerId = innerId == A2UiIdentity.Absent || innerId is A2UiIdentity.Exact
            val entryId = A2UiIdentity.classify(entryObj["blockId"])
            val blockId = when {
                hasValidInnerId && entryId == A2UiIdentity.Absent -> "$itemId:$fenceIndex"
                hasValidInnerId && entryId is A2UiIdentity.Exact -> entryId.value
                else -> {
                    val safeId = rejectedId("$itemId:$fenceIndex:${entryObj.text("blockId").orEmpty()}")
                    val rejected = rejectedStoredRequest(botDisplayName, safeId, block)
                    return@mapNotNull CoreGenUiBlock(fenceIndex, GenUiPolicyGate.evaluate(rejected))
                }
            }
            val presentation = entryObj.text("presentation")?.trim()?.takeIf { it.isNotEmpty() }
            if (NaraInlineReportParser.isReportPresentation(presentation)) {
                val fallback = NaraInlineReportParser.parseFallbackTable(block)
                val parsedReport = NaraInlineReportParser.parseReport(entryObj)
                val fallbackText = buildList {
                    if (fallback.title.isNotBlank()) add(fallback.title)
                    if (fallback.columns.isNotEmpty()) add(fallback.columns.joinToString(" | "))
                    fallback.rows.forEach { row -> add(row.joinToString(" | ")) }
                }.joinToString("\n")
                val reportRequest = GenUiRequest(
                    id = "$MESSAGE_ID_PREFIX$blockId",
                    botDisplayName = botDisplayName,
                    componentType = block.text("kind")?.trim()?.ifEmpty { "table" } ?: "table",
                    title = fallback.title,
                    payload = GenUiPayload(
                        tableHeaders = fallback.columns,
                        tableRows = fallback.rows,
                        fallbackText = fallbackText,
                    ),
                    blockId = blockId,
                    presentation = presentation,
                    inlineReport = parsedReport,
                )
                return@mapNotNull CoreGenUiBlock(
                    fenceIndex = fenceIndex,
                    result = GenUiPolicyGate.evaluate(reportRequest),
                    stripFence = false,
                )
            }
            val stored = storedContent(block)
            val settled = if (isFlatForm(stored, blockId)) withAgreedFields(stored) else stored
            if (settled == null) {
                val rejected = rejectedFormRequest(botDisplayName, blockId, stored)
                return@mapNotNull CoreGenUiBlock(fenceIndex, GenUiPolicyGate.evaluate(rejected))
            }
            val content = JsonObject(settled + ("blockId" to JsonPrimitive(blockId)))
            val activity = AgUiActivity("$MESSAGE_ID_PREFIX$blockId", ACTIVITY_TYPE, content, updatedAt)
            val request = toRequest(botDisplayName, activity, isPastSession = true) ?: return@mapNotNull null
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

    private fun isFlatForm(block: JsonObject, blockId: String): Boolean {
        val kind = (block.scalar("componentType") ?: block.scalar("kind")) ?: return false
        return GenUiAllowedKind.fromWire(kind) == GenUiAllowedKind.FORM && A2UiSurfaceReader.check(block, blockId) == null
    }

    private fun withAgreedFields(block: JsonObject): JsonObject? {
        val nested = block["content"] as? JsonObject
        val nestedPayload = nested?.get("payload") as? JsonObject
        val payload = block["payload"] as? JsonObject
        val declared = listOfNotNull(block, payload, nested, nestedPayload)
            .mapNotNull { it["fields"] }
            .filterNot { it is JsonNull || (it is JsonArray && it.isEmpty()) }
            .distinct()
        if (declared.isEmpty()) return block
        val fields = declared.singleOrNull() as? JsonArray ?: return null
        if (!fields.all { it is JsonObject && it.text("id") != null && it.text("label") != null }) return null
        val entry = "fields" to fields
        return when {
            nested != null && nestedPayload != null -> {
                val filled = JsonObject(nested + ("payload" to JsonObject(nestedPayload + entry)))
                JsonObject(block + ("content" to filled))
            }
            payload != null -> JsonObject(block + ("payload" to JsonObject(payload + entry)))
            nested != null -> JsonObject(block + ("content" to JsonObject(nested + entry)))
            else -> JsonObject(block + entry)
        }
    }

    private fun rejectedFormRequest(botDisplayName: String, blockId: String, block: JsonObject): GenUiRequest =
        GenUiRequest(
            id = "$MESSAGE_ID_PREFIX$blockId",
            botDisplayName = botDisplayName,
            componentType = "a2ui_rejected:invalid_form_fields",
            title = block.scalar("title").orEmpty(),
            payload = GenUiPayload(
                fallbackText = listOfNotNull(block.text("fallback"), block.text("title")).firstOrNull { it.isNotBlank() }
                    ?: "유효하지 않은 A2UI 블록입니다.",
            ),
            blockId = blockId,
            status = block.scalar("status")?.lowercase() ?: GenUiStatus.OPEN,
            conversationId = block.scalar("conversationId")?.trim()?.takeIf { it.isNotEmpty() },
            approvalId = block.scalar("approvalId")?.trim()?.takeIf { it.isNotEmpty() },
        )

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

    private fun toRequest(botDisplayName: String, activity: AgUiActivity, isPastSession: Boolean = false): GenUiRequest? {
        val content: JsonObject = activity.content
        val rawBlockId = content.scalar("blockId") ?: activity.messageId.removePrefix(MESSAGE_ID_PREFIX)
        val status = content.scalar("status")?.lowercase() ?: GenUiStatus.OPEN
        val conversationId = content.scalar("conversationId")?.trim()?.takeIf { it.isNotEmpty() }
        val approvalId = content.scalar("approvalId")?.trim()?.takeIf { it.isNotEmpty() }
        val rawComponentType = ((content["componentType"] ?: content["kind"]) as? JsonPrimitive)?.contentOrNull
            ?.let { if (A2UiIdentity.fits(it)) it else UNSUPPORTED_KIND }

        val submissionId = exactSubmissionId(content, activity.messageId)
        val safeId = submissionId ?: exactMessageId(activity.messageId) ?: rejectedId(rawBlockId)
        val header = GenUiRequest(
            id = "$MESSAGE_ID_PREFIX$safeId",
            botDisplayName = botDisplayName,
            componentType = FALLBACK_KIND,
            title = "",
            blockId = safeId,
            status = status,
            conversationId = conversationId,
            approvalId = approvalId,
        )
        if (rawComponentType == FALLBACK_KIND && content.text("rejectionCode") != null) {
            val text = content.text("text").orEmpty().trim()
            return header.copy(payload = GenUiPayload(fallbackText = text.ifEmpty { A2UiComposer.REFUSAL_MESSAGE }))
        }
        if (rawComponentType == null) {
            composedRequest(header, content, submissionId, isPastSession)?.let { return it }
        }
        val surface = A2UiSurfaceReader.check(content, submissionId, session = isPastSession)
        if (surface != null) {
            val isFinished = GenUiStatus.rank(status) >= GenUiStatus.rank(GenUiStatus.SUBMITTED)
            val surfaceStatus = if (isPastSession && surface.replayed && !isFinished) GenUiStatus.SUBMITTED else status
            when (val validated = surface.result) {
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
                        id = "$MESSAGE_ID_PREFIX$safeId",
                        botDisplayName = botDisplayName,
                        componentType = validated.kind.wireType,
                        title = validated.title,
                        payload = enrichedPayload,
                        blockId = safeId,
                        status = surfaceStatus,
                        submitLabel = validated.submitLabel,
                        conversationId = conversationId,
                        approvalId = approvalId,
                    )
                }
            }
        }

        val componentType = rawComponentType ?: return null
        if (submissionId == null || content["blockId"] is JsonNull) {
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
            id = "$MESSAGE_ID_PREFIX$submissionId",
            botDisplayName = botDisplayName,
            componentType = componentType,
            title = title,
            payload = payload,
            blockId = submissionId,
            status = status,
            submitLabel = content.scalar("submitLabel")?.takeIf { it.isNotBlank() },
            conversationId = conversationId,
            approvalId = approvalId,
        )
    }

    private fun isCatalogSurface(content: JsonObject): Boolean {
        val nested = content["content"] as? JsonObject
        val candidates = listOfNotNull(
            content,
            content["a2ui"] as? JsonObject,
            nested,
            nested?.get("a2ui") as? JsonObject,
        )
        return candidates.any { candidate ->
            (candidate.text("catalogId") == A2UiComposer.CATALOG_ID && candidate["components"] is JsonArray) ||
                (candidate["messages"] as? JsonArray).orEmpty().any {
                    ((it as? JsonObject)?.get("createSurface") as? JsonObject)?.text("catalogId") == A2UiComposer.CATALOG_ID
                }
        }
    }

    private fun composedRequest(
        header: GenUiRequest,
        content: JsonObject,
        submissionId: String?,
        isPastSession: Boolean,
    ): GenUiRequest? {
        if (!isCatalogSurface(content) || submissionId == null) return null
        val refused = header.copy(payload = GenUiPayload(fallbackText = A2UiComposer.REFUSAL_MESSAGE))
        val unlinked = A2UiSurfaceReader.unlinked(content, submissionId) ?: return null
        if (A2UiComposer.compose(unlinked) == ComposedVerdict.Refused) return refused
        val ready = A2UiSurfaceReader.read(content, submissionId) as? A2UiReadResult.Ready ?: return null
        val sessionInput = A2UiSurfaceReader.check(content, submissionId, session = isPastSession)?.result
        val composed = A2UiComposer.compose(ready.surface)
        val isSessionInput = sessionInput is A2UiValidationResult.Valid && sessionInput.payload.sessionInput
        val picksSeveral = composed is ComposedVerdict.Rendered && composed.card.inputs.any { it.multiple }
        if (isSessionInput && !picksSeveral) return null
        val verdict = if (isSessionInput) A2UiComposer.compose(withRequiredPicker(ready.surface)) else composed
        return when (verdict) {
            is ComposedVerdict.Rendered -> header.copy(
                componentType = GenUiAllowedKind.COMPOSED.wireType,
                payload = GenUiPayload(composed = verdict.card),
                status = if (isPastSession && ready.replayed && GenUiStatus.rank(header.status) < GenUiStatus.rank(GenUiStatus.SUBMITTED)) {
                    GenUiStatus.SUBMITTED
                } else {
                    header.status
                },
            )
            is ComposedVerdict.TextOnly -> header.copy(payload = GenUiPayload(fallbackText = verdict.text))
            ComposedVerdict.Refused -> refused
        }
    }

    private fun withRequiredPicker(surface: A2UiSurface): A2UiSurface = surface.copy(
        components = surface.components.map { node ->
            if (node.component == ComposedType.CHOICE.component) node.copy(props = node.props + ("required" to true)) else node
        },
    )

    private fun JsonObject.scalar(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull

    private fun JsonObject.text(key: String): String? = (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content

    private fun exactSubmissionId(content: JsonObject, messageId: String): String? {
        val declared = if (content["blockId"] is JsonNull) JsonObject(content - "blockId") else content
        return A2UiRawJson.submissionId(messageId, declared)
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
            val subtitle = obj.firstCleanString("subtitle", "detail", "description").orEmpty()
            val recommended = (obj["recommended"] as? JsonPrimitive)?.contentOrNull == "true"
            val claims = DecisionEvidenceJsonParser.parseOptionClaims(obj)
            GenUiSelectOption(id, title.ifBlank { id }, subtitle, claims.impact, claims.pros, claims.cons, recommended = recommended)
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
