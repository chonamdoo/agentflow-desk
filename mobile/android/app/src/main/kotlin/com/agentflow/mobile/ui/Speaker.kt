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
    private var failed = false
    private var listening = false
    private val pending = ArrayDeque<String>()
    private var utteranceSeq = 0L

    @Synchronized
    fun attach(next: TextToSpeech) {
        if (engine != null && engine !== next) {
            pending.clear()
            engine?.stop()
            engine?.shutdown()
            ready = false
        }
        engine = next
        failed = false
    }

    @Synchronized
    fun ready(initialized: TextToSpeech? = engine) {
        val current = engine ?: return
        if (initialized !== current) return
        if (!ready) {
            current.language = Locale.KOREAN
            ready = true
        }
        flushPending()
    }

    @Synchronized
    fun fail(failedEngine: TextToSpeech? = engine) {
        val current = engine ?: return
        if (failedEngine !== current) return
        pending.clear()
        current.shutdown()
        engine = null
        ready = false
        failed = true
    }

    @Synchronized
    fun close() {
        pending.clear()
        engine?.stop()
        engine?.shutdown()
        engine = null
        ready = false
        failed = false
    }

    @Synchronized
    fun speak(text: String) {
        if (listening || failed || text.isBlank()) return
        if (!ready) {
            if (engine != null) pending.addLast(text)
            return
        }
        enqueue(text)
    }

    @Synchronized
    fun stop() {
        pending.clear()
        if (ready) engine?.stop()
    }

    @Synchronized
    fun listen(on: Boolean) {
        listening = on
        if (on) stop()
    }

    private fun flushPending() {
        if (!ready || listening) {
            pending.clear()
            return
        }
        while (pending.isNotEmpty()) {
            enqueue(pending.removeFirst())
        }
    }

    private fun enqueue(text: String) {
        spokenChunks(text, TextToSpeech.getMaxSpeechInputLength()).forEach { chunk ->
            utteranceSeq += 1L
            engine?.speak(chunk, TextToSpeech.QUEUE_ADD, null, "agentflow-read-aloud-$utteranceSeq")
        }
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
        var initStatus: Int? = null
        var tts: TextToSpeech? = null
        tts = TextToSpeech(context.applicationContext) { status ->
            if (!disposed) {
                initStatus = status
                val current = tts
                if (current != null) {
                    if (status == TextToSpeech.SUCCESS) speaker.ready(current) else speaker.fail(current)
                }
            }
        }
        speaker.attach(tts)
        when (initStatus) {
            TextToSpeech.SUCCESS -> speaker.ready(tts)
            null -> Unit
            else -> speaker.fail(tts)
        }
        onDispose {
            disposed = true
            speaker.close()
        }
    }
    return speaker
}
