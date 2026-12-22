package com.agentflow.mobile

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.os.Looper
import android.speech.SpeechRecognizer
import androidx.compose.runtime.MutableLongState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.AnnotatedString
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatAttachmentDraft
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
import org.robolectric.annotation.GraphicsMode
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
    private var draft by mutableStateOf("")
    private var running by mutableStateOf(false)
    private var taskStops = 0
    private val sent = mutableListOf<String>()
    private var session by mutableStateOf("room:a")
    private var deferEdit = false
    private val voice = controller()

    private fun controller(
        pending: MutableLongState = mutableLongStateOf(0L),
        locked: Boolean = false,
    ) = VoiceInputController(
        context = RuntimeEnvironment.getApplication(),
        readCurrentText = { draft },
        emitText = {
            emitted += it
            if (!deferEdit) draft = it
        },
        launchPermissionRequest = { permissionRequests += 1 },
        launchSpeechIntent = { speechLaunches += 1 },
        savedPendingIntentToken = pending,
        checkRecordPermission = { permitted },
        readShouldShowRationale = { false },
        createIntent = { Intent() },
        resolveBackend = { backend },
        locked = locked,
    )

    private fun show(
        attachments: List<ChatAttachmentDraft> = emptyList(),
        dark: Boolean = false,
        onRemoveAttachment: ((String) -> Unit)? = null,
    ) {
        compose.setContent {
            AgentFlowTheme(darkTheme = dark) {
                UnifiedChatComposer(
                    value = draft,
                    usageSessionId = session,
                    placeholder = "",
                    canSend = draft.isNotBlank(),
                    isSending = false,
                    onEdit = { emitted += it },
                    onSend = { sent += draft },
                    attachments = attachments,
                    onRemoveAttachment = onRemoveAttachment,
                    isRunning = running,
                    onStop = { taskStops += 1 },
                    enabled = enabled,
                    voiceController = voice,
                )
            }
        }
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun attachmentRemoveHitsOnlyItsOwn48dpArea() {
        val files = listOf("first", "second").map { ChatAttachmentDraft(it, "$it.txt", "text/plain", "YQ==", 1L) }
        verifyRemovalTargets(files)
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    @Config(sdk = [34], qualifiers = "w208dp-h740dp-xhdpi")
    fun longAttachmentOnNarrowScreenNeedsNoScrollToRemove() {
        verifyRemovalTargets(listOf(ChatAttachmentDraft("one", "long-filename-".repeat(4), "text/plain", "YQ==", 1L)))
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    @Config(sdk = [34], qualifiers = "w208dp-h740dp-xhdpi")
    fun twoLongAttachmentsOnNarrowScreenNeedNoScrollToRemove() {
        verifyRemovalTargets(listOf("first", "second").map {
            ChatAttachmentDraft(it, "long-filename-".repeat(4), "text/plain", "YQ==", 1L)
        })
    }

    private fun verifyRemovalTargets(files: List<ChatAttachmentDraft>) {
        val removed = mutableListOf<String>()
        show(files) { removed += it }
        val density = compose.density.density
        val composer = compose.onNodeWithTag("composer-container")
        val origin = composer.fetchSemanticsNode().boundsInRoot.topLeft
        files.forEachIndexed { index, file ->
            val button = compose.onAllNodesWithContentDescription("첨부 삭제")[index].fetchSemanticsNode().boundsInRoot
            assertEquals(48f, button.width / density, 0.5f)
            assertEquals(48f, button.height / density, 0.5f)
            val point = button.center - origin
            fun tap(x: Int, y: Int) {
                composer.performTouchInput { click(point + Offset(x * density, y * density)) }
                compose.waitForIdle()
            }
            for (x in listOf(-23, 23)) {
                for (y in listOf(-23, 23)) {
                    tap(x, y)
                    assertEquals(listOf(file.id), removed)
                    removed.clear()
                }
            }
            tap(25, 0)
            tap(-25, 0)
            tap(0, -25)
            tap(0, 25)
            assertTrue(removed.isEmpty())
        }
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun lightAttachmentCountsKeepDraftSpaceAndFilenameWidths() = verifyAttachmentCounts(dark = false)

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun darkAttachmentCountsKeepDraftSpaceAndFilenameWidths() = verifyAttachmentCounts(dark = true)

    private fun verifyAttachmentCounts(dark: Boolean) {
        val attachments = mutableStateListOf<ChatAttachmentDraft>()
        val measuredWidths = mutableMapOf<Int, Float>()
        val inputCases = listOf("", "한 줄", "긴 본문을 유지합니다. ".repeat(12))
        show(attachments, dark) { error("Attachment removed") }
        fun bounds(tag: String) = compose.onNodeWithTag(tag).assertIsDisplayed().getUnclippedBoundsInRoot()
        for (count in 0..ChatAttachmentDraft.MAX_ATTACHMENTS) {
            if (count > 0) compose.runOnIdle {
                val filename = "very-long-file-name-for-testing-original-width-$count.txt"
                attachments += ChatAttachmentDraft("file$count", filename, "text/plain", "YQ==", 1L)
            }
            for ((index, text) in inputCases.withIndex()) {
                compose.runOnIdle { draft = text }
                compose.waitForIdle()
                val card = bounds("composer-container")
                val viewport = bounds("composer-input-viewport")
                val height = (viewport.bottom - viewport.top).value
                if (count > 0) {
                    assertTrue(height >= 76f)
                    if (index < 2) assertEquals(76f, height, 0.5f)
                    val label = compose.onNodeWithText(attachments.first().name).getUnclippedBoundsInRoot()
                    measuredWidths[count] = (label.right - label.left).value
                }
                println("VOICE_LAYOUT dark=$dark files=$count input=$index height=$height label=${measuredWidths[count]}")
                compose.runOnIdle { voice.toggleListening() }
                compose.onNodeWithTag("composer-voice-stop").assertIsDisplayed()
                assertEquals(card, bounds("composer-container"))
                assertEquals(viewport, bounds("composer-input-viewport"))
                compose.onNodeWithTag("composer-voice-cancel").performClick()
                assertEquals(card, bounds("composer-container"))
                assertEquals(text, draft)
            }
        }
        assertEquals(77.5f, measuredWidths.getValue(2), 1f)
        measuredWidths.filterKeys { it != 2 }.forEach { (count, width) ->
            assertEquals("files=$count", 160f, width, 0.5f)
        }
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun lightVoiceToolbarKeepsAttachedDraftInPlace() = verifyAttachedDraft(dark = false)

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun darkVoiceToolbarKeepsAttachedDraftInPlace() = verifyAttachedDraft(dark = true)

    private fun verifyAttachedDraft(dark: Boolean) {
        val original = "로그인 만료 후 재연결 시 기존 초안이 유지되는지 확인해 줘."
        draft = original
        val attachments = listOf(
            ChatAttachmentDraft("first", "app/login.ts", "text/plain", "ZXhwb3J0IHt9Cg==", 10L),
            ChatAttachmentDraft("second", "screen-diff.png", "image/png", "AA==", 1L),
        )
        show(attachments, dark) { error("Attachment removed") }
        fun bounds(tag: String) = compose.onNodeWithTag(tag).assertIsDisplayed().getUnclippedBoundsInRoot()
        val card = bounds("composer-container")
        val stable = listOf(
            "composer-container", "composer-attachment-first", "composer-attachment-second",
            "composer-input-viewport", "composer-input", "composer-context-row",
        ).associateWith(::bounds)
        fun positioned(tag: String, x: Float, y: Float, width: Float, height: Float) {
            val rect = bounds(tag)
            assertEquals(tag, x, (rect.left - card.left).value, 2f)
            assertEquals(tag, y, (rect.top - card.top).value, 2f)
            assertEquals(tag, width, (rect.right - rect.left).value, 2f)
            assertEquals(tag, height, (rect.bottom - rect.top).value, 2f)
        }
        fun checkDraft() {
            assertEquals(original, draft)
            stable.forEach { (tag, expected) -> assertEquals(tag, expected, bounds(tag)) }
            attachments.forEach { compose.onNodeWithText(it.name).assertIsDisplayed() }
            compose.onNodeWithTag("composer-voice-banner").assertDoesNotExist()
        }
        assertEquals(10f, card.left.value, 2f)
        positioned("composer-container", 0f, 0f, 340f, 208f)
        positioned("composer-attachment-first", 13f, 12f, 139f, 44f)
        positioned("composer-attachment-second", 160f, 12f, 148f, 44f)
        positioned("composer-input-viewport", 16f, 66f, 308f, 76f)
        positioned("composer-context-row", 10f, 152f, 320f, 46f)
        compose.onNodeWithTag("composer-plus-button").assertIsDisplayed()
        compose.runOnIdle { voice.toggleListening() }
        checkDraft()
        positioned("composer-voice-cancel", 10f, 153f, 44f, 44f)
        positioned("composer-voice-stop", 238f, 153f, 44f, 44f)
        positioned("composer-voice-send", 286f, 153f, 44f, 44f)
        compose.runOnIdle { running = true }
        checkDraft()
        compose.onNodeWithTag("composer-voice-send").assertDoesNotExist()
        positioned("composer-voice-stop", 286f, 153f, 44f, 44f)
        compose.onNodeWithTag("composer-voice-stop").performClick()
        compose.onNodeWithTag("composer-voice-finishing").assertIsDisplayed()
        checkDraft()
        compose.onNodeWithTag("composer-voice-cancel").performClick()
        compose.runOnIdle { voice.onSpeechIntentSpoken(Activity.RESULT_OK, "늦은 결과") }
        checkDraft()
        compose.onNodeWithTag("composer-plus-button").assertIsDisplayed()
        assertEquals(0, taskStops)
        assertTrue(sent.isEmpty())
    }

    @Test
    fun toolbarCancelKeepsDraftAndAttachmentAndIgnoresLateResult() {
        draft = "기존 초안"
        show(listOf(ChatAttachmentDraft(id = "item", name = "spec.png", mimeType = "image/png", dataBase64 = "AA==", sizeBytes = 1L)))
        compose.onNodeWithTag("composer-voice-trigger").assertIsDisplayed().assertIsEnabled().performClick()
        compose.runOnIdle {
            assertEquals(1, speechLaunches)
            assertTrue(voice.state is VoiceInputState.Listening)
        }
        compose.onNodeWithTag("composer-primary-action").assertDoesNotExist()
        compose.onNodeWithTag("composer-voice-send").performClick()
        compose.onNodeWithTag("composer-voice-finishing").assertIsDisplayed()
        compose.onNodeWithTag("composer-voice-cancel").performClick()
        compose.runOnIdle { voice.onSpeechIntentSpoken(Activity.RESULT_OK, "늦은 결과") }
        compose.onNodeWithText("spec.png").assertIsDisplayed()
        compose.onNodeWithTag("composer-primary-action").assertIsDisplayed()
        assertEquals("기존 초안", draft)
        assertTrue(sent.isEmpty())
    }

    @Test
    fun toolbarSendWaitsForFinalTextAndFiresOnlyOnce() {
        show()
        compose.runOnIdle { voice.toggleListening() }
        compose.onNodeWithTag("composer-voice-send").performClick()
        compose.onNodeWithTag("composer-voice-send").assertDoesNotExist()
        compose.runOnIdle {
            assertTrue(sent.isEmpty())
            voice.finishDictation(send = false)
            voice.onSpeechIntentSpoken(Activity.RESULT_OK, "최종 결과")
            voice.onSpeechIntentSpoken(Activity.RESULT_OK, "중복 결과")
        }
        compose.waitForIdle()
        assertEquals(listOf("최종 결과"), sent)
        assertEquals(listOf("최종 결과"), emitted)
    }

    @Test
    fun dictationWhileRunningNeitherStopsNorSendsTheTask() {
        draft = "초안"
        running = true
        show()
        compose.runOnIdle { voice.toggleListening() }
        compose.onNodeWithTag("composer-voice-send").assertDoesNotExist()
        compose.onNodeWithText("작업 중지").assertDoesNotExist()
        compose.onNodeWithTag("composer-voice-stop").performClick()
        compose.runOnIdle {
            voice.finishDictation(send = true)
            voice.onSpeechIntentSpoken(Activity.RESULT_OK, "확정")
        }
        compose.waitForIdle()
        assertEquals(0, taskStops)
        assertEquals("초안 확정", draft)
        assertTrue(sent.isEmpty())
        compose.onNodeWithTag("composer-primary-action").performClick()
        compose.runOnIdle { draft = "" }
        compose.onNodeWithTag("composer-primary-action").performClick()
        compose.waitForIdle()
        assertEquals(listOf("초안 확정"), sent)
        assertEquals(1, taskStops)
    }

    @Test
    fun changingRoomWithTheSameDraftInvalidatesLateRecognition() {
        draft = "같은 초안"
        show()
        compose.runOnIdle { voice.toggleListening() }
        compose.onNodeWithTag("composer-voice-send").performClick()
        compose.runOnIdle { session = "room:b" }
        compose.runOnIdle { voice.onSpeechIntentSpoken(Activity.RESULT_OK, "이전 방") }
        compose.waitForIdle()
        assertTrue(sent.isEmpty())
        assertTrue(emitted.isEmpty())
        assertEquals("같은 초안", draft)
    }

    @Test
    fun pendingEchoCannotAuthorizeAnotherRoomWithTheSameText() {
        deferEdit = true
        draft = "초안"
        show()
        compose.runOnIdle { voice.toggleListening() }
        compose.onNodeWithTag("composer-voice-send").performClick()
        compose.runOnIdle { voice.onSpeechIntentSpoken(Activity.RESULT_OK, "최종") }
        compose.runOnIdle {
            session = "room:b"
            draft = emitted.single()
        }
        compose.waitForIdle()
        assertTrue(sent.isEmpty())
        compose.onNodeWithTag("composer-primary-action").performClick()
        assertEquals(listOf("초안 최종"), sent)
    }

    @Test
    fun delayedDraftEchoNeverSendsTheOldText() {
        deferEdit = true
        draft = "수정 전"
        show()
        compose.runOnIdle { voice.toggleListening() }
        compose.onNodeWithTag("composer-voice-send").performClick()
        compose.runOnIdle { voice.onSpeechIntentSpoken(Activity.RESULT_OK, "최종") }
        compose.onNodeWithTag("composer-primary-action").assertDoesNotExist()
        compose.runOnIdle {
            assertTrue(sent.isEmpty())
            draft = emitted.single()
        }
        compose.waitForIdle()
        assertEquals(listOf("수정 전 최종"), sent)
    }

    @Test
    fun speechServiceDoesNotWritePartialTextAndWaitsForFinalResult() {
        backend = AndroidSpeechBackend.NETWORK_SERVICE
        draft = "최초"
        show()
        compose.runOnIdle { voice.toggleListening() }
        shadowOf(Looper.getMainLooper()).idle()
        val engine = shadowOf(ShadowSpeechRecognizer.getLatestSpeechRecognizer())
        fun transcript(text: String) = Bundle().apply {
            putStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION, arrayListOf(text))
        }
        compose.runOnIdle { engine.triggerOnPartialResults(transcript("부분")) }
        assertEquals("최초", draft)
        assertTrue(emitted.isEmpty())
        compose.onNodeWithTag("composer-voice-send").performClick()
        compose.onNodeWithTag("composer-voice-finishing").assertIsDisplayed()
        compose.runOnIdle { engine.triggerOnResults(transcript("최종")) }
        compose.waitForIdle()
        assertEquals(listOf("최초 최종"), sent)
        assertTrue(engine.isDestroyed)
    }

    @Test
    fun timeoutAndEmptyResultNeverSendDraft() {
        draft = "초안"
        voice.toggleListening()
        voice.finishDictation(send = true)
        voice.expireFinish()
        assertTrue(voice.state is VoiceInputState.Error)
        voice.onSpeechIntentSpoken(Activity.RESULT_OK, "늦은 결과")
        voice.toggleListening()
        voice.finishDictation(send = true)
        voice.onSpeechIntentSpoken(Activity.RESULT_OK, " ")
        assertTrue(emitted.isEmpty())
        assertNull(voice.pendingSend)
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
    fun disabledVoiceTriggerTapCannotStartRecording() {
        enabled = false
        draft = "잠긴 초안"
        show()
        compose.onNodeWithTag("composer-voice-trigger").assertIsDisplayed().performTouchInput { click() }
        compose.waitForIdle()
        compose.runOnIdle {
            assertEquals(0, speechLaunches)
            assertEquals(VoiceInputState.Idle(), voice.state)
            assertEquals("잠긴 초안", draft)
            assertTrue(emitted.isEmpty())
        }
        compose.onNodeWithTag("composer-voice-cancel").assertDoesNotExist()
        compose.onNodeWithTag("composer-voice-stop").assertDoesNotExist()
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
