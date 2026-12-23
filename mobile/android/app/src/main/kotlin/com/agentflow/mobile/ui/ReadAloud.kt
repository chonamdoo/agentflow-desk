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
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.prefs.ReadAloudScope
import java.time.LocalTime

internal data class SpokenAnswer(val id: String, val markdown: String)

internal fun projectAnswer(messages: List<ProjectSessionMessage>): SpokenAnswer? =
    messages.lastOrNull { it.role == BotChatRole.USER || it.role == BotChatRole.ASSISTANT || it.isError }
        ?.takeIf { it.role == BotChatRole.ASSISTANT && !it.isError }
        ?.let { SpokenAnswer(it.messageId, it.displayContent) }

internal fun botAnswer(messages: List<BotChatMessage>): SpokenAnswer? =
    messages.lastOrNull { it.role == BotChatRole.USER || it.role == BotChatRole.ASSISTANT }
        ?.takeIf { it.role == BotChatRole.ASSISTANT && it.phase != BotMessagePhase.FAILED }
        ?.let { SpokenAnswer(it.messageId, it.content) }

internal class FinishedAnswers {
    private var start: Int? = null
    private var epoch: Int? = null
    private var muted = false
    private var lastId: String? = null

    fun next(loaded: Boolean, loadEpoch: Int, active: Boolean, stopped: Boolean, answer: SpokenAnswer?): SpokenAnswer? {
        val begun = start ?: loadEpoch.also { start = it }
        if (!loaded || loadEpoch == begun) return null
        val baseline = epoch != loadEpoch
        epoch = loadEpoch
        if (stopped) muted = true
        if (active) return null
        val finished = answer?.takeIf { !baseline && !muted && it.id != lastId }
        muted = stopped
        if (answer != null) lastId = answer.id
        return finished
    }
}

@Composable
internal fun ReadFinishedAnswers(
    screen: String,
    conversation: String?,
    loaded: Boolean,
    loadEpoch: Int,
    active: Boolean,
    stopped: Boolean,
    answer: SpokenAnswer?,
    prefs: DevicePrefsState,
    speaker: Speaker,
) {
    val answers = remember(screen) { FinishedAnswers() }
    val currentPrefs by rememberUpdatedState(prefs)
    DisposableEffect(screen, conversation) { onDispose(speaker::stop) }
    LaunchedEffect(answers, loaded, loadEpoch, active, stopped, answer?.id) {
        val finished = answers.next(loaded, loadEpoch, active, stopped, answer) ?: return@LaunchedEffect
        if (currentPrefs.readAloud && !currentPrefs.isQuietNow(LocalTime.now())) {
            speaker.speak(speechText(finished.markdown, currentPrefs.readAloudScope))
        }
    }
    LaunchedEffect(prefs.readAloud) { if (!prefs.readAloud) speaker.stop() }
}

private val SPOKEN_AS = listOf(
    Regex("(```|~~~)[\\s\\S]*?(\\1|\\z)") to " ",
    Regex("<(think|thinking)>[\\s\\S]*?(</\\1>|\\z)") to " ",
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
    Regex("<[^>]+>") to " ",
    Regex("\\s+") to " ",
)

internal fun speechText(markdown: String, scope: ReadAloudScope = ReadAloudScope.FULL): String {
    val plain = SPOKEN_AS.fold(markdown) { text, (pattern, spoken) -> pattern.replace(text, spoken) }.trim()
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
