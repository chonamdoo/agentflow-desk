package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.ui.screens.ProjectSessionComposerLockReason
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.projectSessionLockNoticeText
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xxhdpi")
class C39AppPropagationTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun projectSessionScreenAuthExpiredShowsDirectReconnectActionWithoutRestart() {
        var reconnectClicks = 0
        val state = ProjectSessionUiState(
            sessionId = "s-1",
            projectName = "Alpha Mobile E2E",
            session = ProjectSessionSummary(
                sessionId = "s-1",
                projectId = "p-1",
                title = "Android E2E Session",
                status = "idle",
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    ProjectSessionScreen(
                        state = state,
                        scope = MobileScope.MOBILE_READONLY.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        authExpired = true,
                        isOffline = false,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        onOpenPairing = { reconnectClicks += 1 },
                    )
                }
            }
        }

        composeRule.onNodeWithText(projectSessionLockNoticeText(ProjectSessionComposerLockReason.AUTH_EXPIRED)).assertIsDisplayed()
        composeRule.onAllNodesWithText(projectSessionLockNoticeText(ProjectSessionComposerLockReason.READ_ONLY)).assertCountEquals(0)
        composeRule.onNodeWithText("기기 다시 연결").assertIsDisplayed().performClick()
        assertEquals(1, reconnectClicks)
    }
}
