package com.agentflow.mobile

import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.components.nara.NaraFlow
import com.agentflow.mobile.core.designsystem.components.nara.NaraFlowStep
import com.agentflow.mobile.core.designsystem.components.nara.NaraForm
import com.agentflow.mobile.core.designsystem.components.nara.NaraFormToggleRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraHeadAction
import com.agentflow.mobile.core.designsystem.components.nara.NaraHist
import com.agentflow.mobile.core.designsystem.components.nara.NaraInput
import com.agentflow.mobile.core.designsystem.components.nara.NaraInputActionMode
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraOverlay
import com.agentflow.mobile.core.designsystem.components.nara.NaraPhoneLock
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraStop
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.components.nara.resolveNaraInputAction
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.SavedConversationRef
import com.agentflow.mobile.navigation.StartupRestoreDecision
import com.agentflow.mobile.navigation.decideStartupRestore
import com.agentflow.mobile.navigation.isWithinPhoneDepthLimit
import com.agentflow.mobile.navigation.resolveStartupDestination
import com.agentflow.mobile.ui.buildTopLevelTabSpecs
import com.agentflow.mobile.ui.components.ActivityDrawerHost
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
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
class NaraShellAndPartsTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun sheetGuardBlocksSecondNaraSheetAndReleasesSlotOnDismiss() {
        val controller = NaraSheetController()
        var showFirst by mutableStateOf(true)
        var showSecond by mutableStateOf(true)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller) {
                    if (showFirst) {
                        NaraSheet(title = "첫 시트", sheetId = "first", onDismiss = { showFirst = false }) {}
                    }
                    if (showSecond) {
                        NaraSheet(title = "둘째 시트", sheetId = "second", onDismiss = { showSecond = false }) {}
                    }
                }
            }
        }
        compose.onNodeWithText("첫 시트").assertIsDisplayed()
        assertEquals(0, compose.onAllNodesWithText("둘째 시트").fetchSemanticsNodes().size)
        compose.onNode(hasContentDescription("닫기") and hasClickAction())
            .assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        compose.runOnIdle {
            assertFalse(showFirst)
            assertEquals(null, controller.activeSheetId)
        }
        compose.runOnIdle { showSecond = false }
        compose.runOnIdle { showSecond = true }
        compose.onNodeWithText("둘째 시트").assertIsDisplayed()
    }

    @Test
    fun headOverflowMenuExposesActionsBeyondThreeWhenCallbackIsNull() {
        var fourthClicks = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                NaraHead(
                    title = "상세",
                    actions = listOf(
                        NaraHeadAction("동작1", DsIcons.Search, {}),
                        NaraHeadAction("동작2", DsIcons.Bell, {}),
                        NaraHeadAction("동작3", DsIcons.Folder, {}),
                        NaraHeadAction("동작4", DsIcons.Settings, { fourthClicks++ }),
                    ),
                )
            }
        }
        compose.onNodeWithContentDescription("더 보기").assertIsDisplayed().performClick()
        compose.onNodeWithText("동작4").assertIsDisplayed().performClick()
        assertEquals(1, fourthClicks)
    }

    @Test
    fun dockTabTriggersSelectOnSingleKeyboardFocusStopAndEnter() {
        var selected by mutableIntStateOf(0)
        var rowClicks = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column {
                    AgentFlowTabBar(
                        tabs = buildTopLevelTabSpecs(pendingConfirmCount = 1),
                        selectedIndex = selected,
                        onSelect = { selected = it },
                    )
                    NaraRow(title = "클릭 가능 줄", onClick = { rowClicks++ })
                    NaraRow(title = "비대화형 줄", onClick = null)
                }
            }
        }
        val confirmTab = compose.onNodeWithContentDescription("확인")
        confirmTab.requestFocus().performKeyInput { pressKey(Key.Enter) }
        assertEquals(1, selected)
        compose.onNodeWithText("클릭 가능 줄").requestFocus().performKeyInput { pressKey(Key.Enter) }
        assertEquals(1, rowClicks)
    }

    @Test
    fun startupDestinationFollowsLastConversationFallbackAndSkipsArchivedSessions() {
        val s1Archived = ProjectSessionSummary("s1", "p1", "보관됨", "archived", updatedAtEpochMs = 500)
        val s2SameProject = ProjectSessionSummary("s2", "p1", "같은 프로젝트 최신", "idle", updatedAtEpochMs = 200)
        val s3OtherProject = ProjectSessionSummary("s3", "p2", "다른 프로젝트 최신", "idle", updatedAtEpochMs = 400)
        val projects = listOf(
            RegisteredProject("p1", "알파", sessions = persistentListOf(s1Archived, s2SameProject)),
            RegisteredProject("p2", "베타", sessions = persistentListOf(s3OtherProject)),
        )
        assertEquals(
            AppDestination.ProjectSession("s2", "알파"),
            resolveStartupDestination(projects, SavedConversationRef("p1", "s1")),
        )
        assertEquals(
            AppDestination.ProjectSession("s3", "베타"),
            resolveStartupDestination(projects, SavedConversationRef("missing", "s9")),
        )
        assertEquals(
            AppDestination.Home,
            resolveStartupDestination(emptyList(), SavedConversationRef("p1", "s1")),
        )
        assertTrue(isWithinPhoneDepthLimit(listOf(AppDestination.Home, AppDestination.Projects(), AppDestination.ProjectSession("s2"))))
        assertFalse(
            isWithinPhoneDepthLimit(
                listOf(AppDestination.Home, AppDestination.Projects(), AppDestination.ProjectSession("s2"), AppDestination.Settings()),
            ),
        )
    }

    @Test
    fun unifiedInputSwitchesBetweenStopAndSendAndOfflineKeepsFieldReadable() {
        assertEquals(NaraInputActionMode.STOP, resolveNaraInputAction("", hasAttachments = false, isRunning = true, enabled = true))
        assertEquals(NaraInputActionMode.SEND_ENABLED, resolveNaraInputAction("추가 지시", hasAttachments = false, isRunning = true, enabled = true))
        assertEquals(NaraInputActionMode.SEND_DISABLED, resolveNaraInputAction("작성 중", hasAttachments = false, isRunning = false, enabled = false))

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                var value by remember { mutableStateOf("읽을 초안") }
                NaraInput(
                    value = value,
                    onValueChange = { value = it },
                    placeholder = "입력",
                    isRunning = false,
                    offline = true,
                    recipient = "알파",
                    modelLabel = "기본 모델",
                    onSend = {},
                    onStop = {},
                )
            }
        }
        compose.onNodeWithText("알파").assertIsDisplayed()
        compose.onNodeWithText("기본 모델").assertIsDisplayed()
        compose.onNodeWithText("읽을 초안").assertIsDisplayed()
    }

    @Test
    fun reconnectionNoteShowsFullCopyAt360dpAndInvokesReconnect() {
        var reconnectClicks = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column(Modifier.width(360.dp)) {
                    NaraReconnectionNote(draftCleared = true, onReconnect = { reconnectClicks++ })
                    NaraReconnectionNote(draftCleared = false, onReconnect = { reconnectClicks++ })
                }
            }
        }
        compose.onNodeWithText(NaraReconnectionCopy.COMPOSER_CLEARED).assertIsDisplayed()
        compose.onNodeWithText(NaraReconnectionCopy.DEFAULT_EXPIRED).assertIsDisplayed()
        val actionBounds = compose.onAllNodesWithText(NaraReconnectionCopy.ACTION_RECONNECT)[0].getUnclippedBoundsInRoot()
        assertTrue(actionBounds.right.value <= 360.5f)
        compose.onAllNodesWithText(NaraReconnectionCopy.ACTION_RECONNECT)[0].performClick()
        assertEquals(1, reconnectClicks)
    }

    @Test
    fun phoneLockFormGlobalStopAndHistoryRevertEnforceSafetyAndFlowChecksDoneSteps() {
        var globalStopped = false
        var reverted = false
        val controller = NaraSheetController()
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                ProvideNaraSheetHost(controller) {
                    Column {
                        NaraForm(readOnlyOnPhone = true, saveLabel = "저장", onSave = {}) {
                            NaraFormToggleRow(label = "자동 실행", checked = true, onCheckedChange = {}, lockedOnPhone = true)
                        }
                        NaraStop(label = "모두 멈추기", isGlobalStop = true, onStop = { globalStopped = true })
                        NaraHist(timeLabel = "1분 전", changeSummary = "권한 변경", actor = "나", onRevert = { reverted = true })
                        NaraFlow(
                            steps = listOf(
                                NaraFlowStep("계획", "봇", NaraLoadState.DONE),
                                NaraFlowStep("검토", "나", NaraLoadState.WAITING),
                            ),
                        )
                    }
                }
            }
        }
        compose.onNodeWithText(NaraPhoneLock.DESKTOP_ONLY_NOTICE).assertIsDisplayed()
        assertTrue(compose.onAllNodesWithText("저장").fetchSemanticsNodes().isEmpty())
        compose.onNodeWithContentDescription("완료").assertIsDisplayed()
        compose.onNodeWithText("모두 멈추기").performClick()
        assertFalse(globalStopped)
        compose.onNodeWithText("멈추기").assertIsDisplayed().performClick()
        assertTrue(globalStopped)
        compose.onNodeWithText("권한 변경").performClick()
        assertFalse(reverted)
        compose.onNode(hasText("되돌리기") and hasAnyAncestor(isDialog()) and hasClickAction()).performClick()
        assertTrue(reverted)
    }

    @Test
    fun overlayBackHandlerTakesPriorityOverInnerBackHandlerAndClosesOverlay() {
        val controller = NaraSheetController()
        var overlayOpen by mutableStateOf(true)
        var poppedCount = 0
        lateinit var backDispatcher: androidx.activity.OnBackPressedDispatcher
        compose.setContent {
            backDispatcher = checkNotNull(LocalOnBackPressedDispatcherOwner.current).onBackPressedDispatcher
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(
                    controller = controller,
                    backHandler = { enabled, onBack -> BackHandler(enabled = enabled, onBack = onBack) },
                ) {
                    BackHandler(enabled = true) { poppedCount++ }
                    if (overlayOpen) {
                        NaraOverlay(title = "결과 보기", onDismiss = { overlayOpen = false }) {}
                    }
                }
            }
        }
        compose.runOnIdle { backDispatcher.onBackPressed() }
        compose.waitForIdle()
        assertFalse(overlayOpen)
        assertEquals(0, poppedCount)
    }

    @Test
    fun openOverlayDismissesActiveSheetAndRejectedSecondSheetInvokesDismiss() {
        val controller = NaraSheetController()
        var firstDismissed = 0
        var secondDismissed = 0
        assertTrue(controller.openSheet("first", onDismiss = { firstDismissed++ }))
        assertFalse(controller.openSheet("second", onDismiss = { secondDismissed++ }))
        assertEquals(1, secondDismissed)
        controller.openOverlay("ov1")
        assertEquals(1, firstDismissed)
        assertFalse(controller.hasActiveSheet)
        assertTrue(controller.hasActiveOverlay)
    }

    @Test
    fun startupRestoreLocksAfterHomeEngagementOrEmptyFirstLoad() {
        val s1 = ProjectSessionSummary("s1", "p1", "세션1", "idle", updatedAtEpochMs = 100)
        val projects = listOf(RegisteredProject("p1", "알파", sessions = persistentListOf(s1)))
        assertEquals(
            StartupRestoreDecision.LockHost,
            decideStartupRestore(
                hostId = "h1",
                restoredHostId = null,
                snapshotLoaded = true,
                projects = projects,
                hasDeepLink = false,
                hasUserActivityOnHome = true,
                backStackIsRootHome = true,
                saved = SavedConversationRef("p1", "s1"),
            ),
        )
        assertEquals(
            StartupRestoreDecision.LockHost,
            decideStartupRestore(
                hostId = "h1",
                restoredHostId = null,
                snapshotLoaded = true,
                projects = emptyList(),
                hasDeepLink = false,
                hasUserActivityOnHome = false,
                backStackIsRootHome = true,
                saved = null,
            ),
        )
        assertEquals(
            StartupRestoreDecision.Wait,
            decideStartupRestore(
                hostId = "h1",
                restoredHostId = "h1",
                snapshotLoaded = true,
                projects = projects,
                hasDeepLink = false,
                hasUserActivityOnHome = false,
                backStackIsRootHome = true,
                saved = SavedConversationRef("p1", "s1"),
            ),
        )
    }

    @Test
    fun expiredProjectSessionShowsExactlyOneReconnectNoteButton() {
        var reconnected = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(sessionId = "s1", projectName = "알파"),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    authExpired = true,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    onReconnect = { reconnected++ },
                )
            }
        }
        compose.onAllNodesWithText(NaraReconnectionCopy.ACTION_RECONNECT).fetchSemanticsNodes().let {
            assertEquals(1, it.size)
        }
        compose.onAllNodesWithText(NaraReconnectionCopy.COMPOSER_CLEARED).fetchSemanticsNodes().let {
            assertEquals(1, it.size)
        }
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        assertEquals(1, reconnected)
    }

    @Test
    fun expiredBriefingScreenShowsExactlyOneReconnectNoteButton() {
        var reconnected = 0
        val expiredHome = HomeUiState(
            activeHost = HostProfile(
                id = "host-expired",
                displayName = "Desk",
                baseUrl = "https://desk.example",
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = MobileScope.MOBILE_STANDARD.wire,
                isActive = true,
                pairedAtEpochMs = 1L,
            ),
            authExpired = true,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ActivityDrawerHost(blocked = false) {
                    BriefingScreen(
                        home = expiredHome,
                        state = BriefingUiState(),
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_734_000_000_000L,
                        onEdit = {},
                        onSend = {},
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = { reconnected++ },
                        onOpenApprovals = {},
                    )
                }
            }
        }
        compose.onAllNodesWithText(NaraReconnectionCopy.COMPOSER_CLEARED).fetchSemanticsNodes().let {
            assertEquals(1, it.size)
        }
        compose.onAllNodesWithText(NaraReconnectionCopy.ACTION_RECONNECT).fetchSemanticsNodes().let {
            assertEquals(1, it.size)
        }
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        assertEquals(1, reconnected)
    }
}
