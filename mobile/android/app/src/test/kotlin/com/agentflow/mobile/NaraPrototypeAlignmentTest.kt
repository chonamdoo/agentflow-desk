package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.semantics.SemanticsActions
import com.agentflow.mobile.ui.components.LocalMobileMenu
import com.agentflow.mobile.ui.components.MobileMenuActions
import com.agentflow.mobile.ui.components.MobileMenuDrawer
import com.agentflow.mobile.ui.components.NaraResponsiveNavPane
import kotlinx.collections.immutable.toPersistentList
import kotlinx.coroutines.flow.emptyFlow
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.components.nara.NaraRadioCircle
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDockMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.InboxItemDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.shellUiState
import com.agentflow.mobile.ui.buildTopLevelTabSpecs
import com.agentflow.mobile.ui.components.ActivityDrawerHost
import com.agentflow.mobile.ui.screens.BoardScreen
import com.agentflow.mobile.ui.screens.MobileQuickMenuSheet
import com.agentflow.mobile.ui.screens.ProjectListHeader
import com.agentflow.mobile.ui.screens.SettingsIndex
import com.agentflow.mobile.ui.screens.recentDrawerSessions
import com.agentflow.mobile.ui.screens.visiblePendingConfirmCount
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
        val pill = compose.onNodeWithTag("agentflow-tab-pill-selected", useUnmergedTree = true).assertIsDisplayed().getUnclippedBoundsInRoot()
        assertEquals(AgentFlowDockMetrics.capsulePadding.value, (selected.top - capsule.top).value, 1f)
        assertEquals(AgentFlowDockMetrics.capsulePadding.value, (capsule.bottom - selected.bottom).value, 1f)
        assertEquals(53f, (selected.bottom - selected.top).value, 1f)
        assertEquals(49f, (pill.bottom - pill.top).value, 1f)
        compose.onNodeWithText("2", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithContentDescription("대화").assertIsDisplayed()
        compose.onNodeWithContentDescription("확인").assertIsDisplayed()
        compose.onNodeWithContentDescription("프로젝트").assertIsDisplayed()
        compose.onAllNodesWithText("대화", useUnmergedTree = true).assertCountEquals(0)
        compose.onAllNodesWithText("확인", useUnmergedTree = true).assertCountEquals(0)
        compose.onAllNodesWithText("프로젝트", useUnmergedTree = true).assertCountEquals(0)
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
        listOf("모두", "승인", "질문", "모아 정하기", "머지").forEach { label ->
            compose.onNodeWithText(label).assertIsDisplayed()
        }
        compose.onNodeWithTag("board-filter-option-approval").assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertEquals(BoardFilter.APPROVAL, selectedFilter)
    }

    @Test
    fun confirmTabRendersOpenApprovalAndPrReviewInboxItemsAndFilters() {
        val host = HostProfile(
            id = "h1",
            displayName = "desk",
            baseUrl = "https://desk.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        val nowMs = 1_765_000_000_000L
        val inbox = listOf(
            InboxItemDto(
                id = "qa-inbox-approval-1",
                kind = "approval",
                status = "open",
                notify = "needs_you",
                title = "5%에게 먼저 배포할까요?",
                projectId = "workout-app",
                sessionId = "s1",
            ),
            InboxItemDto(
                id = "qa-inbox-pr-1",
                kind = "pr_review",
                status = "open",
                notify = "needs_you",
                title = "PR #482를 머지할까요?",
                projectId = "workout-app",
                sessionId = "s2",
            ),
        )
        val boardCards = DeskMappers.mapBoard(null, emptyList(), nowMs, inbox = inbox)
        val snapshot = DeskSnapshot(
            serverVersion = "1",
            generatedAt = "2026-12-28T00:00:00Z",
            estop = EstopState(active = false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = boardCards,
            notifications = inbox.map(DeskMappers::mapNotification),
            evidence = emptyList(),
            orchestratorSessionId = null,
            approvalFeedState = ApprovalFeedState.Loaded(emptyList()),
        )
        assertEquals(2, HomeUiState(activeHost = host, snapshot = snapshot).visiblePendingConfirmCount())
        var selectedFilter by mutableStateOf(BoardFilter.ALL)
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BoardScreen(
                        state = HomeUiState(activeHost = host, snapshot = snapshot, filter = selectedFilter),
                        unreadCount = 2,
                        estopActive = false,
                        nowMs = nowMs,
                        onSelectFilter = { selectedFilter = it },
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
        compose.onNodeWithText("지금 정할 것 2").assertIsDisplayed()
        compose.onNodeWithText("5%에게 먼저 배포할까요?").assertIsDisplayed()
        compose.onNodeWithText("PR #482를 머지할까요?").assertIsDisplayed()
        selectedFilter = BoardFilter.MERGE
        compose.waitForIdle()
        compose.onNodeWithText("PR #482를 머지할까요?").assertIsDisplayed()
        compose.onAllNodesWithText("5%에게 먼저 배포할까요?").assertCountEquals(0)
        selectedFilter = BoardFilter.APPROVAL
        compose.waitForIdle()
        compose.onNodeWithText("5%에게 먼저 배포할까요?").assertIsDisplayed()
        compose.onAllNodesWithText("PR #482를 머지할까요?").assertCountEquals(0)
    }

    @Test
    fun drawerRendersLiveBotsInGridAndSettingsShowsTitleAboveSearch() {
        val bots = listOf(
            BotSummary(
                botId = "bot-consent",
                slug = "consent",
                displayName = "동의 확인 봇",
                role = "worker",
                cardState = CardState.IDLE,
                characterState = BotCharacterState.IDLE,
                hueSlot = AgentHueSlot.SLOT_1,
                policyEpoch = 1,
            ),
            BotSummary(
                botId = "bot-deposit",
                slug = "deposit",
                displayName = "입금 봇",
                role = "finance",
                cardState = CardState.IDLE,
                characterState = BotCharacterState.IDLE,
                hueSlot = AgentHueSlot.SLOT_2,
                policyEpoch = 1,
            ),
        )
        var openedBot: String? = null
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                ActivityDrawerHost(blocked = false) {
                    MobileQuickMenuSheet(
                        projects = emptyList(),
                        bots = bots,
                        onSelectBot = { openedBot = it },
                        onOpenApprovals = {},
                        onSearch = {},
                        onSession = { _, _ -> },
                        onOpenBots = {},
                        onSelect = {},
                        disabled = false,
                        unreadCount = 0,
                        pendingQaCount = 0,
                        estopActive = false,
                        onDismiss = {},
                        onOpenProjects = {},
                        onOpenQaList = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenSettings = {},
                        onOpenPairing = {},
                    )
                }
            }
        }
        compose.onNodeWithTag("drawer-bot-item-bot-consent").performScrollTo().assertIsDisplayed().performClick()
        assertEquals("bot-consent", openedBot)
        compose.onNodeWithText("동의 확인 봇").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("입금 봇").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("drawer-new-bot-button").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun settingsIndexRendersTitleHeaderAboveSearchField() {
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    SettingsIndex(
                        query = "",
                        update = {},
                        onClose = {},
                        open = {},
                    )
                }
            }
        }
        val titleBounds = compose.onNodeWithText("설정").assertIsDisplayed().getUnclippedBoundsInRoot()
        val searchBounds = compose.onNodeWithContentDescription("설정 검색").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("Settings title must appear above search input", titleBounds.bottom <= searchBounds.top + 8.dp)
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

    @Test
    @Config(sdk = [34], qualifiers = "w568dp-h320dp-xhdpi")
    fun drawerFixesHeaderAndSettingsWithSingleScrollInCompactLandscapeAndLargeFont() {
        val longProjects = (1..20).map { idx ->
            RegisteredProject(
                projectId = "p-$idx",
                name = "아주 긴 한글 프로젝트 이름 테스트 항목 번호 $idx",
            )
        }
        compose.setContent {
            val baseDensity = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(baseDensity.density, fontScale = 1.5f)) {
                AgentFlowTheme(darkTheme = true) {
                    ActivityDrawerHost(blocked = false) {
                        CompositionLocalProvider(
                            LocalMobileMenu provides MobileMenuActions(
                                host = null,
                                onUsage = {},
                                onScope = {},
                                onBots = {},
                                onSchedule = {},
                                onOperations = {},
                                onProjectTool = {},
                                onSettingsTool = {},
                                readLimits = { emptyFlow() },
                            ),
                        ) {
                            MobileQuickMenuSheet(
                                projects = longProjects,
                                bots = emptyList(),
                                onOpenApprovals = {},
                                onSearch = {},
                                onSession = { _, _ -> },
                                onOpenBots = {},
                                onSelect = {},
                                disabled = false,
                                unreadCount = 0,
                                pendingQaCount = 0,
                                estopActive = false,
                                onDismiss = {},
                                onOpenProjects = {},
                                onOpenQaList = {},
                                onOpenNotifications = {},
                                onOpenHalt = {},
                                onOpenSettings = {},
                                onOpenPairing = {},
                            )
                        }
                    }
                }
            }
        }
        val headerBefore = compose.onNodeWithTag("drawer-fixed-header").assertIsDisplayed().getUnclippedBoundsInRoot()
        val scrollBefore = compose.onNodeWithTag("drawer-scroll-content").assertIsDisplayed().getUnclippedBoundsInRoot()
        val footerBefore = compose.onNodeWithTag("drawer-fixed-settings-footer").assertIsDisplayed().getUnclippedBoundsInRoot()
        compose.onAllNodesWithText("설정").assertCountEquals(1)
        compose.onAllNodesWithText("모두 멈추기").assertCountEquals(0)
        compose.onAllNodesWithTag("drawer-filter-capsules").assertCountEquals(0)
        listOf("정지 중", "연결 끊김", "재연결 필요", "연결됨").forEach { label ->
            compose.onAllNodesWithText(label).assertCountEquals(0)
        }
        assertTrue("scroll area must sit below fixed header", scrollBefore.top >= headerBefore.bottom - 0.5.dp)
        assertTrue("scroll area must sit above fixed settings footer", scrollBefore.bottom <= footerBefore.top + 0.5.dp)

        compose.onNodeWithTag("drawer-scroll-content").performScrollToNode(hasTestTag("drawer-usage-row"))
        compose.onNodeWithTag("drawer-usage-row").assertIsDisplayed()
        compose.waitForIdle()

        val headerAfter = compose.onNodeWithTag("drawer-fixed-header").assertIsDisplayed().getUnclippedBoundsInRoot()
        val footerAfter = compose.onNodeWithTag("drawer-fixed-settings-footer").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertEquals(headerBefore.top.value, headerAfter.top.value, 0.5f)
        assertEquals(headerBefore.bottom.value, headerAfter.bottom.value, 0.5f)
        assertEquals(footerBefore.top.value, footerAfter.top.value, 0.5f)
        assertEquals(footerBefore.bottom.value, footerAfter.bottom.value, 0.5f)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h568dp-xhdpi")
    fun drawerFixesHeaderAndSettingsAt320x568WithEmptyList() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ActivityDrawerHost(blocked = false) {
                    MobileQuickMenuSheet(
                        projects = emptyList(),
                        bots = emptyList(),
                        onOpenApprovals = {},
                        onSearch = {},
                        onSession = { _, _ -> },
                        onOpenBots = {},
                        onSelect = {},
                        disabled = false,
                        unreadCount = 0,
                        pendingQaCount = 0,
                        estopActive = false,
                        onDismiss = {},
                        onOpenProjects = {},
                        onOpenQaList = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenSettings = {},
                        onOpenPairing = {},
                    )
                }
            }
        }
        val header = compose.onNodeWithTag("drawer-fixed-header").assertIsDisplayed().getUnclippedBoundsInRoot()
        val scroll = compose.onNodeWithTag("drawer-scroll-content").assertIsDisplayed().getUnclippedBoundsInRoot()
        val footer = compose.onNodeWithTag("drawer-fixed-settings-footer").assertIsDisplayed().getUnclippedBoundsInRoot()
        compose.onAllNodesWithText("설정").assertCountEquals(1)
        assertTrue(scroll.top >= header.bottom - 0.5.dp)
        assertTrue(scroll.bottom <= footer.top + 0.5.dp)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w800dp-h1024dp-xhdpi")
    fun responsiveNavPaneFixesOnlyHeaderAndSettingsOnTablet() {
        val longProjects = (1..25).map { idx ->
            RegisteredProject(
                projectId = "tp-$idx",
                name = "태블릿 프로젝트 $idx",
                sessions = listOf(
                    ProjectSessionSummary(
                        sessionId = "ts-$idx",
                        projectId = "tp-$idx",
                        title = "긴 한글 대화 제목 확인용 $idx",
                        status = "idle",
                        updatedAtEpochMs = idx.toLong() * 1000L,
                    ),
                ).toPersistentList(),
            )
        }
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(280.dp).height(420.dp)) {
                    NaraResponsiveNavPane(
                        activeKey = AppDestination.Home,
                        pendingConfirmCount = 0,
                        unreadCount = 2,
                        projects = longProjects,
                        onSelectTab = {},
                        onOpenDestination = {},
                        onOpenSession = { _, _ -> },
                        onOpenUsage = {},
                        onCloseDrawer = {},
                    )
                }
            }
        }
        val headerBefore = compose.onNodeWithTag("nav-pane-fixed-header").assertIsDisplayed().getUnclippedBoundsInRoot()
        val footerBefore = compose.onNodeWithTag("nav-pane-fixed-settings-footer").assertIsDisplayed().getUnclippedBoundsInRoot()
        val scrollBefore = compose.onNodeWithTag("nav-pane-scroll-content").assertIsDisplayed().getUnclippedBoundsInRoot()
        compose.onAllNodesWithText("설정").assertCountEquals(1)
        assertTrue(scrollBefore.top >= headerBefore.bottom - 0.5.dp)
        assertTrue(scrollBefore.bottom <= footerBefore.top + 0.5.dp)

        compose.onNodeWithTag("nav-pane-scroll-content").performScrollToNode(hasTestTag("nav-pane-usage-row"))
        compose.onNodeWithTag("nav-pane-usage-row").assertIsDisplayed()
        compose.waitForIdle()

        val headerAfter = compose.onNodeWithTag("nav-pane-fixed-header").assertIsDisplayed().getUnclippedBoundsInRoot()
        val footerAfter = compose.onNodeWithTag("nav-pane-fixed-settings-footer").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertEquals(headerBefore.top.value, headerAfter.top.value, 0.5f)
        assertEquals(headerBefore.bottom.value, headerAfter.bottom.value, 0.5f)
        assertEquals(footerBefore.top.value, footerAfter.top.value, 0.5f)
        assertEquals(footerBefore.bottom.value, footerAfter.bottom.value, 0.5f)
    }

    @Test
    fun boardScreenShowsSingleConnectionLossLineWhenSnapshotIsStale() {
        val host = HostProfile(
            id = "h1",
            displayName = "Studio Mac",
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
                        state = HomeUiState(
                            activeHost = host,
                            snapshot = snapshot,
                            connectionLost = true,
                            failedLoads = 2,
                            errorMessage = "failed to connect",
                        ),
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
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
        compose.onAllNodesWithTag("host-connection-line").assertCountEquals(1)
        compose.onNodeWithText("연결이 끊겼어요").assertIsDisplayed()
        compose.onAllNodesWithText("최신 상태를 받지 못했습니다").assertCountEquals(0)
        compose.onAllNodesWithTag("nara-reconnection-note").assertCountEquals(0)
    }
}
