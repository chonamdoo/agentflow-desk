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

private val PRE_BLOCK = Regex("<pre\\b[^>]*>[\\s\\S]*?(?:</pre>|\\z)", RegexOption.IGNORE_CASE)
private val INDENTED_LIST_ITEM = Regex("^\\s*(?:[-*+]|\\d+\\.)\\s+")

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
    for (line in markdown.split('\n')) {
        val active = fence
        if (active != null) {
            if (isClosingFence(line, active)) fence = null
            continue
        }
        val (depth, strippedForFence) = stripBlockquotePrefix(line)
        var openedFence: OpenFence? = null
        val opened = consumeInlineFences(strippedForFence, depth) { openedFence = it }
        fence = openedFence
        if (opened != null) {
            if (fence == null && isIndentedCodeLine(line)) continue
            kept += opened
        }
    }
    return PRE_BLOCK.replace(kept.joinToString("\n"), " ")
}

private fun stripBlockquotePrefix(line: String): Pair<Int, String> {
    var idx = 0
    var depth = 0
    while (idx < line.length) {
        var scan = idx
        while (scan < line.length && (line[scan] == ' ' || line[scan] == '\t')) scan += 1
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
            val onlyIndentBefore = cursor == 0 && prefix.all { it == ' ' || it == '\t' }
            val openingIndent = if (onlyIndentBefore) leadingIndentWidth(prefix).first else 0
            onOpen(
                OpenFence(
                    char = run.char,
                    count = run.count,
                    blockquoteDepth = blockquoteDepth,
                    maxClosingIndent = if (openingIndent <= 3) 3 else openingIndent + 3,
                ),
            )
            output.append(prefix)
            return output.toString().takeIf { it.isNotBlank() }
        }
    }
    return output.toString()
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

private fun isIndentedCodeLine(line: String): Boolean {
    if (!line.startsWith("    ") && !line.startsWith("\t")) return false
    return !INDENTED_LIST_ITEM.containsMatchIn(line)
}

internal fun speechText(markdown: String, scope: ReadAloudScope = ReadAloudScope.FULL): String {
    if (markdown.isBlank()) return ""
    val withoutCode = removeCodeBlocks(withoutThinking(markdown))
    val plain = SPOKEN_AS.fold(withoutCode) { text, (pattern, spoken) -> pattern.replace(text, spoken) }.trim()
    if (plain.length <= scope.maxChars) return plain
    var spoken = ""
    for (sentence in plain.split(Regex("(?<=[.!?])\\s+")).take(scope.maxSentences)) {
        val next = if (spoken.isEmpty()) sentence else "$spoken $sentence"
        if (next.length > scope.maxChars) break
        spoken = next
    }
    if (spoken.isNotEmpty()) return spoken
    val cut = plain.take(scope.maxChars)
    val space = cut.lastIndexOf(' ')
    return if (space > scope.maxChars / 2) cut.take(space) else cut
}
