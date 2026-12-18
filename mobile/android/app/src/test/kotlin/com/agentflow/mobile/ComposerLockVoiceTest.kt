package com.agentflow.mobile

import android.app.Activity
import android.content.Intent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.v2.createComposeRule
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.ui.components.AndroidSpeechBackend
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.VoiceInputController
import com.agentflow.mobile.ui.components.VoiceInputState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ComposerLockVoiceTest {
    @get:Rule
    val compose = createComposeRule()

    private val emitted = mutableListOf<String>()
    private var permitted = true
    private var enabled by mutableStateOf(true)
    private val voice = VoiceInputController(
        context = null,
        readCurrentText = { "" },
        emitText = { emitted += it },
        launchPermissionRequest = {},
        launchSpeechIntent = {},
        checkRecordPermission = { permitted },
        readShouldShowRationale = { false },
        createIntent = { Intent() },
        resolveBackend = { AndroidSpeechBackend.INTENT_ACTIVITY },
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

    @Test
    fun permissionGrantedAfterLockDoesNotStartListening() {
        permitted = false
        show()
        compose.runOnIdle {
            voice.toggleListening()
            enabled = false
        }
        compose.runOnIdle { voice.onPermissionResult(true) }
        compose.runOnIdle {
            assertEquals(VoiceInputState.Idle(), voice.state)
            voice.onSpeechIntentSpoken(Activity.RESULT_OK, "늦은 음성")
            assertEquals(emptyList<String>(), emitted)
        }
    }
}
