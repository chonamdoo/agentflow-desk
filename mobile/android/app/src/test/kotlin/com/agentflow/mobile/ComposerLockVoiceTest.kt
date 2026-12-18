package com.agentflow.mobile

import android.app.Activity
import android.content.Intent
import android.os.Looper
import androidx.compose.runtime.MutableLongState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.text.AnnotatedString
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.ui.components.AndroidSpeechBackend
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.VoiceInputController
import com.agentflow.mobile.ui.components.VoiceInputState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSpeechRecognizer

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ComposerLockVoiceTest {
    @get:Rule
    val compose = createComposeRule()

    private val emitted = mutableListOf<String>()
    private var permitted = true
    private var enabled by mutableStateOf(true)
    private var backend = AndroidSpeechBackend.INTENT_ACTIVITY
    private var speechLaunches = 0
    private var permissionRequests = 0
    private val voice = controller()

    private fun controller(
        pending: MutableLongState = mutableLongStateOf(0L),
        locked: Boolean = false,
    ) = VoiceInputController(
        context = RuntimeEnvironment.getApplication(),
        readCurrentText = { "" },
        emitText = { emitted += it },
        launchPermissionRequest = { permissionRequests += 1 },
        launchSpeechIntent = { speechLaunches += 1 },
        savedPendingIntentToken = pending,
        checkRecordPermission = { permitted },
        readShouldShowRationale = { false },
        createIntent = { Intent() },
        resolveBackend = { backend },
        locked = locked,
    )

    private fun show() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                UnifiedChatComposer(
                    value = "",
                    placeholder = "",
                    canSend = false,
                    isSending = false,
                    onEdit = { emitted += it },
                    onSend = {},
                    enabled = enabled,
                    voiceController = voice,
                )
            }
        }
    }

    @Test
    fun firstLockedCompositionLeavesVoiceIdle() {
        enabled = false
        show()
        compose.runOnIdle {
            assertEquals(VoiceInputState.Idle(), voice.state)
            assertEquals(emptyList<String>(), emitted)
        }
    }

    @Test
    fun resultArrivingAfterLockIsDropped() {
        show()
        compose.runOnIdle {
            voice.toggleListening()
            assertTrue(voice.state is VoiceInputState.Listening)
            enabled = false
        }
        compose.runOnIdle {
            assertEquals(VoiceInputState.Idle(), voice.state)
            voice.onSpeechIntentSpoken(Activity.RESULT_OK, "늦은 음성")
            assertEquals(emptyList<String>(), emitted)
        }
    }

    private fun grantPermissionAfter(lock: Boolean) {
        permitted = false
        show()
        compose.runOnIdle {
            voice.toggleListening()
            assertEquals(1, permissionRequests)
            enabled = !lock
        }
        compose.waitForIdle()
        compose.runOnUiThread { voice.onPermissionResult(true) }
    }

    @Test
    fun permissionGrantedAfterLockNeverOpensSpeechActivity() {
        grantPermissionAfter(lock = true)
        assertEquals(0, speechLaunches)
        assertEquals(VoiceInputState.Idle(), voice.state)
    }

    @Test
    fun permissionGrantedWhileEnabledOpensSpeechActivityOnce() {
        grantPermissionAfter(lock = false)
        assertEquals(1, speechLaunches)
        assertTrue(voice.state is VoiceInputState.Listening)
    }

    @Test
    fun permissionGrantedAfterLockNeverStartsRecognizer() {
        backend = AndroidSpeechBackend.NETWORK_SERVICE
        grantPermissionAfter(lock = true)
        assertNull(ShadowSpeechRecognizer.getLatestSpeechRecognizer())
        assertEquals(VoiceInputState.Idle(), voice.state)
    }

    @Test
    fun permissionGrantedWhileEnabledStartsRecognizer() {
        backend = AndroidSpeechBackend.NETWORK_SERVICE
        grantPermissionAfter(lock = false)
        shadowOf(Looper.getMainLooper()).idle()
        val recognizer = ShadowSpeechRecognizer.getLatestSpeechRecognizer()
        assertNotNull(shadowOf(recognizer).lastRecognizerIntent)
        assertTrue(voice.state is VoiceInputState.Listening)
    }

    @Test
    fun restoredLockedControllerDropsResultAndPermissionBeforeFirstComposition() {
        val pending = mutableLongStateOf(7L)
        val restored = controller(pending = pending, locked = true)
        restored.onSpeechIntentSpoken(Activity.RESULT_OK, "재생성 전 음성")
        restored.onPermissionResult(true)
        restored.toggleListening()
        assertEquals(emptyList<String>(), emitted)
        assertEquals(0, speechLaunches)
        assertEquals(0, permissionRequests)
        assertEquals(0L, pending.longValue)
    }

    @Test
    fun unlockingAllowsVoiceAgain() {
        enabled = false
        show()
        compose.runOnIdle {
            voice.toggleListening()
            assertEquals(0, speechLaunches)
            enabled = true
        }
        compose.runOnIdle {
            voice.toggleListening()
            assertEquals(1, speechLaunches)
        }
    }

    @Test
    fun textInputArrivingAfterLockIsDropped() {
        show()
        val setText = compose.onNodeWithTag("composer-input").fetchSemanticsNode()
            .config[SemanticsActions.SetText].action!!
        compose.runOnIdle { setText(AnnotatedString("잠그기 전")) }
        compose.runOnIdle {
            assertEquals(listOf("잠그기 전"), emitted)
            enabled = false
        }
        compose.runOnIdle { setText(AnnotatedString("잠근 뒤")) }
        compose.runOnIdle { assertEquals(listOf("잠그기 전"), emitted) }
    }
}
