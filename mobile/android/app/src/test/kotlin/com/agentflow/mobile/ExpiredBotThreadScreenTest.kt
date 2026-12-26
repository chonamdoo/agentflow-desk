package com.agentflow.mobile

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.ui.screens.ExpiredBotThreadScreen
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class ExpiredBotThreadScreenTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun revokedDeviceSeesReasonAndReconnectWithoutComposer() {
        val calls = mutableListOf<String>()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ExpiredBotThreadScreen(onBack = { calls += "back" }, onReconnect = { calls += "reconnect" })
            }
        }
        compose.onNodeWithText(NaraReconnectionCopy.COMPOSER_CLEARED).assertIsDisplayed()
        compose.onAllNodes(hasSetTextAction()).assertCountEquals(0)
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        compose.onNodeWithText("봇").performClick()
        compose.runOnIdle { assertEquals(listOf("reconnect", "back"), calls) }
    }
}
