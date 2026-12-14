package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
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
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.BotApprovalDto
import com.agentflow.mobile.core.network.dto.NeedsYouDescriptorDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.screens.BoardScreen
import org.junit.Assert.assertEquals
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
    fun boardScreenRendersAuthoritativeEmptyWithoutFixedTopStopAndKeepsWarmErrorRetryDistinct() {
        var retried = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = HomeUiState(activeHost = host(), snapshot = emptySnapshot()),
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = { retried += 1 },
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText("확인 0").assertIsDisplayed()
        composeRule.onNodeWithText("확인할 항목이 없습니다").assertIsDisplayed()
        composeRule.onAllNodesWithText("정지").assertCountEquals(0)
        assertEquals(0, retried)
    }

    @Test
    fun boardScreenShowsWarmNetworkErrorWithRetryAndNeverCollapsesToEmpty() {
        var retried = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = HomeUiState(
                            activeHost = host(),
                            snapshot = emptySnapshot(),
                            errorMessage = "Failed to connect to /127.0.0.1:19122",
                        ),
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = { retried += 1 },
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText("최신 상태를 받지 못했습니다").assertIsDisplayed()
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed().performClick()
        assertEquals(1, retried)
        composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
    }

    @Test
    fun mapperReadsBotExplanationFieldFromApprovalDto() {
        val dto = BotApprovalDto(
            approvalId = "apr-811",
            botId = "bot-1",
            botName = "PR 리뷰",
            runId = "run-1",
            actionId = "docs.approve",
            actionClass = "write_external",
            descriptor = NeedsYouDescriptorDto(tool = "docs.approve", target = "README.md", actionClass = "write_external"),
            payloadSha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            policyEpoch = 1,
            reversible = true,
            tainted = false,
            status = "pending",
            botExplanation = "README.md 변경을 반영하기 전에 소유자 확인을 요청합니다.",
        )
        val mapped = DeskMappers.mapApproval(dto, null)
        assertEquals("README.md 변경을 반영하기 전에 소유자 확인을 요청합니다.", mapped.botProseNote)
    }
}
