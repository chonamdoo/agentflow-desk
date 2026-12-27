package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf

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
    val min: Float = 0f,
    val max: Float = 1f,
    val step: Float = 0f,
    val showsDate: Boolean = false,
    val showsTime: Boolean = false,
    val requiredPaths: ImmutableList<String> = persistentListOf(),
    val sentPaths: ImmutableList<String> = persistentListOf(),
    val children: ImmutableList<ComposedNode> = persistentListOf(),
) {
    val key: String get() = path.ifEmpty { id }

    fun flatten(): List<ComposedNode> = listOf(this) + children.flatMap { it.flatten() }
}

@Immutable
data class ComposedCard(val root: ComposedNode) {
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
        val all = blocks
        val choiceBlocks = all.indices.filter { index -> all[index].flatten().any { it.type == ComposedType.CHOICE } }
        val inputBlocks = all.indices.filter { index -> all[index].flatten().any { it.type.isInput } }
        val splits = when {
            choiceBlocks.size > 1 -> choiceBlocks
            inputBlocks.size > INPUTS_PER_PAGE ->
                inputBlocks.chunked(INPUTS_PER_PAGE).map { it.last() }
            else -> emptyList()
        }
        if (splits.size < 2) return listOf(all)
        var start = 0
        return splits.mapIndexed { page, last ->
            val end = if (page == splits.lastIndex) all.size else last + 1
            all.subList(start, end).also { start = end }
        }
    }

    fun canSend(button: ComposedNode, values: Map<String, String>): Boolean =
        button.requiredPaths.all { !valueOf(it, values).isNullOrBlank() }

    fun reply(button: ComposedNode, values: Map<String, String>): String {
        val sent = if (button.sentPaths.isEmpty()) inputs else inputs.filter { it.path in button.sentPaths }
        if (sent.isEmpty()) return button.text
        val title = nodes.firstOrNull { it.type == ComposedType.TEXT }?.text.orEmpty()
        val lines = sent.mapNotNull { input ->
            val raw = values[input.key] ?: input.value
            val shown = when (input.type) {
                ComposedType.CHOICE -> input.options.firstOrNull { it.id == raw }?.displayName.orEmpty()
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

    private fun valueOf(path: String, values: Map<String, String>): String? =
        inputs.firstOrNull { it.path == path }?.let { values[it.key] ?: it.value }

    private companion object {
        const val INPUTS_PER_PAGE = 4
    }
}
