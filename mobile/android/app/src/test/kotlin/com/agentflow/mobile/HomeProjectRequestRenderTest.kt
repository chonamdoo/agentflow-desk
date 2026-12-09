package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HomeProjectCandidate
import com.agentflow.mobile.core.model.HomeProjectRequestUiState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.screens.BriefingScreen
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class HomeProjectRequestRenderTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun loadedHome(): HomeUiState =
        HomeUiState(
            activeHost = HostProfile(
                id = "host-1",
                displayName = "Test Desk",
                baseUrl = "http://127.0.0.1:41234",
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = "mobile:owner",
            ),
            snapshot = DeskSnapshot(
                serverVersion = "0.7.12",
                generatedAt = "2026-12-09T00:00:00Z",
                estop = EstopState(active = false),
                bots = emptyList(),
                approvals = emptyList(),
                rooms = emptyList(),
                boardCards = emptyList(),
                notifications = emptyList(),
                evidence = emptyList(),
                orchestratorSessionId = "sess-orch-1",
            ),
        )

    private val sampleProjects = listOf(
        RegisteredProject(projectId = "p-alpha-1", name = "Alpha"),
        RegisteredProject(projectId = "p-beta-2", name = "Beta"),
    )

    @Test
    fun pickerClearAmbiguityDeliveredAndErrorStatesRenderAndDispatchCallbacks() {
        var clearedTo: String? = "unset"
        var confirmedCandidate: HomeProjectCandidate? = null
        var openedSession: Triple<String, String, String>? = null
        var dismissedCount = 0
        var darkTheme by mutableStateOf(true)
        var screenState by mutableStateOf(
            BriefingUiState(
                sessionId = "sess-orch-1",
                selectedProjectId = "p-alpha-1",
                projectRequestState = HomeProjectRequestUiState.Ambiguous(
                    bindingId = "bind-1",
                    reason = "multiple_matches",
                    content = "상태 점검",
                    candidates = persistentListOf(
                        HomeProjectCandidate("p-alpha-1", "Alpha Core", "epoch-1"),
                        HomeProjectCandidate("p-alpha-2", "Alpha Web", "epoch-1"),
                    ),
                ),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(modifier = Modifier.width(360.dp)) {
                    BriefingScreen(
                        home = loadedHome(),
                        state = screenState,
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_733_700_000_000L,
                        onEdit = {},
                        onSend = {},
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = "mobile:owner",
                        projects = sampleProjects,
                        onSelectProjectTarget = { clearedTo = it },
                        onConfirmProjectCandidate = { confirmedCandidate = it },
                        onDismissProjectRequestCard = { dismissedCount += 1 },
                        onOpenProjectSession = { p, n, s -> openedSession = Triple(p, n, s) },
                    )
                }
            }
        }

        composeRule.onNodeWithTag("home-project-target-picker").assertIsDisplayed()
        composeRule.onNodeWithTag("home-project-target-clear").assertIsDisplayed().performClick()
        assertEquals(null, clearedTo)

        composeRule.onNodeWithTag("home-project-ambiguity-card").assertIsDisplayed()
        composeRule.onNodeWithTag("home-project-ambiguity-candidates").assertIsDisplayed()
        composeRule.onNodeWithTag("home-project-candidate-p-alpha-1").performClick()
        assertEquals("p-alpha-1", confirmedCandidate?.projectId)
        composeRule.onNodeWithContentDescription("선택 취소").performClick()
        assertEquals(1, dismissedCount)
        composeRule.onAllNodesWithTag("home-project-request-delivered").assertCountEquals(0)
        composeRule.onAllNodesWithTag("home-project-request-error").assertCountEquals(0)

        composeRule.mainClock.autoAdvance = true
        screenState = BriefingUiState(
            sessionId = "sess-orch-1",
            projectRequestState = HomeProjectRequestUiState.Sending(
                targetLabel = "Alpha",
                content = "전달 중 점검",
            ),
        )
        composeRule.mainClock.advanceTimeByFrame()
        composeRule.onNodeWithTag("home-project-request-sending").assertIsDisplayed()

        screenState = BriefingUiState(
            sessionId = "sess-orch-1",
            projectRequestState = HomeProjectRequestUiState.Ambiguous(
                bindingId = "bind-2",
                reason = "no_match",
                content = "없음 점검",
                candidates = emptyList(),
                error = "프로젝트 상태가 바뀌어 요청을 전달하지 못했어요. 목록을 확인한 뒤 다시 시도해 주세요.",
            ),
        )
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-project-ambiguity-error").assertIsDisplayed()
        composeRule.onNodeWithText("선택할 수 있는 활성 프로젝트가 없어요. 먼저 프로젝트를 추가해 주세요.").assertIsDisplayed()

        darkTheme = false
        screenState = BriefingUiState(
            sessionId = "sess-orch-1",
            projectRequestState = HomeProjectRequestUiState.Delivered(
                bindingId = "bind-1",
                projectId = "p-alpha-1",
                projectName = "Alpha Core",
                sessionId = "sess-pm-1",
                content = "상태 점검",
            ),
        )
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("home-project-request-delivered").assertIsDisplayed()
        composeRule.onNodeWithTag("home-project-open-session").performClick()
        assertEquals(Triple("p-alpha-1", "Alpha Core", "sess-pm-1"), openedSession)
        composeRule.onNodeWithContentDescription("결과 닫기").performClick()
        assertEquals(2, dismissedCount)

        darkTheme = true
        screenState = BriefingUiState(
            sessionId = "sess-orch-1",
            projectRequestState = HomeProjectRequestUiState.Error(
                targetLabel = "Beta",
                content = "상태 점검",
                message = "일시정지 해제 후 다시 시도하세요.",
            ),
        )
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("home-project-request-error").assertIsDisplayed()
        composeRule.onNodeWithText("일시정지 해제 후 다시 시도하세요.", substring = true).assertIsDisplayed()
        composeRule.onNodeWithContentDescription("오류 닫기").performClick()
        assertEquals(3, dismissedCount)
    }
}
