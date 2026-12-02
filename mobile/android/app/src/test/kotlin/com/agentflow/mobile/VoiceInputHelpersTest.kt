package com.agentflow.mobile

import android.app.Activity
import android.content.Intent
import android.os.Build
import android.speech.SpeechRecognizer
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import com.agentflow.mobile.ui.components.AndroidSpeechBackend
import com.agentflow.mobile.ui.components.VoiceInputController
import com.agentflow.mobile.ui.components.VoiceInputState
import com.agentflow.mobile.ui.components.bannerMessage
import com.agentflow.mobile.ui.components.canOpenSettings
import com.agentflow.mobile.ui.components.isErrorTone
import com.agentflow.mobile.ui.components.isListening
import com.agentflow.mobile.ui.components.mapSpeechRecognizerError
import com.agentflow.mobile.ui.components.mergeVoiceTranscript
import com.agentflow.mobile.ui.components.resolvePermissionDeniedState
import com.agentflow.mobile.ui.components.resolveSpeechBackend
import com.agentflow.mobile.ui.components.resolveVoiceLanguageTag
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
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
    fun resolveVoiceLanguageTagDefaultsKoreanLocaleToKoKr() {
        assertEquals("ko-KR", resolveVoiceLanguageTag(Locale.KOREA))
        assertEquals("ko-KR", resolveVoiceLanguageTag(Locale.KOREAN))
        assertEquals("en-US", resolveVoiceLanguageTag(Locale.US))
    }

    @Test
    fun resolveSpeechBackendFollowsOsVersionFallbackOrder() {
        assertEquals(
            AndroidSpeechBackend.NETWORK_SERVICE,
            resolveSpeechBackend(
                sdkInt = Build.VERSION_CODES.O,
                isRecognitionAvailable = true,
                isOnDeviceAvailable = false,
                hasRecognizeIntentActivity = true,
            ),
        )
        assertEquals(
            AndroidSpeechBackend.ON_DEVICE_SERVICE,
            resolveSpeechBackend(
                sdkInt = Build.VERSION_CODES.TIRAMISU,
                isRecognitionAvailable = false,
                isOnDeviceAvailable = true,
                hasRecognizeIntentActivity = true,
            ),
        )
        assertEquals(
            AndroidSpeechBackend.INTENT_ACTIVITY,
            resolveSpeechBackend(
                sdkInt = Build.VERSION_CODES.S_V2,
                isRecognitionAvailable = false,
                isOnDeviceAvailable = true,
                hasRecognizeIntentActivity = true,
            ),
        )
        assertEquals(
            AndroidSpeechBackend.INTENT_ACTIVITY,
            resolveSpeechBackend(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                isRecognitionAvailable = false,
                isOnDeviceAvailable = false,
                hasRecognizeIntentActivity = true,
            ),
        )
        assertEquals(
            AndroidSpeechBackend.UNAVAILABLE,
            resolveSpeechBackend(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                isRecognitionAvailable = false,
                isOnDeviceAvailable = false,
                hasRecognizeIntentActivity = false,
            ),
        )
    }

    @Test
    fun resolvePermissionDeniedStateDistinguishesDismissalFirstDenialAndPermanentDenial() {
        val firstDismissedWithoutRationale = resolvePermissionDeniedState(
            shouldShowRationaleBefore = false,
            shouldShowRationaleAfter = false,
            hadPriorDenial = false,
        )
        assertFalse(firstDismissedWithoutRationale.isPermanentDenial)
        assertTrue(firstDismissedWithoutRationale.canOpenSettings)

        val firstExplicitDenial = resolvePermissionDeniedState(
            shouldShowRationaleBefore = false,
            shouldShowRationaleAfter = true,
            hadPriorDenial = false,
        )
        assertFalse(firstExplicitDenial.isPermanentDenial)
        assertTrue(firstExplicitDenial.canOpenSettings)
        assertTrue(firstExplicitDenial.isErrorTone)
        assertTrue(firstExplicitDenial.message.contains("마이크 권한"))

        val permanentAfterPriorDenial = resolvePermissionDeniedState(
            shouldShowRationaleBefore = true,
            shouldShowRationaleAfter = false,
            hadPriorDenial = true,
        )
        assertTrue(permanentAfterPriorDenial.isPermanentDenial)
        assertTrue(permanentAfterPriorDenial.canOpenSettings)
        assertTrue(permanentAfterPriorDenial.message.contains("설정"))

        val permanentDetectedViaPriorDenialState = resolvePermissionDeniedState(
            shouldShowRationaleBefore = false,
            shouldShowRationaleAfter = false,
            hadPriorDenial = true,
        )
        assertTrue(permanentDetectedViaPriorDenialState.isPermanentDenial)
    }

    @Test
    fun mapSpeechRecognizerErrorCoversPermissionTimeoutAudioNetworkAndLanguage() {
        val permissionError = mapSpeechRecognizerError(SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS)
        assertTrue(permissionError is VoiceInputState.PermissionDenied)
        assertTrue(permissionError.canOpenSettings)

        val noMatch = mapSpeechRecognizerError(SpeechRecognizer.ERROR_NO_MATCH)
        assertTrue(noMatch is VoiceInputState.Idle)
        assertFalse(noMatch.isListening)
        assertNotNull(noMatch.bannerMessage)

        val timeout = mapSpeechRecognizerError(SpeechRecognizer.ERROR_SPEECH_TIMEOUT)
        assertTrue(timeout is VoiceInputState.Idle)
        assertNotNull(timeout.bannerMessage)

        val audioError = mapSpeechRecognizerError(SpeechRecognizer.ERROR_AUDIO)
        assertTrue(audioError is VoiceInputState.Error)
        assertTrue(audioError.isErrorTone)

        val networkError = mapSpeechRecognizerError(SpeechRecognizer.ERROR_NETWORK)
        assertTrue(networkError is VoiceInputState.Error)
        assertTrue(networkError.bannerMessage?.contains("네트워크") == true)

        val languageError = mapSpeechRecognizerError(SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE)
        assertTrue(languageError is VoiceInputState.Unavailable)
        assertFalse(languageError.isErrorTone)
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
