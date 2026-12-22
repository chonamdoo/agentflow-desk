package com.agentflow.mobile.ui

import android.speech.tts.TextToSpeech
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalContext
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.prefs.ReadAloudScope
import java.time.LocalTime
import java.util.Locale

@Stable
internal class Speaker {
    private var engine: TextToSpeech? = null
    private var ready = false
    var listening by mutableStateOf(false)
        private set

    fun attach(next: TextToSpeech) {
        engine = next
    }

    fun ready() {
        engine?.language = Locale.KOREAN
        ready = true
    }

    fun close() {
        engine?.shutdown()
        engine = null
        ready = false
    }

    fun speak(text: String) {
        if (ready && !listening && text.isNotBlank()) {
            engine?.speak(text, TextToSpeech.QUEUE_FLUSH, null, "agentflow-read-aloud")
        }
    }

    fun stop() {
        if (ready) engine?.stop()
    }

    fun listen(on: Boolean) {
        listening = on
        if (on) stop()
    }
}

internal val LocalSpeaker = staticCompositionLocalOf<Speaker?> { null }

@Composable
internal fun rememberSpeaker(): Speaker {
    val context = LocalContext.current
    val speaker = remember { Speaker() }
    DisposableEffect(context) {
        speaker.attach(
            TextToSpeech(context.applicationContext) { status -> if (status == TextToSpeech.SUCCESS) speaker.ready() },
        )
        onDispose(speaker::close)
    }
    return speaker
}

internal data class SpokenAnswer(val id: String, val markdown: String)

internal fun <T> latestAnswer(
    messages: List<T>,
    role: (T) -> BotChatRole,
    answer: (T) -> SpokenAnswer?,
): SpokenAnswer? = messages.lastOrNull { role(it) == BotChatRole.ASSISTANT || role(it) == BotChatRole.USER }
    ?.takeIf { role(it) == BotChatRole.ASSISTANT }
    ?.let(answer)

internal class FinishedAnswers {
    private var known = false
    private var lastId: String? = null

    fun next(active: Boolean, answer: SpokenAnswer?): SpokenAnswer? {
        val first = !known
        known = true
        if (active) return null
        val finished = answer?.takeIf { !first && it.id != lastId }
        if (answer != null) lastId = answer.id
        return finished
    }
}

@Composable
internal fun ReadFinishedAnswers(
    conversation: String,
    loaded: Boolean,
    active: Boolean,
    answer: SpokenAnswer?,
    prefs: DevicePrefsState,
    speaker: Speaker,
) {
    val answers = remember(conversation) { FinishedAnswers() }
    val currentPrefs by rememberUpdatedState(prefs)
    LaunchedEffect(answers, loaded, active, answer?.id) {
        if (!loaded) return@LaunchedEffect
        val finished = answers.next(active, answer) ?: return@LaunchedEffect
        if (currentPrefs.readAloud && !currentPrefs.isQuietNow(LocalTime.now())) {
            speaker.speak(speechText(finished.markdown, currentPrefs.readAloudScope))
        }
    }
    LaunchedEffect(prefs.readAloud) { if (!prefs.readAloud) speaker.stop() }
    DisposableEffect(conversation) { onDispose(speaker::stop) }
}

private val SPOKEN_AS = listOf(
    Regex("```[\\s\\S]*?```") to " ",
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

internal fun speechText(markdown: String, scope: ReadAloudScope): String {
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
