package com.agentflow.mobile

import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.rememberNavBackStack
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.NotificationDeepLinkTarget
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.ProjectStart
import com.agentflow.mobile.navigation.ShellAction
import com.agentflow.mobile.navigation.TopLevelTab
import com.agentflow.mobile.navigation.dispatchShell
import com.agentflow.mobile.navigation.ensureShellRoot
import com.agentflow.mobile.navigation.followActiveHost
import com.agentflow.mobile.navigation.isChatRoot
import com.agentflow.mobile.navigation.showChat
import com.agentflow.mobile.navigation.shellShortcut
import com.agentflow.mobile.navigation.rememberSettingsCloseFor
import com.agentflow.mobile.navigation.settingsCloseFor
import com.agentflow.mobile.navigation.shellUiState
import com.agentflow.mobile.ui.ShellScreen
import com.agentflow.mobile.ui.screens.ScopeScreen
import com.agentflow.mobile.ui.screens.recentDrawerSessions
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ShellNavigationTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun openConversationKeepsTheChatTabOnlyAtTheRoot() {
        val chat = AppDestination.ProjectSession("s-1", "Alpha")
        val root = mutableListOf<NavKey>(chat)
        assertTrue(root.isChatRoot())
        assertEquals(TopLevelTab.CHAT, shellUiState(chat, 0, chatRoot = root.isChatRoot()).tab)
        assertTrue(shellUiState(chat, 0, chatRoot = true).showsTabs(tablet = false, splitProjects = false))
        val entered = mutableListOf<NavKey>(AppDestination.Projects(), chat)
        assertEquals(null, shellUiState(chat, 0, chatRoot = entered.isChatRoot()).tab)
        assertFalse(shellUiState(chat, 0, chatRoot = entered.isChatRoot()).showsTabs(tablet = false, splitProjects = false))
        entered.showChat(chat)
        assertEquals(listOf<NavKey>(chat), entered.toList())
        root.dispatchShell(ShellAction.Back)
        assertEquals(listOf<NavKey>(chat), root.toList())
    }

    @Test
    fun changingTheHostNeverLeavesAConversationOrADetailAsTheOnlyScreen() {
        val host = HostProfile("h-1", "Desk", "http://127.0.0.1:1", transportKind = TailscaleTransportKind.LAN_FALLBACK)
        val chat = AppDestination.ProjectSession("s-1", "Alpha")
        for (next in listOf(null, host.copy(id = "h-2"), host.copy(scope = "mobile:readonly"))) {
            val stack = mutableListOf<NavKey>(chat)
            stack.followActiveHost(host, next)
            assertEquals(listOf<NavKey>(AppDestination.Home), stack.toList())
        }
        val covered = mutableListOf<NavKey>(chat, AppDestination.Settings())
        covered.followActiveHost(host, host.copy(id = "h-2"))
        assertEquals(listOf<NavKey>(AppDestination.Home, AppDestination.Settings()), covered.toList())
    }

    @Test
    fun coveredSettingsEntryKeepsItsHeaderWithoutClosingAnUnrelatedRoute() {
        val child = AppDestination.Scope
        val stack = mutableStateListOf<NavKey>(AppDestination.Approvals, AppDestination.Settings(), child)
        compose.setContent {
            AgentFlowTheme {
                ScopeScreen(null, {}, onCloseSettings = stack.rememberSettingsCloseFor(child))
            }
        }
        val close = compose.onNodeWithContentDescription("설정 닫기")
        close.assertIsDisplayed()
        compose.runOnIdle { stack.dispatchShell(ShellAction.Open(AppDestination.Pairing)) }
        close.assertIsDisplayed().performClick()
        compose.runOnIdle {
            assertEquals(AppDestination.Pairing, stack.last())
            stack.dispatchShell(ShellAction.Back)
        }
        close.performClick()
        compose.runOnIdle { assertEquals(AppDestination.Approvals, stack.single()) }
        close.assertIsDisplayed().performClick()
        compose.runOnIdle { assertEquals(AppDestination.Approvals, stack.single()) }
    }

    @Test
    fun settingsCloseOnlyUnwindsDirectChildrenAndLeavesThePreviousTabIntact() {
        val children = listOf(
            AppDestination.BotCatalog,
            AppDestination.HealthStudio,
            AppDestination.Reference("tabs"),
            AppDestination.Scope,
            AppDestination.Usage,
            AppDestination.Incidents,
        )
        for (tab in TopLevelTab.entries) for (child in children) {
            val stack = mutableListOf<NavKey>(tab.destination)
            stack.dispatchShell(ShellAction.Open(child))
            assertNull(stack.settingsCloseFor(child))
            stack.dispatchShell(ShellAction.Back)
            stack.dispatchShell(ShellAction.Open(AppDestination.Settings()))
            stack.dispatchShell(ShellAction.Open(child))
            val close = checkNotNull(stack.settingsCloseFor(child))
            stack.dispatchShell(ShellAction.Open(AppDestination.Pairing))
            checkNotNull(stack.settingsCloseFor(child)).invoke()
            close()
            assertEquals(AppDestination.Pairing, stack.last())
            stack.dispatchShell(ShellAction.Back)
            stack.dispatchShell(ShellAction.Back)
            assertEquals(AppDestination.Settings(), stack.last())
            stack.dispatchShell(ShellAction.Open(child))
            val current = checkNotNull(stack.settingsCloseFor(child))
            repeat(2) { current() }
            assertEquals(listOf(tab.destination), stack)
        }
    }

    @Test
    fun drawerKeepsOnlyCurrentProjectSessionsInRecencyOrder() {
        val first = ProjectSessionSummary("a", "one", "첫 번째", "idle", updatedAtEpochMs = 2)
        val latest = first.copy(sessionId = "b", updatedAtEpochMs = 3)
        val project = RegisteredProject(
            "one",
            "프로젝트",
            sessions = persistentListOf(first, first.copy(projectId = "two"), first.copy(status = "archived"), latest),
        )
        assertEquals(listOf(latest, first), recentDrawerSessions(listOf(project)).map { it.second })
        val projects = (1L..8L).map { index ->
            val session = first.copy(sessionId = "s$index", projectId = "p$index", updatedAtEpochMs = index)
            RegisteredProject(session.projectId, session.projectId, sessions = persistentListOf(session))
        }
        assertEquals(listOf(8L, 7L, 6L, 5L, 4L), recentDrawerSessions(projects).map { it.second.updatedAtEpochMs })
    }

    @Test
    fun botShortcutAndNotificationRestoreThePreviousRoute() {
        for (tab in TopLevelTab.entries) {
            val stack = mutableListOf<NavKey>(tab.destination)
            repeat(2) { stack.dispatchShell(checkNotNull(shellShortcut(Key.Six))) }
            assertEquals(listOf(tab.destination, AppDestination.Bots), stack)
            assertNull(shellUiState(stack.last(), 1).tab)
            val link = ShellAction.Notification(NotificationDeepLinkTarget.BotThread("a"))
            repeat(2) { stack.dispatchShell(link) }
            assertEquals(listOf(tab.destination, AppDestination.Bots, AppDestination.BotThread("a")), stack)
            stack.dispatchShell(ShellAction.Notification(NotificationDeepLinkTarget.RoomThread("b")))
            assertEquals(listOf(tab.destination, AppDestination.Bots, AppDestination.RoomThread("b")), stack)
            repeat(2) { stack.dispatchShell(ShellAction.Back) }
            assertEquals(tab, shellUiState(stack.single(), 1).tab)
        }
    }

    @Test
    fun restoredLegacyBotRootCanReturnHomeAndShortcutsSwitchTabs() {
        val stack = mutableListOf<NavKey>(AppDestination.Bots, AppDestination.RoomThread("a"))
        repeat(2) { stack.ensureShellRoot() }
        repeat(2) { stack.dispatchShell(ShellAction.Back) }
        assertEquals(AppDestination.Home, stack.single())
        for ((key, tab) in listOf(Key.Two to TopLevelTab.PROJECTS, Key.Three to TopLevelTab.CHAT, Key.Five to TopLevelTab.APPROVALS)) {
            stack.dispatchShell(checkNotNull(shellShortcut(key)))
            assertEquals(tab.destination, stack.single())
        }
        val detail = AppDestination.ProjectSession("draft")
        stack.dispatchShell(ShellAction.Open(detail))
        stack.dispatchShell(ShellAction.Open(AppDestination.Bots))
        stack.dispatchShell(ShellAction.Back)
        assertEquals(detail, stack.last())
    }

    @Test
    fun shellHandlesCtrlAndMetaButLeavesAltGrAndShiftAlone() {
        val actions = mutableListOf<ShellAction>()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                val field = remember { FocusRequester() }
                ShellScreen(
                    state = shellUiState(AppDestination.Home, 0),
                    onAction = { actions.add(it) },
                    snackbarHostState = remember { SnackbarHostState() },
                ) {
                    Box(Modifier.fillMaxSize().testTag("input").focusRequester(field).focusable())
                    LaunchedEffect(field) { field.requestFocus() }
                }
            }
        }
        compose.onNodeWithTag("input").performKeyInput {
            keyDown(Key.CtrlLeft)
            keyDown(Key.AltRight)
            pressKey(Key.Six)
            keyUp(Key.AltRight)
            keyDown(Key.ShiftLeft)
            pressKey(Key.Six)
            keyUp(Key.ShiftLeft)
            pressKey(Key.Six)
            keyUp(Key.CtrlLeft)
            keyDown(Key.MetaLeft)
            pressKey(Key.Two)
            keyUp(Key.MetaLeft)
        }
        assertEquals(listOf(ShellAction.Open(AppDestination.Bots), ShellAction.SelectTab(TopLevelTab.PROJECTS)), actions)
    }

    @Test
    @Config(qualifiers = "sw720dp-w760dp-h740dp-xhdpi")
    fun tabletDetailOnlyKeepsTabsWhenBothProjectPanesFit() {
        val width = mutableStateOf(720.dp)
        val route = mutableStateOf<AppDestination>(AppDestination.Projects())
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ShellScreen(
                    state = shellUiState(route.value, 0, projectDetail = true),
                    onAction = {},
                    snackbarHostState = remember { SnackbarHostState() },
                    modifier = Modifier.width(width.value),
                ) { split ->
                    Box(Modifier.testTag(if (split) "split" else "detail"))
                }
            }
        }
        compose.onNodeWithTag("split").assertExists()
        compose.onAllNodes(isSelectable()).assertCountEquals(4)
        compose.runOnIdle { width.value = 719.dp }
        compose.onNodeWithTag("detail").assertExists()
        compose.onAllNodes(isSelectable()).assertCountEquals(0)
        compose.runOnIdle { route.value = AppDestination.Bots }
        compose.onNode(isSelectable() and hasText("봇")).assertIsSelected()
        compose.runOnIdle { route.value = AppDestination.Settings() }
        compose.onAllNodes(isSelectable()).assertCountEquals(0)
    }

    @Test
    fun dockKeepsTheSelectedTabAfterRecreation() = navigationRoundTrip()

    @Test
    @Config(qualifiers = "sw720dp-w760dp-h740dp-xhdpi")
    fun tabletKeepsFourBottomTabsAndPendingCountAfterRecreation() {
        navigationRoundTrip(tablet = true)
        val screen = compose.onRoot().fetchSemanticsNode().boundsInRoot
        val tabs = compose.onAllNodes(isSelectable()).fetchSemanticsNodes().map { it.boundsInRoot }
        assertEquals(4, tabs.size)
        assertTrue(tabs.all { it.top > screen.center.y && it.top == tabs.first().top })
        assertTrue(tabs.sumOf { it.width.toDouble() } > screen.width * 0.8)
        compose.onNode(hasStateDescription("대기 중 2건") and hasText("확인")).assertIsDisplayed()
        compose.onAllNodesWithText("2").assertCountEquals(0)
    }

    @Test
    @Config(qualifiers = "sw360dp-w760dp-h360dp-land-xhdpi")
    fun landscapePhoneKeepsThreeTabs() = navigationRoundTrip()

    private fun navigationRoundTrip(tablet: Boolean = false) {
        val restore = StateRestorationTester(compose)
        lateinit var stack: MutableList<NavKey>
        restore.setContent {
            AgentFlowTheme(darkTheme = false) {
                val path = rememberNavBackStack(AppDestination.Home)
                stack = path
                ShellScreen(
                    state = shellUiState(path.last(), pendingConfirmCount = 2),
                    onAction = path::dispatchShell,
                    snackbarHostState = remember { SnackbarHostState() },
                ) {}
            }
        }
        compose.onAllNodes(isSelectable()).assertCountEquals(if (tablet) 4 else 3)
        compose.onAllNodesWithText("봇").assertCountEquals(if (tablet) 1 else 0)
        compose.onNodeWithText("2", useUnmergedTree = true).assertIsDisplayed()
        val target = compose.onNode(isSelectable() and hasText("프로젝트"))
        target.assertIsDisplayed().performClick()
        target.assertIsSelected()
        for (tool in listOf(
            AppDestination.Schedules,
            AppDestination.Projects(ProjectStart.NEW_CHAT),
            AppDestination.Projects(ProjectStart.TASK),
            AppDestination.Projects(ProjectStart.CHANGES),
        )) {
            compose.runOnIdle { stack.dispatchShell(ShellAction.Open(tool)) }
            compose.onAllNodes(isSelectable()).assertCountEquals(0)
            compose.runOnIdle { stack.dispatchShell(ShellAction.Back) }
            target.assertIsDisplayed().assertIsSelected()
        }
        compose.runOnIdle {
            stack.dispatchShell(ShellAction.Open(AppDestination.Settings()))
            stack.dispatchShell(ShellAction.Open(AppDestination.Projects(ProjectStart.MANAGE)))
        }
        compose.onAllNodes(isSelectable()).assertCountEquals(0)
        restore.emulateSavedInstanceStateRestore()
        compose.onAllNodes(isSelectable()).assertCountEquals(0)
        compose.runOnIdle {
            stack.dispatchShell(ShellAction.Back)
            assertEquals(AppDestination.Settings(), stack.last())
        }
        compose.onAllNodes(isSelectable()).assertCountEquals(0)
        compose.runOnIdle { stack.dispatchShell(ShellAction.Back) }
        target.assertIsDisplayed().assertIsSelected()
        if (tablet) {
            compose.onNodeWithText("봇").performClick().assertIsSelected().performClick()
        } else {
            compose.runOnIdle { stack.dispatchShell(ShellAction.Open(AppDestination.Bots)) }
        }
        compose.onAllNodes(isSelectable()).assertCountEquals(if (tablet) 4 else 0)
        restore.emulateSavedInstanceStateRestore()
        if (tablet) compose.onNodeWithText("봇").assertIsSelected()
        compose.runOnIdle {
            assertEquals(listOf(AppDestination.Projects(), AppDestination.Bots), stack)
            stack.dispatchShell(ShellAction.Back)
        }
        target.assertIsDisplayed().assertIsSelected()
    }

    @Test
    fun changingTheComputerDropsEveryScreenThatBelongedToTheOldOne() {
        val first = HostProfile("a", "첫째", "https://a.example", transportKind = TailscaleTransportKind.LAN_FALLBACK, pairedAtEpochMs = 1)
        val second = first.copy(id = "b", displayName = "둘째", baseUrl = "https://b.example", pairedAtEpochMs = 2)
        val bound = listOf(
            AppDestination.Approval("a"),
            AppDestination.EvidenceDetail("a"),
            AppDestination.ProjectSession("a"),
            AppDestination.BotThread("a"),
            AppDestination.RoomThread("a"),
            AppDestination.QaDetail("a", "b"),
            AppDestination.StopHandoff("a"),
        )
        fun stack() = mutableListOf<NavKey>(AppDestination.Projects(), *bound.toTypedArray(), AppDestination.Settings())
        for (next in listOf(second, null, first.copy(pairedAtEpochMs = 3))) {
            val switched = stack().apply { followActiveHost(first, next) }
            assertEquals(listOf(AppDestination.Projects(), AppDestination.Settings()), switched)
        }
        for (unchanged in listOf(null to first, first to first, first to first.copy(displayName = "새 이름"))) {
            assertEquals(stack(), stack().apply { followActiveHost(unchanged.first, unchanged.second) })
        }
        val onlyBound = mutableListOf<NavKey>(AppDestination.RoomThread("a")).apply { followActiveHost(first, second) }
        assertEquals(listOf<NavKey>(AppDestination.Home), onlyBound)
    }
}
