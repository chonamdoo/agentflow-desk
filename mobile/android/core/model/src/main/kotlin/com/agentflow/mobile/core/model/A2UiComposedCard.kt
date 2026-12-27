package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.json.Json

enum class ComposedType(val component: String) {
    CARD("Card"),
    COLUMN("Column"),
    ROW("Row"),
    LIST("List"),
    DIVIDER("Divider"),
    TEXT("Text"),
    ICON("Icon"),
    IMAGE("Image"),
    VIDEO("Video"),
    AUDIO("AudioPlayer"),
    PROGRESS("ProgressBar"),
    CHOICE("ChoicePicker"),
    TEXT_FIELD("TextField"),
    CHECKBOX("CheckBox"),
    SLIDER("Slider"),
    DATE_TIME("DateTimeInput"),
    BUTTON("Button"),
    ;

    val isInput: Boolean
        get() = this == CHOICE || this == TEXT_FIELD || this == CHECKBOX || this == SLIDER || this == DATE_TIME

    val isMedia: Boolean
        get() = this == IMAGE || this == VIDEO || this == AUDIO

    val isLayout: Boolean
        get() = this == CARD || this == COLUMN || this == ROW || this == LIST
}

@Immutable
data class ComposedNode(
    val id: String,
    val type: ComposedType,
    val text: String = "",
    val heading: Boolean = false,
    val placeholder: String = "",
    val url: String = "",
    val path: String = "",
    val value: String = "",
    val options: ImmutableList<GenUiSelectOption> = persistentListOf(),
    val multiple: Boolean = false,
    val min: Float = 0f,
    val max: Float = 1f,
    val step: Float = 0f,
    val showsDate: Boolean = false,
    val showsTime: Boolean = false,
    val sentPaths: ImmutableList<String> = persistentListOf(),
    val children: ImmutableList<ComposedNode> = persistentListOf(),
) {
    val key: String get() = path.ifEmpty { id }

    fun picked(raw: String = value): List<String> = if (multiple) decodePicks(raw) else listOf(raw).filter { it.isNotEmpty() }

    fun toggled(raw: String, optionId: String): String {
        val picks = picked(raw)
        return encodePicks(if (optionId in picks) picks - optionId else picks + optionId)
    }

    fun flatten(): List<ComposedNode> = listOf(this) + children.flatMap { it.flatten() }

    fun splitForPages(): List<ComposedNode> {
        val nested = flatten()
        val inputs = nested.count { it.type.isInput }
        val crowded = inputs > 1 || (inputs == 1 && nested.any { it.type == ComposedType.BUTTON })
        return if (type.isLayout && crowded) children.flatMap { it.splitForPages() } else listOf(this)
    }

    companion object {
        private val picksSerializer = ListSerializer(String.serializer())

        fun encodePicks(picks: List<String>): String =
            Json.encodeToString(picksSerializer, picks.filter { it.isNotBlank() }.distinct())

        private fun decodePicks(raw: String): List<String> =
            runCatching { Json.decodeFromString(picksSerializer, raw) }.getOrDefault(emptyList())
    }
}

@Immutable
data class ComposedCard(val root: ComposedNode, val surface: A2UiSurface? = null) {
    val nodes: List<ComposedNode> get() = root.flatten()

    val inputs: List<ComposedNode> get() = nodes.filter { it.type.isInput }

    val buttons: List<ComposedNode> get() = nodes.filter { it.type == ComposedType.BUTTON }

    val blocks: List<ComposedNode>
        get() {
            var node = root
            while ((node.type == ComposedType.CARD || node.type == ComposedType.COLUMN) && node.children.size == 1) {
                val only = node.children.first()
                if (only.type != ComposedType.COLUMN && only.type != ComposedType.LIST) break
                node = only
            }
            return node.children
        }

    fun pages(): List<List<ComposedNode>> {
        if (inputs.count { it.type == ComposedType.CHOICE } <= 1 && inputs.size <= INPUTS_PER_PAGE) return listOf(blocks)
        val (actions, body) = blocks.flatMap { it.splitForPages() }.partition { block ->
            val nested = block.flatten()
            nested.any { it.type == ComposedType.BUTTON } && nested.none { it.type.isInput }
        }
        val choiceBlocks = body.indices.filter { index -> body[index].flatten().any { it.type == ComposedType.CHOICE } }
        val inputBlocks = body.indices.filter { index -> body[index].flatten().any { it.type.isInput } }
        val splits = when {
            choiceBlocks.size > 1 -> choiceBlocks
            inputBlocks.size > INPUTS_PER_PAGE ->
                inputBlocks.chunked(INPUTS_PER_PAGE).map { it.last() }
            else -> emptyList()
        }
        if (splits.size < 2) return listOf(blocks)
        var start = 0
        return splits.mapIndexed { page, last ->
            val lastPage = page == splits.lastIndex
            val end = if (lastPage) body.size else last + 1
            body.subList(start, end).also { start = end } + if (lastPage) actions else emptyList()
        }
    }

    fun reply(button: ComposedNode, values: Map<String, String>): String {
        val sent = if (button.sentPaths.isEmpty()) inputs else inputs.filter { it.path in button.sentPaths }
        if (sent.isEmpty()) return button.text
        val title = nodes.firstOrNull { it.type == ComposedType.TEXT }?.text.orEmpty()
        val lines = sent.mapNotNull { input ->
            val raw = values[input.key] ?: input.value
            val shown = when (input.type) {
                ComposedType.CHOICE -> input.picked(raw)
                    .mapNotNull { id -> input.options.firstOrNull { it.id == id }?.displayName }
                    .joinToString(", ")
                ComposedType.CHECKBOX -> if (raw == "true") "예" else "아니요"
                else -> raw.trim()
            }
            val label = input.text.ifBlank { "선택" }
            if (shown.isEmpty()) null else "$label: $shown"
        }
        return buildList {
            if (title.isNotBlank()) add(title)
            addAll(lines)
            if (buttons.size > 1) add(button.text)
        }.joinToString("\n").ifBlank { button.text }
    }

    private companion object {
        const val INPUTS_PER_PAGE = 4
    }
}
