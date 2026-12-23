package com.agentflow.mobile

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.ui.screens.SessionCompactAction
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
class SessionCompactConfirmationTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun saysThatWaitingMessagesAreSentAfterCompacting() {
        var compactions = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                SessionCompactAction(
                    enabled = true,
                    isCompacting = false,
                    noticeMessage = null,
                    errorMessage = null,
                    onCompact = { compactions += 1 },
                )
            }
        }
        compose.onNodeWithTag("project-session-compact-button").performClick()
        compose.onNodeWithText("실행 중이었다면 줄 선 말을 압축한 뒤 차례로 보냅니다.", substring = true).assertIsDisplayed()
        compose.onNodeWithText("취소").performClick()
        compose.runOnIdle { assertEquals(0, compactions) }

        compose.onNodeWithTag("project-session-compact-button").performClick()
        compose.onNodeWithText("압축 실행").performClick()
        compose.runOnIdle { assertEquals(1, compactions) }
    }
}
