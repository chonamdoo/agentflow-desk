package com.agentflow.mobile

import android.os.Build
import android.speech.SpeechRecognizer
import com.agentflow.mobile.ui.components.AndroidSpeechBackend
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
    fun resolvePermissionDeniedStateTracksPermanentDenialAndOffersSettings() {
        val firstDenial = resolvePermissionDeniedState(
            shouldShowRationale = true,
            hasRequestedBefore = true,
        )
        assertFalse(firstDenial.isPermanentDenial)
        assertTrue(firstDenial.canOpenSettings)
        assertTrue(firstDenial.isErrorTone)
        assertTrue(firstDenial.message.contains("마이크 권한"))

        val permanentDenial = resolvePermissionDeniedState(
            shouldShowRationale = false,
            hasRequestedBefore = true,
        )
        assertTrue(permanentDenial.isPermanentDenial)
        assertTrue(permanentDenial.canOpenSettings)
        assertTrue(permanentDenial.message.contains("설정"))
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
    fun voiceInputStatePropertiesReflectIdleAndListening() {
        val idle = VoiceInputState.Idle()
        assertFalse(idle.isListening)
        assertNull(idle.bannerMessage)
        assertFalse(idle.canOpenSettings)

        val listening = VoiceInputState.Listening(partialText = "테스트")
        assertTrue(listening.isListening)
        assertNull(listening.bannerMessage)
        assertFalse(listening.canOpenSettings)
    }
}
