package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.WaitingKind
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalReadFailureKind
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.screens.BoardScreen
import com.agentflow.mobile.ui.screens.titleKo
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ApprovalEmptyErrorParityTest {
    @get:Rule
    val composeRule = createComposeRule()

    private fun host() = HostProfile(
        id = "host-811",
        displayName = "Studio Mac",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
    )

    private fun emptySnapshot() = DeskSnapshot(
        serverVersion = "0.8.0",
        generatedAt = "2026-12-14T00:00:00Z",
        estop = EstopState(active = false),
        bots = emptyList(),
        approvals = emptyList(),
        rooms = emptyList(),
        boardCards = emptyList(),
        notifications = emptyList(),
        evidence = emptyList(),
        orchestratorSessionId = null,
        approvalFeedState = ApprovalFeedState.Loaded(emptyList()),
    )

    @Test
    fun boardScreenHidesStoredApprovalCardsUntilApprovalFeedIsAuthoritativeAgain() {
        val phase = mutableStateOf(0)
        val task = BoardCard("cached-run", "저장된 작업", "", CardState.BLOCKED, WaitingKind.CI, runId = "run")
        val approval = BoardCard(
            "cached-approval",
            "저장된 승인 요청",
            "",
            CardState.NEEDS_YOU,
            WaitingKind.HUMAN,
            approvalId = "apr-stale",
        )
        val feedError = ApprovalFeedState.Error(ApprovalReadFailureKind.OFFLINE, "Failed to connect")
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = HomeUiState(
                            activeHost = host(),
                            snapshot = emptySnapshot().copy(
                                boardCards = if (phase.value == 3) listOf(task) else listOf(approval, task),
                                approvalFeedState = if (phase.value >= 2) ApprovalFeedState.Loaded(emptyList()) else feedError,
                            ),
                            errorMessage = if (phase.value == 0) "Failed to connect to /127.0.0.1:19122" else null,
                            connectionLost = phase.value < 2,
                            isLoading = phase.value == 1,
                        ),
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = { phase.value = 1 },
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.onAllNodesWithText("저장된 승인 요청").assertCountEquals(0)
        composeRule.onNodeWithText("저장된 작업").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("다시 시도").performClick()
        composeRule.onNodeWithText("확인 목록을 불러오는 중입니다.").assertIsDisplayed()
        composeRule.onAllNodesWithText(ApprovalReadFailureKind.OFFLINE.titleKo()).assertCountEquals(0)
        composeRule.onAllNodesWithText("저장된 승인 요청").assertCountEquals(0)
        composeRule.onNodeWithText("승인 요청은 최신 상태를 받은 뒤 다시 표시합니다.").performScrollTo().assertIsDisplayed()
        phase.value = 2
        composeRule.onNodeWithText("저장된 승인 요청").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("승인 요청은 최신 상태를 받은 뒤 다시 표시합니다.").assertCountEquals(0)
        phase.value = 3
        composeRule.onAllNodesWithText("저장된 승인 요청").assertCountEquals(0)
        composeRule.onNodeWithText("저장된 작업").performScrollTo().assertIsDisplayed()
    }
}
