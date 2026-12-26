package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.FollowupSuggestion
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import java.io.File
import java.io.FileOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h720dp-xhdpi")
class ComposerFollowupsTest {
    @get:Rule
    val compose = createComposeRule()

    private val suggestions = listOf(
        FollowupSuggestion(prompt = "회귀 테스트를 돌려줘", label = "회귀 테스트 실행"),
        FollowupSuggestion(prompt = "변경 요약해줘"),
        FollowupSuggestion(prompt = "PR 본문 초안을 써줘"),
    )

    @Test
    fun insertButtonFillsDraftWithoutSendingAndTouchTargetsAreAtLeast48dp() {
        var text by mutableStateOf("")
        var sendCount = 0
        var followupSendCount = 0

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                UnifiedChatComposer(
                    value = text,
                    placeholder = "메시지 보내기",
                    canSend = text.isNotBlank(),
                    isSending = false,
                    onEdit = { text = it },
                    onSend = { sendCount++ },
                    followupSuggestions = suggestions,
                    followupItemId = "fu-1",
                    followupsSendOnClick = false,
                    onSendFollowup = { followupSendCount++ },
                )
            }
        }

        compose.onNodeWithTag("composer-followup-hint").assertIsDisplayed()
        compose.onNodeWithText("회귀 테스트 실행").assertIsDisplayed()
        val cycleBounds = compose.onNodeWithTag("composer-followup-cycle").assertIsDisplayed().getUnclippedBoundsInRoot()
        val insertBounds = compose.onNodeWithTag("composer-followup-insert").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("cycle height ${cycleBounds.bottom - cycleBounds.top} < 48.dp", (cycleBounds.bottom - cycleBounds.top) >= 48.dp)
        assertTrue("insert height ${insertBounds.bottom - insertBounds.top} < 48.dp", (insertBounds.bottom - insertBounds.top) >= 48.dp)
        val insertDesc = compose.onNodeWithTag("composer-followup-insert")
            .fetchSemanticsNode().config[SemanticsProperties.ContentDescription].joinToString()
        assertTrue(insertDesc.contains("회귀 테스트를 돌려줘"))

        compose.onNodeWithTag("composer-followup-cycle").performClick()
        compose.onNodeWithText("2/3").assertIsDisplayed()
        compose.onNodeWithText("변경 요약해줘").assertIsDisplayed()

        compose.onNodeWithTag("composer-followup-insert").performClick()
        assertEquals("변경 요약해줘", text)
        assertEquals(0, sendCount)
        assertEquals(0, followupSendCount)
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)
    }

    @OptIn(ExperimentalTestApi::class)
    @Test
    fun keyboardTabAlwaysInsertsEvenWhenSendOnClickEnabledAndButtonSendsOnlyWhenEnabled() {
        var text by mutableStateOf("")
        val directSent = mutableListOf<String>()

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                UnifiedChatComposer(
                    value = text,
                    placeholder = "메시지 보내기",
                    canSend = text.isNotBlank(),
                    isSending = false,
                    onEdit = { text = it },
                    onSend = {},
                    followupSuggestions = suggestions,
                    followupItemId = "fu-2",
                    followupsSendOnClick = true,
                    onSendFollowup = { directSent += it },
                )
            }
        }

        compose.onNodeWithTag("composer-input").performClick()
        compose.onNodeWithTag("composer-input").performKeyInput { pressKey(Key.Enter) }
        assertTrue(directSent.isEmpty())
        assertEquals("", text)

        compose.onNodeWithTag("composer-input").performKeyInput { pressKey(Key.DirectionDown) }
        compose.waitForIdle()
        compose.onNodeWithText("2/3").assertIsDisplayed()

        compose.onNodeWithTag("composer-input").performKeyInput { pressKey(Key.Tab) }
        compose.waitForIdle()
        assertEquals("변경 요약해줘", text)
        assertTrue(directSent.isEmpty())

        compose.runOnIdle { text = "" }
        compose.waitForIdle()
        compose.onNodeWithTag("composer-followup-insert").performClick()
        assertEquals(listOf("변경 요약해줘"), directSent)
    }

    @OptIn(ExperimentalTestApi::class)
    @Test
    fun hiddenWhenRunningDraftNonEmptyEmptySuggestionsOrDismissedByEscape() {
        var text by mutableStateOf("")
        var running by mutableStateOf(false)
        var items by mutableStateOf(suggestions)

        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                UnifiedChatComposer(
                    value = text,
                    placeholder = "메시지 보내기",
                    canSend = text.isNotBlank(),
                    isSending = false,
                    isRunning = running,
                    onEdit = { text = it },
                    onSend = {},
                    followupSuggestions = items,
                    followupItemId = "fu-3",
                )
            }
        }

        compose.onNodeWithTag("composer-followup-bar").assertIsDisplayed()
        compose.runOnIdle { running = true }
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)
        compose.runOnIdle { running = false; text = "직접 입력" }
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)
        compose.runOnIdle { text = ""; items = emptyList() }
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)
        compose.runOnIdle { items = suggestions }
        compose.onNodeWithTag("composer-followup-bar").assertIsDisplayed()
        compose.onNodeWithTag("composer-input").performClick()
        compose.onNodeWithTag("composer-input").performKeyInput { pressKey(Key.Escape) }
        compose.waitForIdle()
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h520dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun captureFollowupsAt320dpLightAndDark() {
        var darkTheme by mutableStateOf(false)
        var hostView: View? = null
        val outDir = File("build/reports/screenshots/composer-followups")

        compose.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                hostView = LocalView.current
                Box(
                    modifier = Modifier
                        .background(AgentFlowTokens.colors.bg)
                        .padding(AgentFlowSpacing.s3u),
                ) {
                    UnifiedChatComposer(
                        value = "",
                        placeholder = "메시지 보내기",
                        canSend = false,
                        isSending = false,
                        onEdit = {},
                        onSend = {},
                        followupSuggestions = suggestions,
                        followupItemId = "fu-cap",
                    )
                }
            }
        }
        savePng(renderView { hostView }, File(outDir, "followups-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        compose.waitForIdle()
        savePng(renderView { hostView }, File(outDir, "followups-dark-320.png"))
    }

    private fun renderView(provider: () -> View?): Bitmap {
        compose.waitForIdle()
        return compose.runOnIdle {
            val v = requireNotNull(provider())
            val width = v.width.takeIf { it > 0 } ?: v.measuredWidth
            val height = v.height.takeIf { it > 0 } ?: v.measuredHeight
            assertTrue(width > 0 && height > 0)
            val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            v.draw(Canvas(bitmap))
            bitmap
        }
    }

    private fun savePng(bitmap: Bitmap, outFile: File) {
        outFile.parentFile?.mkdirs()
        FileOutputStream(outFile).use { stream ->
            assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream))
        }
        assertTrue(outFile.exists() && outFile.length() > 0L)
        bitmap.recycle()
    }
}
