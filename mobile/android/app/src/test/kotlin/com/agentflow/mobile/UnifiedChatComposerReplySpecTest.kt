package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class UnifiedChatComposerReplySpecTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun composerMeasuresTouchTargetsGapsFocusStateAndTwoFourFiveLineScrollCaps() {
        var darkTheme by mutableStateOf(true)
        var text by mutableStateOf("")
        val focusRequester = FocusRequester()

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(modifier = Modifier.width(360.dp)) {
                    UnifiedChatComposer(
                        value = text,
                        placeholder = "메시지를 입력하세요",
                        canSend = text.isNotBlank(),
                        isSending = false,
                        onEdit = { text = it },
                        onSend = {},
                        onOpenPlus = {},
                        modelTargetId = "sess-1",
                        currentModel = "claude-sonnet",
                        selectedModel = ChatModelOption(
                            accountId = "acc-1",
                            provider = "claude",
                            model = "claude-sonnet",
                            label = "Claude Sonnet",
                        ),
                        showModelPicker = true,
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        focusRequester = focusRequester,
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            val theme = if (isDark) "dark" else "light"
            darkTheme = isDark

            text = "다시 로그인한 다음에\n멈춘 작업을 확인해 줘."
            composeRule.waitForIdle()
            composeRule.runOnIdle { focusRequester.requestFocus() }
            composeRule.waitForIdle()

            val container = composeRule.onNodeWithTag("composer-container").getUnclippedBoundsInRoot()
            val plus = composeRule.onNodeWithTag("composer-plus-button").getUnclippedBoundsInRoot()
            val input = composeRule.onNodeWithTag("composer-input").getUnclippedBoundsInRoot()
            val send = composeRule.onNodeWithTag("composer-primary-action").getUnclippedBoundsInRoot()
            val ctx = composeRule.onNodeWithTag("composer-context-row").getUnclippedBoundsInRoot()
            val mic = composeRule.onNodeWithTag("composer-voice-mic").getUnclippedBoundsInRoot()

            val plusW = (plus.right - plus.left).value
            val plusH = (plus.bottom - plus.top).value
            val sendW = (send.right - send.left).value
            val sendH = (send.bottom - send.top).value
            val micW = (mic.right - mic.left).value
            val micH = (mic.bottom - mic.top).value
            val leftGap = (input.left - plus.right).value
            val rightGap = (send.left - input.right).value
            val twoLineH = (input.bottom - input.top).value

            println("ANDROID_COMPOSER_MEASURE theme=$theme case=2lines containerW=${(container.right - container.left).value} containerH=${(container.bottom - container.top).value} plus=${plusW}x${plusH} send=${sendW}x${sendH} mic=${micW}x${micH} leftGap=$leftGap rightGap=$rightGap inputW=${(input.right - input.left).value} inputH=$twoLineH ctxH=${(ctx.bottom - ctx.top).value}")

            assertEquals(44f, plusW, 0.5f)
            assertEquals(44f, plusH, 0.5f)
            assertEquals(44f, sendW, 0.5f)
            assertEquals(44f, sendH, 0.5f)
            assertEquals(44f, micW, 0.5f)
            assertEquals(44f, micH, 0.5f)
            assertEquals(10f, leftGap, 0.5f)
            assertEquals(10f, rightGap, 0.5f)
            assertEquals(48f, twoLineH, 1.5f)
            assertTrue((container.right - container.left).value <= 333f)

            text = "테스트가 실패한 이유와\n당시 변경을 확인해 줘.\n고칠 파일이 있다면\n경로만 먼저 알려 줘."
            composeRule.waitForIdle()
            val input4 = composeRule.onNodeWithTag("composer-input").getUnclippedBoundsInRoot()
            val fourLineH = (input4.bottom - input4.top).value
            println("ANDROID_COMPOSER_MEASURE theme=$theme case=4lines inputW=${(input4.right - input4.left).value} inputH=$fourLineH")
            assertEquals(96f, fourLineH, 2.0f)

            text = "첫 번째 줄입니다.\n두 번째 줄입니다.\n세 번째 줄입니다.\n네 번째 줄입니다.\n다섯 번째 줄부터 본문만 스크롤합니다.\n여섯 번째 줄입니다."
            composeRule.waitForIdle()
            val input5 = composeRule.onNodeWithTag("composer-input").getUnclippedBoundsInRoot()
            val fiveLineH = (input5.bottom - input5.top).value
            println("ANDROID_COMPOSER_MEASURE theme=$theme case=5lines inputW=${(input5.right - input5.left).value} inputH=$fiveLineH")
            assertEquals(fourLineH, fiveLineH, 1.0f)
            assertTrue("5+ lines must cap at <= 96dp (actual=$fiveLineH)", fiveLineH <= 96.5f)

            composeRule.onNodeWithTag("composer-plus-button").assertIsDisplayed().performClick()
        }
    }
}
