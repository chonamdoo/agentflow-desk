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
        if (engine != null && engine !== next) {
            engine?.stop()
            engine?.shutdown()
            ready = false
        }
        engine = next
    }

    fun ready(initialized: TextToSpeech? = engine) {
        val current = engine ?: return
        if (initialized !== current) return
        current.language = Locale.KOREAN
        ready = true
    }

    fun close() {
        engine?.stop()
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
    if (max <= 0) return emptyList()
    val chunks = mutableListOf<String>()
    var rest = text.trim()
    while (rest.length > max) {
        val head = rest.take(max + 1)
        val cut = SENTENCE_END.findAll(head).lastOrNull()?.let { it.range.last + 1 }
            ?: head.indexOfLast(Char::isWhitespace).takeIf { it > 0 }
            ?: max
        val chunk = rest.take(cut).trim()
        if (chunk.isNotEmpty()) chunks += chunk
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
        var disposed = false
        var initialized = false
        var tts: TextToSpeech? = null
        tts = TextToSpeech(context.applicationContext) { status ->
            if (status == TextToSpeech.SUCCESS && !disposed) {
                initialized = true
                tts?.let(speaker::ready)
            }
        }
        speaker.attach(tts)
        if (initialized) speaker.ready(tts)
        onDispose {
            disposed = true
            speaker.close()
        }
    }
    return speaker
}
