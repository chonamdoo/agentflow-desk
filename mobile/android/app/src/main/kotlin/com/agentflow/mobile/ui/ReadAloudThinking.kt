package com.agentflow.mobile.ui

private data class ThinkingFence(
    val char: Char,
    val count: Int,
    val blockquoteDepth: Int,
    val maxClosingIndent: Int,
)

private data class FenceFailureKey(
    val char: Char,
    val blockquoteDepth: Int,
    val maxClosingIndent: Int,
)

private data class ListMarkerMatch(
    val width: Int,
    val rest: String,
)

internal fun withoutThinking(markdown: String): String {
    val lines = markdown.split('\n')
    val kept = StringBuilder(markdown.length)
    var activeFence: ThinkingFence? = null
    var activeThinkingTag: String? = null
    var listIndent = 0
    var listBlockquoteDepth = 0
    val unclosableMinCount = mutableMapOf<FenceFailureKey, Int>()

    for (lineIndex in lines.indices) {
        val line = lines[lineIndex]
        val currentFence = activeFence
        if (currentFence != null) {
            kept.append(line)
            if (lineIndex < lines.lastIndex) kept.append('\n')
            if (isClosingThinkingFence(line, currentFence)) {
                activeFence = null
            }
            continue
        }

        if (activeThinkingTag == null) {
            val (bq1, afterBq1) = stripThinkingBlockquotes(line)
            val listMatch = stripThinkingListMarker(afterBq1)
            val opener = detectThinkingFenceOpener(
                blockquoteDepth = bq1,
                afterBlockquotes = afterBq1,
                listMatch = listMatch,
                listIndent = listIndent,
                listBlockquoteDepth = listBlockquoteDepth,
            )
            if (listMatch != null) {
                listIndent = listMatch.width
                listBlockquoteDepth = bq1
            } else if (afterBq1.isNotBlank()) {
                if (bq1 != listBlockquoteDepth || leadingThinkingIndent(afterBq1).first < listIndent) {
                    listIndent = 0
                }
            }
            if (opener != null && hasClosingThinkingFence(lines, lineIndex + 1, opener, unclosableMinCount)) {
                activeFence = opener
                kept.append(line)
                if (lineIndex < lines.lastIndex) kept.append('\n')
                continue
            }
        }

        activeThinkingTag = scanThinkingLine(line, activeThinkingTag, kept)
        if (activeThinkingTag == null && lineIndex < lines.lastIndex && kept.isNotEmpty()) {
            kept.append('\n')
        }
    }

    return kept.toString()
}

private fun stripThinkingBlockquotes(line: String): Pair<Int, String> {
    var idx = 0
    var depth = 0
    while (idx < line.length) {
        var scan = idx
        var spaces = 0
        while (scan < line.length && line[scan] == ' ' && spaces < 3) {
            scan += 1
            spaces += 1
        }
        if (scan >= line.length || line[scan] != '>') break
        depth += 1
        scan += 1
        if (scan < line.length && line[scan] == ' ') scan += 1
        idx = scan
    }
    return depth to line.substring(idx)
}

private fun stripThinkingListMarker(text: String): ListMarkerMatch? {
    var idx = 0
    while (idx < text.length && text[idx] == ' ' && idx < 3) idx += 1
    if (idx >= text.length) return null
    val markerEnd = when (text[idx]) {
        '-', '*', '+' -> idx + 1
        in '0'..'9' -> {
            var digits = idx
            while (digits < text.length && text[digits] in '0'..'9' && digits - idx < 9) digits += 1
            if (digits >= text.length || (text[digits] != '.' && text[digits] != ')')) return null
            digits + 1
        }
        else -> return null
    }
    if (markerEnd >= text.length) return null
    val sep = text[markerEnd]
    if (sep != ' ' && sep != '\t') return null
    val contentStart = markerEnd + 1
    val width = if (sep == '\t') markerEnd + 4 else contentStart
    return ListMarkerMatch(width = width, rest = text.substring(contentStart))
}

private fun leadingThinkingIndent(text: String): Pair<Int, Int> {
    var idx = 0
    var width = 0
    while (idx < text.length) {
        when (text[idx]) {
            ' ' -> width += 1
            '\t' -> width += 4
            else -> break
        }
        idx += 1
    }
    return width to idx
}

private fun detectThinkingFenceOpener(
    blockquoteDepth: Int,
    afterBlockquotes: String,
    listMatch: ListMarkerMatch?,
    listIndent: Int,
    listBlockquoteDepth: Int,
): ThinkingFence? {
    val effectiveDepth: Int
    val body: String
    val maxClosingIndent: Int
    val allowedBodyIndent: Int
    if (listMatch != null) {
        val (nestedBq, nestedBody) = stripThinkingBlockquotes(listMatch.rest)
        effectiveDepth = blockquoteDepth + nestedBq
        body = nestedBody
        allowedBodyIndent = 3
        maxClosingIndent = (if (nestedBq == 0) listMatch.width else 0) + 3
    } else {
        effectiveDepth = blockquoteDepth
        body = afterBlockquotes
        val (indent, _) = leadingThinkingIndent(body)
        val containerIndent = when {
            indent <= 3 -> 0
            blockquoteDepth == listBlockquoteDepth && listIndent > 0 && indent - listIndent in 0..3 -> listIndent
            else -> return null
        }
        allowedBodyIndent = containerIndent + 3
        maxClosingIndent = containerIndent + 3
    }

    val (indent, idxStart) = leadingThinkingIndent(body)
    if (indent > allowedBodyIndent || idxStart >= body.length) return null
    val ch = body[idxStart]
    if (ch != '`' && ch != '~') return null
    var idx = idxStart
    while (idx < body.length && body[idx] == ch) idx += 1
    val count = idx - idxStart
    if (count < 3) return null

    if (ch == '`' && body.indexOf('`', idx) >= 0) return null
    if (ch == '~' && findMatchingTildeFenceEnd(body, idx, count) >= 0) return null

    return ThinkingFence(
        char = ch,
        count = count,
        blockquoteDepth = effectiveDepth,
        maxClosingIndent = maxClosingIndent,
    )
}

private fun isClosingThinkingFence(line: String, active: ThinkingFence): Boolean {
    val (depth, stripped) = stripThinkingBlockquotes(line)
    if (depth != active.blockquoteDepth) return false
    val (indent, idxStart) = leadingThinkingIndent(stripped)
    if (indent > active.maxClosingIndent) return false
    var idx = idxStart
    var run = 0
    while (idx < stripped.length && stripped[idx] == active.char) {
        run += 1
        idx += 1
    }
    if (run < active.count) return false
    while (idx < stripped.length) {
        val ch = stripped[idx]
        if (ch != ' ' && ch != '\t' && ch != '\r') return false
        idx += 1
    }
    return true
}

private fun hasClosingThinkingFence(
    lines: List<String>,
    fromIndex: Int,
    active: ThinkingFence,
    unclosableMinCount: MutableMap<FenceFailureKey, Int>,
): Boolean {
    val key = FenceFailureKey(active.char, active.blockquoteDepth, active.maxClosingIndent)
    val failedMin = unclosableMinCount[key]
    if (failedMin != null && active.count >= failedMin) return false
    for (i in fromIndex until lines.size) {
        if (isClosingThinkingFence(lines[i], active)) return true
    }
    unclosableMinCount[key] = active.count
    return false
}

private fun scanThinkingLine(
    line: String,
    initialThinkingTag: String?,
    kept: StringBuilder,
): String? {
    var thinkingTag = initialThinkingTag
    var cursor = 0
    while (cursor < line.length) {
        val currentTag = thinkingTag
        if (currentTag != null) {
            val closeTag = "</$currentTag>"
            val closeIdx = findClosingThinkingTagOutsideInlineCode(line, cursor, closeTag)
            if (closeIdx < 0) return currentTag
            thinkingTag = null
            kept.append('\n')
            cursor = closeIdx + closeTag.length
            continue
        }

        val ch = line[cursor]
        if (ch == '`') {
            var tickEnd = cursor
            while (tickEnd < line.length && line[tickEnd] == '`') tickEnd += 1
            val tickLen = tickEnd - cursor
            val closeEnd = findMatchingBacktickSpanEnd(line, tickEnd, tickLen)
            if (closeEnd >= 0) {
                kept.append(line, cursor, closeEnd)
                cursor = closeEnd
            } else {
                kept.append(line, cursor, tickEnd)
                cursor = tickEnd
            }
            continue
        }
        if (ch == '~') {
            var tildeEnd = cursor
            while (tildeEnd < line.length && line[tildeEnd] == '~') tildeEnd += 1
            val tildeLen = tildeEnd - cursor
            if (tildeLen >= 3) {
                val closeEnd = findMatchingTildeFenceEnd(line, tildeEnd, tildeLen)
                if (closeEnd >= 0) {
                    kept.append(line, cursor, closeEnd)
                    cursor = closeEnd
                    continue
                }
            }
            kept.append(line, cursor, tildeEnd)
            cursor = tildeEnd
            continue
        }
        if (ch == '<') {
            when {
                line.regionMatches(cursor, "</thinking>", 0, 11, ignoreCase = true) -> {
                    kept.clear()
                    cursor += 11
                    continue
                }
                line.regionMatches(cursor, "</think>", 0, 8, ignoreCase = true) -> {
                    kept.clear()
                    cursor += 8
                    continue
                }
                line.regionMatches(cursor, "<thinking>", 0, 10, ignoreCase = true) -> {
                    thinkingTag = "thinking"
                    cursor += 10
                    continue
                }
                line.regionMatches(cursor, "<think>", 0, 7, ignoreCase = true) -> {
                    thinkingTag = "think"
                    cursor += 7
                    continue
                }
            }
        }
        kept.append(ch)
        cursor += 1
    }
    return thinkingTag
}

private fun findClosingThinkingTagOutsideInlineCode(line: String, from: Int, closeTag: String): Int {
    var idx = from
    while (idx < line.length) {
        val ch = line[idx]
        if (ch == '`') {
            var end = idx
            while (end < line.length && line[end] == '`') end += 1
            val closeEnd = findMatchingBacktickSpanEnd(line, end, end - idx)
            idx = if (closeEnd >= 0) closeEnd else end
            continue
        }
        if (ch == '~') {
            var end = idx
            while (end < line.length && line[end] == '~') end += 1
            val len = end - idx
            if (len >= 3) {
                val closeEnd = findMatchingTildeFenceEnd(line, end, len)
                if (closeEnd >= 0) {
                    idx = closeEnd
                    continue
                }
            }
            idx = end
            continue
        }
        if (ch == '<' && line.regionMatches(idx, closeTag, 0, closeTag.length, ignoreCase = true)) {
            return idx
        }
        idx += 1
    }
    return -1
}

private fun findMatchingBacktickSpanEnd(line: String, from: Int, tickLen: Int): Int {
    var idx = from
    while (idx < line.length) {
        if (line[idx] == '`') {
            var end = idx
            while (end < line.length && line[end] == '`') end += 1
            if (end - idx == tickLen) return end
            idx = end
        } else {
            idx += 1
        }
    }
    return -1
}

private fun findMatchingTildeFenceEnd(line: String, from: Int, minLen: Int): Int {
    var idx = from
    while (idx < line.length) {
        if (line[idx] == '~') {
            var end = idx
            while (end < line.length && line[end] == '~') end += 1
            if (end - idx >= minLen) return end
            idx = end
        } else {
            idx += 1
        }
    }
    return -1
}
