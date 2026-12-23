package com.agentflow.mobile.e2e

import android.speech.tts.TextToSpeech
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.ui.ReadFinishedAnswers
import com.agentflow.mobile.ui.projectAnswer
import com.agentflow.mobile.ui.rememberSpeaker
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowTextToSpeech

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class ReadAloudServerTest : WiringServerCase() {
    private fun answerWith(text: String) = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "IFS= read -r first || first=",
            "case \"\$* \$first\" in *--no-session-persistence*) exit 0 ;; esac",
            "printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"id\":\"msg-1\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"$text\"}]}}'",
            "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"$text\",\"session_id\":\"cl-1\"}'",
        ).joinToString("\n", postfix = "\n"),
    )

    private fun spoken(): String? {
        val engine = shadowOf(ShadowTextToSpeech.getLastTextToSpeechInstance())
        engine.onInitListener.onInit(TextToSpeech.SUCCESS)
        return engine.lastSpokenText
    }

    @Test
    fun aRealAnswerIsReadOnceAndAnswersFromWhileAwayAreNot() {
        answerWith("먼저 받은 답이에요.")
        val sessionId = createSession("읽어 주기")
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        assertTrue(runBlocking { staleReadonly.sessions.sendMessage(sessionId, "보면 안 되는 말") }.isFailure)
        fun stored() = call("GET", "/api/sessions/$sessionId").toString()
        fun sendElsewhere(text: String) = runBlocking { owner.sessions.sendMessage(sessionId, text) }.getOrThrow()
        sendElsewhere("첫 지시")
        await { "먼저 받은 답이에요." in stored() }

        val conversation = ProjectSessionViewModel(owner.sessions)
        compose.setContent {
            val state by conversation.state.collectAsState()
            ReadFinishedAnswers(
                screen = sessionId,
                conversation = sessionId,
                loaded = state.sessionId == sessionId && !state.isLoading,
                loadEpoch = state.historyEpoch,
                active = state.session?.isActiveTurn == true || state.turnStartedAtEpochMs != null,
                stopped = state.isInterrupting,
                answer = projectAnswer(state.messages),
                prefs = DevicePrefsState(readAloud = true),
                speaker = rememberSpeaker(),
            )
        }
        fun shows(text: String) = conversation.state.value.messages.any { it.content == text }
        compose.runOnIdle { conversation.openSession(sessionId) }
        await { shows("먼저 받은 답이에요.") }
        assertNull(spoken())

        answerWith("회의를 정리했어요.")
        compose.runOnIdle { conversation.editInput("정리해 줘") }
        compose.runOnIdle { conversation.sendMessage() }
        await { spoken() == "회의를 정리했어요." }

        compose.runOnIdle { conversation.setVisible(sessionId, false) }
        answerWith("자리를 비운 사이의 답이에요.")
        sendElsewhere("하나 더")
        await { "자리를 비운 사이의 답이에요." in stored() }
        compose.runOnIdle { conversation.setVisible(sessionId, true) }
        await { shows("자리를 비운 사이의 답이에요.") }
        compose.waitForIdle()
        assertEquals("회의를 정리했어요.", spoken())
        compose.runOnIdle { conversation.closeSession(sessionId) }
    }
}
