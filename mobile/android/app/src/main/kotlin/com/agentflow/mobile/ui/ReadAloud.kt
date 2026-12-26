package com.agentflow.mobile.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.domain.mvi.isStillBeingWritten
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.prefs.ReadAloudScope
import java.time.LocalTime

internal data class SpokenAnswer(val id: String, val markdown: String)

internal fun projectAnswers(messages: List<ProjectSessionMessage>): List<SpokenAnswer> =
    messages.filter { it.role == BotChatRole.ASSISTANT && !it.isError && it.userQuestion == null }
        .map { SpokenAnswer(it.messageId, it.displayContent) }

internal fun botAnswers(messages: List<BotChatMessage>): List<SpokenAnswer> =
    messages.filter { it.role == BotChatRole.ASSISTANT && it.phase != BotMessagePhase.FAILED && !it.isStillBeingWritten }
        .map { SpokenAnswer(it.messageId, it.content) }

internal class FinishedAnswers {
    private var start: Int? = null
    private var epoch: Int? = null
    private var muted = false
    private val seen = mutableSetOf<String>()

    fun next(loaded: Boolean, loadEpoch: Int, stopped: Boolean, answers: List<SpokenAnswer>): List<SpokenAnswer> {
        val begun = start ?: loadEpoch.also { start = it }
        if (!loaded || loadEpoch == begun) return emptyList()
        val quiet = epoch != loadEpoch || muted || stopped
        epoch = loadEpoch
        muted = stopped
        val fresh = answers.filter { seen.add(it.id) }
        return if (quiet) emptyList() else fresh
    }
}

@Composable
internal fun ReadFinishedAnswers(
    screen: String,
    conversation: String?,
    loaded: Boolean,
    loadEpoch: Int,
    stopped: Boolean,
    answers: List<SpokenAnswer>,
    prefs: DevicePrefsState,
    speaker: Speaker,
) {
    val reader = remember(screen) { FinishedAnswers() }
    val currentPrefs by rememberUpdatedState(prefs)
    DisposableEffect(screen, conversation) { onDispose(speaker::stop) }
    LaunchedEffect(reader, loaded, loadEpoch, stopped, answers.map { it.id }) {
        val finished = reader.next(loaded, loadEpoch, stopped, answers)
        if (currentPrefs.readAloud && !currentPrefs.isQuietNow(LocalTime.now())) {
            finished.forEach { speaker.speak(speechText(it.markdown, currentPrefs.readAloudScope)) }
        }
    }
    LaunchedEffect(prefs.readAloud) { if (!prefs.readAloud) speaker.stop() }
}

private val HTML_TAG = Regex(
    "</?(?:a|abbr|b|br|code|del|details|div|em|h[1-6]|hr|i|img|kbd|li|mark|ol|p|pre|s|small|span|strong|sub|summary|sup|table|tbody|td|th|thead|tr|u|ul)" +
        "(?:\\s+[\\w:-]+(?:\\s*=\\s*(?:\"[^\"]*\"|'[^']*'|[^\\s\"'=<>`]+))?)*\\s*/?>",
    RegexOption.IGNORE_CASE,
)

private val PRE_OPEN = Regex("<pre\\b[^>]*>", RegexOption.IGNORE_CASE)
private val PRE_CLOSE = Regex("</pre>", RegexOption.IGNORE_CASE)
private val UNINDENTED_LIST_ITEM = Regex("^ {0,3}(?:[-*+]|\\d+[.)])\\s+")
private val INDENTED_LIST_ITEM = Regex("^[ \\t]+(?:[-*+]|\\d+[.)])\\s+")

private val SPOKEN_AS = listOf(
    Regex("`([^`]+)`") to "$1",
    Regex("!\\[[^\\]]*\\]\\([^)]*\\)") to " ",
    Regex("\\[([^\\]]+)\\]\\([^)]*\\)") to "$1",
    Regex("(?m)^\\s*\\|.*\\|\\s*$") to " ",
    Regex("(?m)^#{1,6}\\s+") to "",
    Regex("(?m)^\\s*[-*+]\\s+") to "",
    Regex("(?m)^\\s*\\d+\\.\\s+") to "",
    Regex("(?m)^\\s*>\\s?") to "",
    Regex("(\\*\\*|__)(.*?)\\1") to "$2",
    Regex("([*_])(.*?)\\1") to "$2",
    Regex("~~(.*?)~~") to "$1",
    Regex("<!--[\\s\\S]*?-->|<https?://[^<>\\s]*>") to " ",
    HTML_TAG to " ",
    Regex("\\s+") to " ",
)

private data class OpenFence(
    val char: Char,
    val count: Int,
    val blockquoteDepth: Int,
    val maxClosingIndent: Int,
)

private data class FenceRun(
    val start: Int,
    val end: Int,
    val char: Char,
    val count: Int,
)

private fun removeCodeBlocks(markdown: String): String {
    val kept = mutableListOf<String>()
    var fence: OpenFence? = null
    var inPre = false
    var inListContext = false
    var listBlockquoteDepth = 0
    for (line in markdown.split('\n')) {
        val active = fence
        if (active != null) {
            if (isClosingFence(line, active)) fence = null
            continue
        }
        val (depth, stripped) = stripBlockquotePrefix(line)
        if (inPre) {
            val (afterPre, stillInPre) = stripPreOnLine(stripped, currentlyInPre = true)
            inPre = stillInPre
            if (afterPre.isNotBlank()) {
                var openedFence: OpenFence? = null
                val afterFences = consumeInlineFences(afterPre, depth) { openedFence = it }
                fence = openedFence
                if (afterFences != null && afterFences.isNotBlank()) {
                    if (UNINDENTED_LIST_ITEM.containsMatchIn(afterFences)) {
                        inListContext = true
                        listBlockquoteDepth = depth
                    } else if (leadingIndentWidth(afterFences).first < 4) {
                        inListContext = false
                    }
                    kept += afterFences
                }
            }
            continue
        }
        if (depth != listBlockquoteDepth) {
            inListContext = false
        }
        if (stripped.isBlank()) continue
        var openedFence: OpenFence? = null
        val afterFences = consumeInlineFences(stripped, depth) { openedFence = it }
        fence = openedFence
        if (afterFences == null) {
            if (leadingIndentWidth(stripped).first < 4) inListContext = false
            continue
        }
        if (fence == null && isIndentedCodeLine(afterFences, inListContext)) continue
        val (afterPre, enteredPre) = stripPreOnLine(afterFences, currentlyInPre = false)
        inPre = enteredPre
        if (afterPre.isBlank()) {
            if (enteredPre && leadingIndentWidth(stripped).first < 4) inListContext = false
            continue
        }
        if (UNINDENTED_LIST_ITEM.containsMatchIn(afterPre)) {
            inListContext = true
            listBlockquoteDepth = depth
        } else if (leadingIndentWidth(afterPre).first < 4) {
            inListContext = false
        }
        kept += afterPre
    }
    return kept.joinToString("\n")
}

private fun stripPreOnLine(line: String, currentlyInPre: Boolean): Pair<String, Boolean> {
    val output = StringBuilder()
    var cursor = 0
    var inPre = currentlyInPre
    while (cursor < line.length) {
        if (inPre) {
            val close = PRE_CLOSE.find(line, cursor) ?: return output.toString() to true
            output.append(' ')
            cursor = close.range.last + 1
            inPre = false
        } else {
            val open = findPreOpenOutsideInlineCode(line, cursor)
            if (open == null) {
                output.append(line, cursor, line.length)
                return output.toString() to false
            }
            output.append(line, cursor, open.range.first)
            cursor = open.range.last + 1
            inPre = true
        }
    }
    return output.toString() to inPre
}

private fun findPreOpenOutsideInlineCode(line: String, from: Int): MatchResult? {
    var cursor = from
    while (cursor < line.length) {
        val open = PRE_OPEN.find(line, cursor) ?: return null
        val tick = line.indexOf('`', cursor)
        if (tick < 0 || tick > open.range.first) return open
        var tickEnd = tick
        while (tickEnd < line.length && line[tickEnd] == '`') tickEnd += 1
        val closeTick = line.indexOf(line.substring(tick, tickEnd), tickEnd)
        if (closeTick < 0) return open
        cursor = closeTick + (tickEnd - tick)
    }
    return null
}

private fun stripBlockquotePrefix(line: String): Pair<Int, String> {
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

private fun leadingIndentWidth(text: String): Pair<Int, Int> {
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

private fun isClosingFence(line: String, active: OpenFence): Boolean {
    val (depth, stripped) = stripBlockquotePrefix(line)
    if (depth != active.blockquoteDepth) return false
    val (indent, idxStart) = leadingIndentWidth(stripped)
    if (indent > active.maxClosingIndent) return false
    var idx = idxStart
    var run = 0
    while (idx < stripped.length && stripped[idx] == active.char) {
        run += 1
        idx += 1
    }
    if (run < active.count) return false
    return (idx until stripped.length).all { i ->
        val ch = stripped[i]
        ch == ' ' || ch == '\t' || ch == '\r'
    }
}

private fun consumeInlineFences(
    line: String,
    blockquoteDepth: Int,
    onOpen: (OpenFence) -> Unit,
): String? {
    val output = StringBuilder()
    var cursor = 0
    while (cursor < line.length) {
        val run = nextFenceRun(line, cursor)
        if (run == null) {
            output.append(line, cursor, line.length)
            return output.toString()
        }
        val prefix = line.substring(cursor, run.start)
        val close = nextFenceRun(line, run.end, required = run.char, minCount = run.count)
        if (close != null) {
            output.append(prefix)
            output.append(' ')
            cursor = close.end
        } else {
            val openingIndent = if (cursor == 0) openingFenceContainerIndent(prefix) else 0
            onOpen(
                OpenFence(
                    char = run.char,
                    count = run.count,
                    blockquoteDepth = blockquoteDepth,
                    maxClosingIndent = openingIndent + 3,
                ),
            )
            output.append(prefix)
            return output.toString().takeIf { it.isNotBlank() }
        }
    }
    return output.toString()
}

private val OPENING_LIST_PREFIX = Regex("""^ {0,3}(?:[-*+]|\d{1,9}[.)])[ \t]+$""")

private fun openingFenceContainerIndent(prefix: String): Int {
    if (prefix.all { it == ' ' || it == '\t' }) {
        val width = leadingIndentWidth(prefix).first
        return if (width <= 3) 0 else width
    }
    if (!OPENING_LIST_PREFIX.matches(prefix)) return 0
    return leadingIndentWidth(prefix.replace(Regex("\\S"), " ")).first
}

private fun nextFenceRun(
    line: String,
    from: Int,
    required: Char? = null,
    minCount: Int = 3,
): FenceRun? {
    var idx = from
    while (idx < line.length) {
        val ch = line[idx]
        if ((ch == '`' || ch == '~') && (required == null || required == ch)) {
            var end = idx
            var count = 0
            while (end < line.length && line[end] == ch) {
                count += 1
                end += 1
            }
            if (count >= minCount) return FenceRun(idx, end, ch, count)
            idx = end
        } else {
            idx += 1
        }
    }
    return null
}

private fun isIndentedCodeLine(line: String, inListContext: Boolean): Boolean {
    if (leadingIndentWidth(line).first < 4) return false
    if (inListContext && INDENTED_LIST_ITEM.containsMatchIn(line)) return false
    return true
}

private fun speechExcerpt(plain: String, maxChars: Int, maxSentences: Int): String {
    if (plain.isEmpty()) return ""
    val out = StringBuilder()
    var outChars = 0
    var count = 0
    for (sentence in plain.split(Regex("(?<=[.!?])\\s+"))) {
        val trimmed = sentence.trim()
        if (trimmed.isEmpty()) continue
        val sep = if (out.isEmpty()) 0 else 1
        val add = outChars + sep + trimmed.codePointCount(0, trimmed.length)
        if (add > maxChars || count >= maxSentences) break
        if (out.isNotEmpty()) out.append(' ')
        out.append(trimmed)
        outChars = add
        count += 1
    }
    if (out.isNotEmpty()) return out.toString()
    val limit = (maxChars - 3).coerceAtLeast(0)
    val totalPoints = plain.codePointCount(0, plain.length)
    var end = if (totalPoints > limit) plain.offsetByCodePoints(0, limit) else plain.length
    val space = if (end > 0) plain.lastIndexOf(' ', end - 1) else -1
    if (space >= 0 && plain.codePointCount(0, space) > maxChars / 2) {
        end = space
    }
    val prefix = plain.substring(0, end).trimEnd { it.isWhitespace() || it in ",;:-" }
    return "$prefix..."
}

internal fun speechText(markdown: String, scope: ReadAloudScope = ReadAloudScope.FULL): String {
    if (markdown.isBlank()) return ""
    val withoutCode = removeCodeBlocks(withoutThinking(markdown))
    val plain = SPOKEN_AS.fold(withoutCode) { text, (pattern, spoken) -> pattern.replace(text, spoken) }.trim()
    if (plain.isEmpty() || scope == ReadAloudScope.FULL) return plain
    return speechExcerpt(plain, scope.maxChars, scope.maxSentences)
}
