package com.agentflow.mobile.ui

import android.speech.tts.TextToSpeech
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalContext
import java.util.Locale

@Stable
internal class Speaker {
    private var engine: TextToSpeech? = null
    private var ready = false
    private var listening = false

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
        if (!ready || listening || text.isBlank()) return
        spokenChunks(text, TextToSpeech.getMaxSpeechInputLength()).forEachIndexed { index, chunk ->
            engine?.speak(chunk, TextToSpeech.QUEUE_ADD, null, "agentflow-read-aloud-$index")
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

private val SENTENCE_END = Regex("[.!?](?=\\s)")

internal fun spokenChunks(text: String, max: Int): List<String> {
    val chunks = mutableListOf<String>()
    var rest = text
    while (rest.length > max) {
        val head = rest.take(max + 1)
        val cut = SENTENCE_END.findAll(head).lastOrNull()?.let { it.range.last + 1 }
            ?: head.indexOfLast(Char::isWhitespace).takeIf { it > 0 }
            ?: max
        chunks += rest.take(cut).trim()
        rest = rest.drop(cut).trim()
    }
    if (rest.isNotEmpty()) chunks += rest
    return chunks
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
