package com.agentflow.mobile.ui

private val CODE_OR_THINKING = Regex(
    "(```|~~~)[\\s\\S]*?\\1|`[^`\\n]*`|<(think|thinking)>[\\s\\S]*?(?:</\\2>|\\z)|</(?:think|thinking)>",
)

internal fun withoutThinking(markdown: String): String {
    val kept = StringBuilder()
    var from = 0
    for (match in CODE_OR_THINKING.findAll(markdown)) {
        kept.append(markdown, from, match.range.first)
        when {
            match.value.startsWith("</") -> kept.clear()
            match.value.startsWith("<") -> kept.append('\n')
            else -> kept.append(match.value)
        }
        from = match.range.last + 1
    }
    return kept.append(markdown.substring(from)).toString()
}
