package com.agentflow.mobile

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ConnectionExpiredNotice
import com.agentflow.mobile.ui.screens.ConnectionExpiredScreen
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class ConnectionExpiredScreenTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun revokedDeviceSeesReasonAndReconnectWithoutComposer() {
        val calls = mutableListOf<String>()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ConnectionExpiredScreen(
                    onBack = { calls += "back" },
                    onReconnect = { calls += "reconnect" },
                    backLabel = "봇",
                )
            }
        }
        compose.onNodeWithText("연결이 만료됐어요. 다시 연결해 주세요.").assertIsDisplayed()
        compose.onAllNodes(hasSetTextAction()).assertCountEquals(0)
        compose.onNodeWithText("다시 연결").performClick()
        compose.onNodeWithContentDescription("연결 만료, 다시 연결").performClick()
        compose.onNodeWithText("봇").performClick()
        compose.runOnIdle { assertEquals(listOf("reconnect", "reconnect", "back"), calls) }
    }

    @Test
    fun conversationThatLostItsDraftSaysSo() {
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                ConnectionExpiredScreen(
                    onBack = {},
                    onReconnect = {},
                    message = ConnectionExpiredNotice.DRAFT_LOST_MESSAGE_KO,
                )
            }
        }
        compose.onNodeWithText("연결이 만료됐어요. 쓰던 글은 지워졌어요. 다시 연결한 뒤 써 주세요.").assertIsDisplayed()
        compose.onNodeWithText("연결이 만료됐어요. 다시 연결해 주세요.").assertDoesNotExist()
    }
}
