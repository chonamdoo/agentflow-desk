package com.agentflow.mobile.ui

import android.speech.tts.TextToSpeech
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import java.util.Locale

/** Reads text aloud with the device's TextToSpeech engine. Used only for the 음성 읽기 setting. */
@Composable
fun rememberSpeaker(): (String) -> Unit {
    val context = LocalContext.current
    val holder = remember { arrayOfNulls<TextToSpeech>(1) }
    val ready = remember { booleanArrayOf(false) }
    DisposableEffect(context) {
        holder[0] = TextToSpeech(context.applicationContext) { status ->
            if (status == TextToSpeech.SUCCESS) {
                holder[0]?.language = Locale.KOREAN
                ready[0] = true
            }
        }
        onDispose {
            holder[0]?.shutdown()
            holder[0] = null
            ready[0] = false
        }
    }
    return { text -> if (ready[0]) holder[0]?.speak(text, TextToSpeech.QUEUE_FLUSH, null, "agentflow-read-aloud") }
}
