package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf

private val RECOMMENDED_TAG_REGEX = Regex("""^\((?:추천|Recommended)\)\s*|\s*\((?:추천|Recommended)\)$""", RegexOption.IGNORE_CASE)

@Immutable
data class ParsedQuestionLabel(
    val displayText: String,
    val recommended: Boolean,
)

fun parseQuestionRecommendedLabel(raw: String): ParsedQuestionLabel {
    val trimmed = raw.trim()
    val hasTag = RECOMMENDED_TAG_REGEX.containsMatchIn(trimmed)
    val stripped = if (hasTag) trimmed.replace(RECOMMENDED_TAG_REGEX, "").trim() else trimmed
    return ParsedQuestionLabel(
        displayText = stripped.ifEmpty { trimmed },
        recommended = hasTag,
    )
}

@Immutable
data class SessionQuestionOption(
    val id: String,
    val label: String,
    val description: String? = null,
    val recommended: Boolean = false,
) {
    val parsedLabel: ParsedQuestionLabel
        get() = parseQuestionRecommendedLabel(label)

    val displayLabel: String
        get() = parsedLabel.displayText

    val isRecommended: Boolean
        get() = recommended || parsedLabel.recommended
}

@Immutable
data class SessionQuestion(
    val id: String,
    val question: String,
    val header: String? = null,
    val options: ImmutableList<SessionQuestionOption> = persistentListOf(),
    val multiSelect: Boolean = false,
    val allowFreeText: Boolean = false,
) {
    fun answerValues(selectedOptionIds: Collection<String>, text: String): List<String>? {
        val selected = options.map { it.id }.filter { it in selectedOptionIds }
        val typed = text.trim().takeIf { allowFreeText && it.isNotEmpty() }
        val values = if (multiSelect) {
            (selected + listOfNotNull(typed)).distinct()
        } else {
            listOfNotNull(typed ?: selected.firstOrNull())
        }
        return values.takeIf { it.isNotEmpty() }
    }

    fun displayAnswer(values: List<String>): String = values.joinToString(", ") { value ->
        options.firstOrNull { it.id == value }?.displayLabel ?: value
    }
}

@Immutable
data class SessionUserQuestion(
    val requestId: String,
    val status: String,
    val questions: ImmutableList<SessionQuestion>,
    val answers: ImmutableMap<String, ImmutableList<String>> = persistentMapOf(),
) {
    val isPending: Boolean get() = status == "in_progress"
}
