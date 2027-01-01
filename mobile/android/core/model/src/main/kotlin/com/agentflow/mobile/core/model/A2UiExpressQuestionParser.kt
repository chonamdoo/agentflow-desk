package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull

enum class NaraQuestionVia {
    RESPOND,
    MESSAGES,
}

@Immutable
data class NaraQuestionOption(
    val id: String,
    val label: String,
    val description: String? = null,
    val recommended: Boolean = false,
)

@Immutable
data class NaraQuestionItem(
    val id: String,
    val prompt: String,
    val options: ImmutableList<NaraQuestionOption> = persistentListOf(),
    val multiSelect: Boolean = false,
    val allowFreeText: Boolean = true,
    val initialSelectedIds: ImmutableList<String> = persistentListOf(),
)

@Immutable
data class A2UiExpressBlockKey(
    val messageId: String,
    val blockId: String,
) {
    fun toStorageKey(): String = "a2ui:${messageId.length}:$messageId:${blockId.length}:$blockId"
}

@Immutable
data class NaraQuestionSource(
    val key: String,
    val via: NaraQuestionVia,
    val title: String? = null,
    val questions: ImmutableList<NaraQuestionItem>,
    val requestId: String? = null,
    val blockId: String? = null,
    val expressKey: A2UiExpressBlockKey? = null,
)

object A2UiExpressQuestionParser {
    private const val MULTIPLE_SELECTION = "multipleSelection"
    private const val CHOICE_SUBMIT_ACTION = "choice.submit"
    private const val SUPPORTED_VERSION = "1.0"

    fun parseFlatJson(
        flatA2Ui: JsonObject,
        sourceKey: String = "express",
        blockId: String? = null,
    ): NaraQuestionSource? {
        if (flatA2Ui.containsKey("createSurface") || flatA2Ui.containsKey("messages")) return null
        val version = (flatA2Ui["version"] as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull
        if (version != null && version != SUPPORTED_VERSION) return null
        val rootId = (flatA2Ui["root"] as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull ?: return null
        val components = flatA2Ui["components"] as? JsonArray ?: return null
        val byId = LinkedHashMap<String, JsonObject>()
        for (entry in components) {
            val obj = entry as? JsonObject ?: return null
            val id = (obj["id"] as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull ?: return null
            if (byId.containsKey(id)) return null
            byId[id] = obj
        }
        val rootNode = byId[rootId] ?: return null
        if (rootNode.stringField("component") != "Card") return null
        val containerId = rootNode.stringField("child") ?: return null
        val containerNode = byId[containerId] ?: return null
        val childrenIds = (containerNode["children"] as? JsonArray)?.mapNotNull {
            (it as? JsonPrimitive)?.takeIf { p -> p.isString }?.contentOrNull
        } ?: return null
        if (childrenIds.isEmpty()) return null
        val children = childrenIds.map { byId[it] ?: return null }

        val pickers = children.filter { it.stringField("component") == "ChoicePicker" }
        val buttons = children.filter { it.stringField("component") == "Button" }
        val texts = children.filter { it.stringField("component") == "Text" }

        if (pickers.isEmpty() || buttons.size != 1) return null
        if (children.last() !== buttons.first()) return null
        if (texts.size > 1) return null
        if (texts.isNotEmpty() && children.first() !== texts.first()) return null
        if (pickers.size + buttons.size + texts.size != children.size) return null

        val actionName = ((buttons.first()["action"] as? JsonObject)
            ?.get("event") as? JsonObject)
            ?.stringField("name")
        if (actionName != CHOICE_SUBMIT_ACTION) return null

        val dataModel = flatA2Ui["dataModel"] as? JsonObject
        val title = texts.firstOrNull()?.stringField("text")?.trim()?.takeIf { it.isNotEmpty() }

        val items = pickers.map { picker ->
            val id = picker.stringField("id") ?: return null
            val prompt = picker.stringField("label")?.trim()?.takeIf { it.isNotEmpty() } ?: id
            val rawValuePath = (picker["value"] as? JsonObject)?.stringField("@path")
            val modelKey = rawValuePath?.removePrefix("/")?.takeIf { it.isNotEmpty() }
            val modelVal = modelKey?.let { dataModel?.get(it) }
            val variant = picker.stringField("variant")
            val multiSelect = modelVal is JsonArray || variant == MULTIPLE_SELECTION
            val initialValues = when (modelVal) {
                is JsonArray -> modelVal.mapNotNull { (it as? JsonPrimitive)?.takeIf { p -> p.isString }?.contentOrNull?.takeIf(String::isNotBlank) }
                is JsonPrimitive -> modelVal.takeIf { it.isString }?.contentOrNull?.takeIf(String::isNotBlank)?.let(::listOf).orEmpty()
                else -> emptyList()
            }
            val optionsArray = picker["options"] as? JsonArray ?: return null
            val options = optionsArray.map { rawOption ->
                val obj = rawOption as? JsonObject ?: return null
                val optId = obj.stringField("id") ?: obj.stringField("value") ?: return null
                val rawLabel = obj.stringField("label")?.trim()?.takeIf { it.isNotEmpty() } ?: optId
                val parsed = parseQuestionRecommendedLabel(rawLabel)
                val recommended = (obj["recommended"] as? JsonPrimitive)?.booleanOrNull == true || parsed.recommended
                val description = obj.stringField("description")?.trim()?.takeIf { it.isNotEmpty() }
                NaraQuestionOption(
                    id = optId,
                    label = parsed.displayText,
                    description = description,
                    recommended = recommended,
                )
            }
            if (options.isEmpty()) return null
            NaraQuestionItem(
                id = id,
                prompt = prompt,
                options = options.toImmutableList(),
                multiSelect = multiSelect,
                allowFreeText = true,
                initialSelectedIds = initialValues.toImmutableList(),
            )
        }

        return NaraQuestionSource(
            key = sourceKey,
            via = NaraQuestionVia.MESSAGES,
            title = title,
            questions = items.toImmutableList(),
            blockId = blockId,
        )
    }

    fun fromComposedCard(
        card: ComposedCard,
        sourceKey: String,
        blockId: String? = null,
    ): NaraQuestionSource? {
        val children = card.blocks
        if (children.isEmpty()) return null

        val pickers = children.filter { it.type == ComposedType.CHOICE }
        val buttons = children.filter { it.type == ComposedType.BUTTON }
        val texts = children.filter { it.type == ComposedType.TEXT }

        if (pickers.isEmpty() || buttons.size != 1) return null
        if (children.last() !== buttons.first()) return null
        if (texts.size > 1) return null
        if (texts.isNotEmpty() && children.first() !== texts.first()) return null
        if (pickers.size + buttons.size + texts.size != children.size) return null

        val surface = card.surface
        if (surface != null) {
            val buttonNode = surface.components.firstOrNull { it.id == buttons.first().id } ?: return null
            val eventName = ((buttonNode.props["action"] as? Map<*, *>)?.get("event") as? Map<*, *>)?.get("name") as? String
            if (eventName != CHOICE_SUBMIT_ACTION) return null
        }

        val title = texts.firstOrNull()?.text?.trim()?.takeIf { it.isNotEmpty() }
        val items = pickers.map { picker ->
            val options = picker.options.map { option ->
                val parsed = parseQuestionRecommendedLabel(option.displayName)
                NaraQuestionOption(
                    id = option.id,
                    label = parsed.displayText,
                    description = option.subtitle.trim().takeIf { it.isNotEmpty() },
                    recommended = option.recommended || parsed.recommended,
                )
            }
            if (options.isEmpty()) return null
            NaraQuestionItem(
                id = picker.key,
                prompt = picker.text.trim().ifEmpty { picker.id },
                options = options.toImmutableList(),
                multiSelect = picker.multiple,
                allowFreeText = true,
                initialSelectedIds = picker.picked().toImmutableList(),
            )
        }

        return NaraQuestionSource(
            key = sourceKey,
            via = NaraQuestionVia.MESSAGES,
            title = title,
            questions = items.toImmutableList(),
            blockId = blockId,
        )
    }

    fun fromSessionUserQuestion(userQuestion: SessionUserQuestion): NaraQuestionSource =
        NaraQuestionSource(
            key = "respond:${userQuestion.requestId}",
            via = NaraQuestionVia.RESPOND,
            title = null,
            questions = userQuestion.questions.map { q ->
                NaraQuestionItem(
                    id = q.id,
                    prompt = q.question,
                    options = q.options.map { option ->
                        val parsed = parseQuestionRecommendedLabel(option.label)
                        NaraQuestionOption(
                            id = option.id,
                            label = parsed.displayText,
                            description = option.description?.trim()?.takeIf { it.isNotEmpty() },
                            recommended = option.recommended || parsed.recommended,
                        )
                    }.toImmutableList(),
                    multiSelect = q.multiSelect,
                    allowFreeText = q.allowFreeText,
                )
            }.toImmutableList(),
            requestId = userQuestion.requestId,
        )

    fun fromGenUiAllowed(block: GenUiGateResult.Allowed, messageId: String? = null): NaraQuestionSource? {
        if (!block.isOpen) return null
        val expressKey = A2UiExpressBlockKey(
            messageId = messageId?.takeIf { it.isNotBlank() }.orEmpty(),
            blockId = if (!messageId.isNullOrBlank()) block.blockId else block.id,
        )
        val stableKey = expressKey.toStorageKey()
        val composed = block.payload.composed
        if (block.kind == GenUiAllowedKind.COMPOSED && composed != null) {
            return fromComposedCard(composed, sourceKey = stableKey, blockId = block.blockId)
                ?.copy(expressKey = expressKey)
        }
        if (block.kind == GenUiAllowedKind.SELECT_LIST && block.payload.sessionInput && block.payload.options.isNotEmpty()) {
            val options = block.payload.options.map { option ->
                val parsed = parseQuestionRecommendedLabel(option.displayName)
                NaraQuestionOption(
                    id = option.id,
                    label = parsed.displayText,
                    description = option.subtitle.trim().takeIf { it.isNotEmpty() },
                    recommended = option.recommended || parsed.recommended,
                )
            }
            return NaraQuestionSource(
                key = stableKey,
                via = NaraQuestionVia.MESSAGES,
                title = null,
                questions = persistentListOf(
                    NaraQuestionItem(
                        id = block.blockId,
                        prompt = block.title.trim().ifEmpty { "질문" },
                        options = options.toImmutableList(),
                        multiSelect = false,
                        allowFreeText = true,
                    ),
                ),
                blockId = block.blockId,
                expressKey = expressKey,
            )
        }
        return null
    }

    private fun JsonObject.stringField(key: String): String? =
        (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull
}

fun matchesA2UiExpressReply(source: NaraQuestionSource, userText: String): Boolean {
    val normalized = userText.replace("\r\n", "\n").trim()
    if (normalized.isEmpty() || source.questions.isEmpty()) return false
    val lines = normalized.split("\n")
    var startLine = 0
    val title = source.title?.trim()
    if (!title.isNullOrEmpty()) {
        if (lines.firstOrNull()?.trim() != title) return false
        startLine = 1
    }
    val body = lines.drop(startLine).joinToString("\n")
    if (body.isEmpty()) return false
    var valueStart = 0
    source.questions.forEachIndexed { index, question ->
        val prefix = "${question.prompt}: "
        if (index == 0) {
            if (!body.startsWith(prefix)) return false
            valueStart = prefix.length
        } else {
            val markerIdx = body.indexOf("\n$prefix", startIndex = valueStart)
            if (markerIdx < 0) return false
            if (body.substring(valueStart, markerIdx).trim().isEmpty()) return false
            valueStart = markerIdx + 1 + prefix.length
        }
    }
    return body.substring(valueStart).trim().isNotEmpty()
}
