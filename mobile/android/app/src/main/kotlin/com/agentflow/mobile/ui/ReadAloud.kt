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

private val SPOKEN_AS = listOf(
    Regex("(```|~~~)[\\s\\S]*?(\\1|\\z)") to " ",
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

internal fun speechText(markdown: String, scope: ReadAloudScope = ReadAloudScope.FULL): String {
    val plain = SPOKEN_AS.fold(withoutThinking(markdown)) { text, (pattern, spoken) -> pattern.replace(text, spoken) }.trim()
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
