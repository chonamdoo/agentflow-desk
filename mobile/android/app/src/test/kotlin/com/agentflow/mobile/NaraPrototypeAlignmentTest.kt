package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.components.nara.NaraRadioCircle
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDockMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.shellUiState
import com.agentflow.mobile.ui.buildTopLevelTabSpecs
import com.agentflow.mobile.ui.screens.BoardScreen
import com.agentflow.mobile.ui.screens.ProjectListHeader
import com.agentflow.mobile.ui.screens.recentDrawerSessions
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class NaraPrototypeAlignmentTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun floatingTabCapsuleHasSixDpInsetAroundSelectedPill() {
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(120.dp)) {
                    AgentFlowTabBar(
                        tabs = buildTopLevelTabSpecs(pendingConfirmCount = 2),
                        selectedIndex = 1,
                        onSelect = {},
                    )
                }
            }
        }
        val capsule = compose.onNodeWithTag("agentflow-tab-capsule").assertIsDisplayed().getUnclippedBoundsInRoot()
        val selected = compose.onNodeWithTag("agentflow-tab-item-selected").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertEquals(AgentFlowDockMetrics.capsulePadding.value, (selected.top - capsule.top).value, 1f)
        assertEquals(AgentFlowDockMetrics.capsulePadding.value, (capsule.bottom - selected.bottom).value, 1f)
        assertEquals(52f, (selected.bottom - selected.top).value, 1f)
        compose.onNodeWithText("2", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    fun confirmTabShowsDrawerTitleFilterAndOpensRadioSheet() {
        var drawerOpened = 0
        var selectedFilter = BoardFilter.ALL
        val host = HostProfile(
            id = "h1",
            displayName = "desk",
            baseUrl = "https://desk.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        val snapshot = DeskSnapshot(
            serverVersion = "1",
            generatedAt = "2026-12-28T00:00:00Z",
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
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BoardScreen(
                        state = HomeUiState(activeHost = host, snapshot = snapshot, filter = selectedFilter),
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onSelectFilter = { selectedFilter = it },
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = {},
                        onOpenPairing = {},
                        onOpenDrawer = { drawerOpened += 1 },
                    )
                }
            }
        }
        compose.onNodeWithText("확인").assertIsDisplayed()
        compose.onAllNodesWithText("확인 0").assertCountEquals(0)
        compose.onNodeWithTag("board-drawer-button").assertIsDisplayed().performClick()
        assertEquals(1, drawerOpened)
        compose.onNodeWithTag("board-filter-button").assertIsDisplayed().performClick()
        compose.onNodeWithText("필터").assertIsDisplayed()
        compose.onNodeWithTag("board-filter-option-human").assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertEquals(BoardFilter.HUMAN, selectedFilter)
    }

    @Test
    fun projectListHeaderShowsSingleSearchRowWithDrawerAndAdd() {
        var added = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(100.dp)) {
                    ProjectListHeader(
                        onOpenDrawer = {},
                        query = "",
                        onQueryChange = {},
                        onAdd = { added += 1 },
                        addEnabled = true,
                    )
                }
            }
        }
        compose.onNodeWithTag("project-drawer-button").assertIsDisplayed()
        compose.onNodeWithContentDescription("프로젝트 검색").assertIsDisplayed()
        compose.onNodeWithTag("project-header-add-button").assertIsDisplayed().performClick()
        compose.onAllNodesWithText("필터 및 작업").assertCountEquals(0)
        assertEquals(1, added)
    }

    @Test
    fun orchestratorInternalSessionNameIsHiddenAndEmptySessionExcluded() {
        val emptyInternal = ProjectSessionSummary(
            sessionId = "orch-empty",
            projectId = "",
            title = "orchestrator session",
            status = "idle",
            role = "orchestrator",
            updatedAtEpochMs = 0L,
        )
        val activeInternal = ProjectSessionSummary(
            sessionId = "orch-active",
            projectId = "",
            title = "orchestrator session",
            status = "idle",
            role = "orchestrator",
            updatedAtEpochMs = 1000L,
        )
        val userNamed = ProjectSessionSummary(
            sessionId = "user-1",
            projectId = "p1",
            title = "orchestrator session",
            status = "idle",
            role = "agent",
            updatedAtEpochMs = 2000L,
        )
        assertTrue(emptyInternal.isEmptyInternalOrchestrator)
        assertEquals("총괄 대화", activeInternal.displayTitle)
        assertEquals("orchestrator session", userNamed.displayTitle)
        val shown = recentDrawerSessions(
            projects = listOf(RegisteredProject("p1", "Desk")),
            projectlessSessions = listOf(emptyInternal, activeInternal),
        )
        assertEquals(listOf("orch-active"), shown.map { it.second.sessionId })
    }

    @Test
    fun secondDepthScreensHideBottomTabs() {
        assertTrue(shellUiState(AppDestination.Home, 0).showsTabs(tablet = false, splitProjects = false))
        assertTrue(shellUiState(AppDestination.Approvals, 0).showsTabs(tablet = false, splitProjects = false))
        assertTrue(shellUiState(AppDestination.Projects(), 0).showsTabs(tablet = false, splitProjects = false))
        assertFalse(shellUiState(AppDestination.Projects(), 0, projectDetail = true).showsTabs(tablet = false, splitProjects = false))
        assertFalse(shellUiState(AppDestination.Search(), 0).showsTabs(tablet = false, splitProjects = false))
        assertFalse(shellUiState(AppDestination.Settings(), 0).showsTabs(tablet = false, splitProjects = false))
        assertFalse(shellUiState(AppDestination.Notifications, 0).showsTabs(tablet = false, splitProjects = false))
        assertFalse(shellUiState(AppDestination.ProjectSession("s1"), 0).showsTabs(tablet = false, splitProjects = false))
    }

    @Test
    fun radioCircleExposesSelectedTag() {
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                NaraRadioCircle(selected = true)
            }
        }
        compose.onNodeWithTag("nara-radio-circle-selected").assertIsDisplayed()
    }
}
