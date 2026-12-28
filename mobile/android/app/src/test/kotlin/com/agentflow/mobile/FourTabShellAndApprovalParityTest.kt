package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.components.SnackbarTone
import com.agentflow.mobile.core.designsystem.components.dismissTransientSuccessSnackbar
import com.agentflow.mobile.core.designsystem.components.showAgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.ui.screens.BriefingScreen
import kotlin.math.abs
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.BotApprovalDto
import com.agentflow.mobile.core.network.dto.NeedsYouDescriptorDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.components.tabTopBarMinHeight
import com.agentflow.mobile.ui.screens.BoardScreen
import com.agentflow.mobile.ui.screens.ProjectListHeader
import com.agentflow.mobile.ui.screens.ThreadsScreen
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class FourTabShellAndApprovalParityTest {
    @get:Rule
    val composeRule = createComposeRule()

    private fun host() = HostProfile(
        id = "host-1042",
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
    fun boardHeaderShowsGlobalHaltIndicatorOnlyWhenEstopActive() {
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = HomeUiState(activeHost = host(), snapshot = emptySnapshot()),
                        unreadCount = 0,
                        estopActive = true,
                        nowMs = 1_797_077_679_232L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = {},
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("정지 중").assertIsDisplayed()
    }

    @Test
    fun boardScreenLoadingAndColdOfflineErrorNeverCollapseToEmpty() {
        var retryClicks = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = HomeUiState(
                            activeHost = host(),
                            snapshot = null,
                            errorMessage = "failed to connect to 127.0.0.1:19136",
                        ),
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_797_077_679_232L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = { retryClicks++ },
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("확인 목록을 불러오지 못했습니다").assertIsDisplayed()
        composeRule.onNodeWithText("호스트에 연결할 수 없습니다", substring = true).assertIsDisplayed()
        composeRule.onAllNodesWithText("127.0.0.1", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
        composeRule.onNodeWithText("다시 시도").performClick()
        assertEquals(1, retryClicks)
    }

    @Test
    fun mapApprovalParsesServerBotExplanationIntoProseNote() {
        val dto = BotApprovalDto(
            approvalId = "apr-expl-1",
            cardId = "apr:apr-expl-1",
            botId = "bot-1",
            botName = "PR 리뷰",
            runId = "run-1",
            actionId = "docs.update",
            actionClass = "write_external",
            descriptor = NeedsYouDescriptorDto(tool = "docs.update", actionClass = "write_external", target = "README.md"),
            payloadSha256 = "a".repeat(64),
            policyEpoch = 1,
            status = "pending",
            botExplanation = "README.md 변경을 반영하기 전에 소유자 확인을 요청합니다.",
        )
        val mapped = DeskMappers.mapApproval(dto, null)
        assertEquals("README.md 변경을 반영하기 전에 소유자 확인을 요청합니다.", mapped.botProseNote)
    }

    @Test
    fun approvalSnackbarShowsAndAutoDismissesOnSameScreenWhilePreservingErrorAndActionSnackbars() {
        lateinit var hostState: SnackbarHostState
        lateinit var scope: CoroutineScope
        var lastResult: SnackbarResult? = null

        composeRule.setContent {
            hostState = remember { SnackbarHostState() }
            scope = rememberCoroutineScope()
            AgentFlowTheme(darkTheme = false) {
                Scaffold(
                    snackbarHost = { SnackbarHost(hostState = hostState) { AgentFlowSnackbar(it) } },
                ) { _ ->
                    Box(modifier = Modifier.fillMaxSize())
                }
            }
        }

        composeRule.mainClock.autoAdvance = false
        composeRule.runOnIdle {
            scope.launch {
                lastResult = hostState.showAgentFlowSnackbar(
                    message = "접수했습니다",
                    tone = SnackbarTone.SUCCESS,
                    duration = SnackbarDuration.Short,
                )
            }
        }
        composeRule.mainClock.advanceTimeBy(300L)
        val shownClockMs = composeRule.mainClock.currentTime
        composeRule.onNodeWithText("접수했습니다").assertIsDisplayed()

        composeRule.mainClock.advanceTimeBy(3_500L)
        val midClockMs = composeRule.mainClock.currentTime
        assertTrue("Clock must advance >= 3500ms while snackbar stays visible", midClockMs - shownClockMs >= 3_500L)
        composeRule.onNodeWithText("접수했습니다").assertIsDisplayed()

        composeRule.mainClock.advanceTimeBy(1_000L)
        val afterClockMs = composeRule.mainClock.currentTime
        assertTrue("Clock must advance >= 4500ms for Short natural dismissal", afterClockMs - shownClockMs >= 4_500L)
        composeRule.onAllNodesWithText("접수했습니다").assertCountEquals(0)
        assertEquals(SnackbarResult.Dismissed, lastResult)

        var errorResult: SnackbarResult? = null
        composeRule.runOnIdle {
            scope.launch {
                errorResult = hostState.showAgentFlowSnackbar(
                    message = "승인 요청 전송 실패",
                    tone = SnackbarTone.ERROR,
                    actionLabel = "다시 시도",
                    duration = SnackbarDuration.Long,
                )
            }
        }
        composeRule.mainClock.advanceTimeBy(300L)
        composeRule.onNodeWithText("승인 요청 전송 실패").assertIsDisplayed()
        assertEquals(false, hostState.dismissTransientSuccessSnackbar())
        composeRule.mainClock.advanceTimeBy(4_500L)
        composeRule.onNodeWithText("승인 요청 전송 실패").assertIsDisplayed()
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed().performClick()
        composeRule.mainClock.advanceTimeBy(300L)
        assertEquals(SnackbarResult.ActionPerformed, errorResult)

        composeRule.runOnIdle {
            scope.launch {
                hostState.showAgentFlowSnackbar(
                    message = "접수했습니다",
                    tone = SnackbarTone.SUCCESS,
                    duration = SnackbarDuration.Short,
                )
            }
        }
        composeRule.mainClock.advanceTimeBy(300L)
        composeRule.onNodeWithText("접수했습니다").assertIsDisplayed()
        assertEquals(true, hostState.dismissTransientSuccessSnackbar())
        composeRule.mainClock.advanceTimeBy(300L)
        composeRule.onAllNodesWithText("접수했습니다").assertCountEquals(0)
    }

    @Test
    fun boardScreenTopBarMatchesHomeTopChromeAndHeaderButtonsShareSize() {
        var showBoard by mutableStateOf(false)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    if (showBoard) {
                        BoardScreen(
                            state = HomeUiState(activeHost = host(), snapshot = emptySnapshot()),
                            unreadCount = 0,
                            estopActive = false,
                            nowMs = 1_797_077_679_232L,
                            onSelectFilter = {},
                            onOpenSettings = {},
                            onOpenNotifications = {},
                            onOpenHalt = {},
                            onOpenCard = {},
                            onRetry = {},
                            onOpenPairing = {},
                        )
                    } else {
                        BriefingScreen(
                            home = HomeUiState(activeHost = host(), snapshot = emptySnapshot()),
                            state = BriefingUiState(),
                            unreadCount = 0,
                            pendingConfirmCount = 0,
                            estopActive = false,
                            nowMs = 1_797_077_679_232L,
                            onEdit = {},
                            onSend = {},
                            onRetry = {},
                            onOpenSettings = {},
                            onOpenNotifications = {},
                            onOpenHalt = {},
                            onOpenPairing = {},
                            onOpenApprovals = {},
                        )
                    }
                }
            }
        }
        composeRule.waitForIdle()
        val homeBar = composeRule.onNodeWithTag("home-top-chrome").assertIsDisplayed().getUnclippedBoundsInRoot()
        val expectedHeight = tabTopBarMinHeight(360, 740).value
        assertTrue(abs(homeBar.top.value) <= 0.5f)
        assertTrue(abs((homeBar.bottom - homeBar.top).value - expectedHeight) <= 0.5f)

        composeRule.runOnIdle { showBoard = true }
        composeRule.waitForIdle()
        val boardBar = composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue(abs(boardBar.top.value - homeBar.top.value) <= 0.5f)
        assertTrue(abs((boardBar.bottom - boardBar.top).value - (homeBar.bottom - homeBar.top).value) <= 0.5f)

        val settingsBounds = composeRule.onNodeWithContentDescription("설정").assertIsDisplayed().getUnclippedBoundsInRoot()
        val bellBounds = composeRule.onNodeWithContentDescription("알림함").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue(abs((settingsBounds.right - settingsBounds.left).value - 48f) <= 0.5f)
        assertTrue(abs((settingsBounds.bottom - settingsBounds.top).value - 48f) <= 0.5f)
        assertTrue(abs((bellBounds.right - bellBounds.left).value - (settingsBounds.right - settingsBounds.left).value) <= 0.5f)
        assertTrue(abs((bellBounds.bottom - bellBounds.top).value - (settingsBounds.bottom - settingsBounds.top).value) <= 0.5f)
    }

    @Test
    fun projectListHeaderMatchesCompact62dpTopBarHeight() {
        var step by mutableStateOf(0)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    when (step) {
                        0 -> BriefingScreen(
                            home = HomeUiState(activeHost = host(), snapshot = emptySnapshot()),
                            state = BriefingUiState(),
                            unreadCount = 0,
                            pendingConfirmCount = 0,
                            estopActive = false,
                            nowMs = 1_797_077_679_232L,
                            onEdit = {},
                            onSend = {},
                            onRetry = {},
                            onOpenSettings = {},
                            onOpenNotifications = {},
                            onOpenHalt = {},
                            onOpenPairing = {},
                            onOpenApprovals = {},
                        )
                        1 -> BoardScreen(
                            state = HomeUiState(activeHost = host(), snapshot = emptySnapshot()),
                            unreadCount = 0,
                            estopActive = false,
                            nowMs = 1_797_077_679_232L,
                            onSelectFilter = {},
                            onOpenSettings = {},
                            onOpenNotifications = {},
                            onOpenHalt = {},
                            onOpenCard = {},
                            onRetry = {},
                            onOpenPairing = {},
                        )
                        else -> ProjectListHeader(onOpenDrawer = {})
                    }
                }
            }
        }
        composeRule.waitForIdle()
        val expectedHeight = 62f
        val homeBar = composeRule.onNodeWithTag("home-top-chrome").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue(abs((homeBar.bottom - homeBar.top).value - expectedHeight) <= 0.5f)

        composeRule.runOnIdle { step = 1 }
        composeRule.waitForIdle()
        val boardBar = composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue(abs((boardBar.bottom - boardBar.top).value - expectedHeight) <= 0.5f)

        composeRule.runOnIdle { step = 2 }
        composeRule.waitForIdle()
        val projectBar = composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue(abs(projectBar.top.value) <= 0.5f)
        assertTrue(abs((projectBar.bottom - projectBar.top).value - expectedHeight) <= 0.5f)
    }
}
