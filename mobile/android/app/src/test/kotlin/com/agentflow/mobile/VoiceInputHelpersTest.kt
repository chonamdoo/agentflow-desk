package com.agentflow.mobile

import android.app.Activity
import android.content.Intent
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import com.agentflow.mobile.ui.components.AndroidSpeechBackend
import com.agentflow.mobile.ui.components.VoiceInputController
import com.agentflow.mobile.ui.components.VoiceInputState
import com.agentflow.mobile.ui.components.bannerMessage
import com.agentflow.mobile.ui.components.isListening
import com.agentflow.mobile.ui.components.mergeVoiceTranscript
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class VoiceInputHelpersTest {
    @Test
    fun mergeVoiceTranscriptPreservesExistingTextAndSeparatesCleanly() {
        assertEquals("오늘 일정 정리해 줘", mergeVoiceTranscript("", "오늘 일정 정리해 줘"))
        assertEquals("오늘 일정 정리해 줘", mergeVoiceTranscript("   ", "  오늘 일정 정리해 줘  "))
        assertEquals("기존 문장", mergeVoiceTranscript("기존 문장", ""))
        assertEquals("기존 문장", mergeVoiceTranscript("기존 문장", "   "))
        assertEquals(
            "기존 문장 이어서 말한 내용",
            mergeVoiceTranscript("기존 문장", "이어서 말한 내용"),
        )
        assertEquals(
            "기존 문장 이어서 말한 내용",
            mergeVoiceTranscript("기존 문장   ", "  이어서 말한 내용  "),
        )
        assertEquals(
            "첫 줄\n둘째 줄",
            mergeVoiceTranscript("첫 줄\n", "둘째 줄"),
        )
    }

    @Test
    fun controllerTracksPriorDenialPreservesIntentAcrossLifecycleStopAndIgnoresLateResultAfterExplicitStop() {
        var currentText = "기존 입력"
        val emitted = mutableListOf<String>()
        var requestedPermission: String? = null
        var grantedPermission = false
        var rationaleValue = false
        var launchedIntentCount = 0
        val savedBaseText = mutableStateOf("")
        val savedPriorDenial = mutableStateOf(false)
        val savedPendingIntentToken = mutableLongStateOf(0L)

        val controller = VoiceInputController(
            context = null,
            readCurrentText = { currentText },
            emitText = {
                currentText = it
                emitted += it
            },
            launchPermissionRequest = { requestedPermission = it },
            launchSpeechIntent = { launchedIntentCount += 1 },
            savedBaseText = savedBaseText,
            savedPriorDenial = savedPriorDenial,
            savedPendingIntentToken = savedPendingIntentToken,
            checkRecordPermission = { grantedPermission },
            readShouldShowRationale = { rationaleValue },
            createIntent = { Intent() },
            resolveBackend = { AndroidSpeechBackend.INTENT_ACTIVITY },
        )

        controller.toggleListening()
        assertEquals(android.Manifest.permission.RECORD_AUDIO, requestedPermission)

        rationaleValue = true
        controller.onPermissionResult(granted = false)
        val firstDenied = controller.state as VoiceInputState.PermissionDenied
        assertFalse(firstDenied.isPermanentDenial)
        assertTrue(savedPriorDenial.value)

        controller.toggleListening()
        rationaleValue = false
        controller.onPermissionResult(granted = false)
        val secondDenied = controller.state as VoiceInputState.PermissionDenied
        assertTrue(secondDenied.isPermanentDenial)

        controller.dismissBanner()
        assertEquals(VoiceInputState.Idle(), controller.state)

        grantedPermission = true
        controller.toggleListening()
        assertEquals(1, launchedIntentCount)
        assertTrue(controller.state.isListening)
        assertTrue(savedPendingIntentToken.longValue > 0L)

        controller.onLifecycleStop()
        assertFalse(controller.state.isListening)
        assertTrue(savedPendingIntentToken.longValue > 0L)

        controller.onSpeechIntentSpoken(resultCode = Activity.RESULT_OK, spoken = "회전 후 음성")
        assertEquals(listOf("기존 입력 회전 후 음성"), emitted)
        assertEquals(VoiceInputState.Idle(), controller.state)
        assertEquals(0L, savedPendingIntentToken.longValue)

        currentText = "새 기준"
        controller.toggleListening()
        assertEquals(2, launchedIntentCount)
        assertTrue(controller.state.isListening)

        controller.stopListening()
        assertEquals(VoiceInputState.Idle(), controller.state)
        assertEquals(0L, savedPendingIntentToken.longValue)

        controller.onSpeechIntentSpoken(resultCode = Activity.RESULT_OK, spoken = "중지 후 늦은 음성")
        assertEquals(1, emitted.size)
        assertEquals("새 기준", currentText)
    }

    @Test
    fun controllerCancelsListeningOnManualEditAndDiscardsLateIntentResult() {
        val emitted = mutableListOf<String>()
        val controller = VoiceInputController(
            context = null,
            readCurrentText = { "초기" },
            emitText = { emitted += it },
            launchPermissionRequest = {},
            launchSpeechIntent = {},
            checkRecordPermission = { true },
            createIntent = { Intent() },
            resolveBackend = { AndroidSpeechBackend.INTENT_ACTIVITY },
        )
        controller.toggleListening()
        assertTrue(controller.state.isListening)

        controller.dismissBanner()
        assertTrue(controller.state.isListening)

        controller.cancelForManualEdit()
        assertFalse(controller.state.isListening)
        assertNull(controller.state.bannerMessage)

        controller.onSpeechIntentSpoken(resultCode = Activity.RESULT_OK, spoken = "편집 후 늦은 음성")
        assertTrue(emitted.isEmpty())
    }
}
