package com.agentflow.mobile

import android.content.res.Configuration
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.domain.mvi.HomeReducer
import com.agentflow.mobile.domain.mvi.HomeUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.mvi.PairingStep
import com.agentflow.mobile.domain.mvi.PendingPairingConfirmation
import com.agentflow.mobile.prefs.DisplayMode
import com.agentflow.mobile.ui.components.MobileMenuDrawer
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import com.agentflow.mobile.ui.screens.HomeStatusPillAction
import com.agentflow.mobile.ui.screens.PairingActions
import com.agentflow.mobile.ui.screens.PairingScreen
import com.agentflow.mobile.ui.screens.ProjectSessionComposerLockReason
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.projectSessionLockNoticeText
import com.agentflow.mobile.ui.screens.resolveProjectSessionComposerLockReason
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowDialog

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xxhdpi")
class AndroidE2eDefectFixesTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun sampleHost(scope: String = MobileScope.MOBILE_STANDARD.wire) = HostProfile(
        id = "h1",
        displayName = "로컬 Desk",
        baseUrl = "http://10.0.2.2:19122",
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
        scope = scope,
        isActive = true,
    )

    private fun sampleSnapshot() = DeskSnapshot(
        serverVersion = "0.7.14",
        generatedAt = "2026-12-13T00:00:00Z",
        estop = EstopState(active = false),
        bots = emptyList(),
        approvals = emptyList(),
        rooms = emptyList(),
        boardCards = emptyList(),
        notifications = emptyList(),
        evidence = emptyList(),
        orchestratorSessionId = "sess-home",
    )

    private fun pairingActions(onCodesMatch: () -> Unit = {}) = PairingActions(
        onUpdateInput = {},
        onStage = {},
        onConfirmQrSummary = {},
        onCodesMatch = onCodesMatch,
        onCodesDiffer = {},
        onConnect = {},
        onFinishPermissions = {},
        onRestart = {},
        onRetry = {},
        onUpdateManualName = {},
        onUpdateManualHost = {},
        onUpdateManualToken = {},
        onSubmitManual = {},
        onClose = {},
        onLoadDevices = {},
        onRevokeCurrentDevice = {},
        onRegisterBiometric = {},
    )

    @Test
    @Config(sdk = [28, 34, 35])
    fun drawerWindowKeepsBothSystemBarsTransparentWhenThemeChanges() {
        val night = mutableStateOf(false)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = night.value) {
                MobileMenuDrawer(onDismiss = {}, onSettings = {}, title = {}) {}
            }
        }
        for (dark in listOf(false, true, false)) {
            composeRule.runOnIdle { night.value = dark }
            composeRule.runOnIdle {
                val window = requireNotNull(ShadowDialog.getLatestDialog().window)
                val bars = WindowCompat.getInsetsController(window, window.decorView)
                assertEquals(0f, window.attributes.dimAmount)
                assertEquals(android.graphics.Color.TRANSPARENT, window.statusBarColor)
                assertEquals(android.graphics.Color.TRANSPARENT, window.navigationBarColor)
                assertEquals(!dark, bars.isAppearanceLightStatusBars)
                assertEquals(!dark, bars.isAppearanceLightNavigationBars)
                if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.Q) {
                    assertFalse(window.isStatusBarContrastEnforced)
                    assertFalse(window.isNavigationBarContrastEnforced)
                }
            }
        }
    }

    @Test
    fun statusBarIconsSyncImmediatelyForLightAndDarkModes() {
        assertFalse(resolveDarkTheme(DisplayMode.LIGHT, systemDark = true))
        assertTrue(resolveDarkTheme(DisplayMode.DARK, systemDark = false))
        assertFalse(resolveDarkTheme(DisplayMode.SYSTEM, systemDark = false))
        assertTrue(resolveDarkTheme(DisplayMode.SYSTEM, systemDark = true))

        val dayConfig = Configuration().apply { uiMode = Configuration.UI_MODE_NIGHT_NO }
        val nightConfig = Configuration().apply { uiMode = Configuration.UI_MODE_NIGHT_YES }
        assertFalse(isSystemNightMode(dayConfig))
        assertTrue(isSystemNightMode(nightConfig))

        val activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        val window = activity.window
        val decorView = window.decorView

        syncSystemBarAppearance(window, decorView, darkTheme = true)
        val controller = WindowCompat.getInsetsController(window, decorView)
        assertFalse(controller.isAppearanceLightStatusBars)
        assertFalse(controller.isAppearanceLightNavigationBars)

        syncSystemBarAppearance(window, decorView, darkTheme = false)
        assertTrue(controller.isAppearanceLightStatusBars)
        assertTrue(controller.isAppearanceLightNavigationBars)
    }

    @Test
    fun homeReducerRetainsConnectionLostAcrossRefreshUntilSnapshotRecovers() {
        val host = sampleHost()
        val snapshot = sampleSnapshot()
        val loaded = HomeUiState(activeHost = host, snapshot = snapshot)
        assertFalse(loaded.isHostOffline)

        val failed = HomeReducer.reduce(loaded, HomeUiIntent.LoadFailed("Failed to connect to /10.0.2.2:19122")).state
        assertTrue(failed.connectionLost)
        assertTrue(failed.isHostOffline)

        val refreshing = HomeReducer.reduce(failed, HomeUiIntent.Refresh).state
        assertTrue(refreshing.connectionLost)
        assertTrue(refreshing.isHostOffline)

        val recovered = HomeReducer.reduce(refreshing, HomeUiIntent.SnapshotLoaded(snapshot)).state
        assertFalse(recovered.connectionLost)
        assertFalse(recovered.isHostOffline)
    }

    @Test
    fun homeTopStatusPillShowsOfflineInsteadOfConnectedWhenServerUnreachable() {
        val host = sampleHost()
        val snapshot = sampleSnapshot()
        val loaded = HomeContentState.Loaded(snapshot)

        val offlinePill = HomeBriefingHelpers.resolveTopStatusPill(
            contentState = loaded,
            estopActive = false,
            pendingConfirmCount = 0,
            hostStatus = null,
            isOffline = true,
        )
        assertEquals("오프라인", offlinePill.label)
        assertEquals(StatusTone.FAILED, offlinePill.tone)
        assertEquals(HomeStatusPillAction.RETRY, offlinePill.action)

        var retried = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = HomeUiState(activeHost = host, snapshot = snapshot),
                        state = BriefingUiState(
                            sessionId = "sess-home",
                            resultMessage = "Failed to connect to /10.0.2.2:19122",
                            resultIsError = true,
                            connectionLost = true,
                        ),
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onEdit = {},
                        onSend = {},
                        onRetry = { retried += 1 },
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }

        composeRule.onNodeWithText("오프라인").assertIsDisplayed().performClick()
        assertEquals(1, retried)
        composeRule.onAllNodesWithText("연결됨").assertCountEquals(0)
        composeRule.onNodeWithText("연결 다시 시도").assertIsDisplayed()
    }

    @Test
    fun homeTopStatusPillShowsConnectedWhenOnline() {
        val host = sampleHost()
        val snapshot = sampleSnapshot()

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = HomeUiState(activeHost = host, snapshot = snapshot),
                        state = BriefingUiState(sessionId = "sess-home"),
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onEdit = {},
                        onSend = {},
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }

        composeRule.onNodeWithText("연결됨").assertIsDisplayed()
        composeRule.onAllNodesWithText("오프라인").assertCountEquals(0)
    }

    @Test
    fun projectSessionSeparatesOfflineLockNoticeFromReadOnlyPermissionNotice() {
        assertEquals(
            ProjectSessionComposerLockReason.OFFLINE,
            resolveProjectSessionComposerLockReason(
                scope = MobileScope.MOBILE_READONLY.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                authExpired = false,
                isOffline = true,
            ),
        )
        assertEquals(
            ProjectSessionComposerLockReason.READ_ONLY,
            resolveProjectSessionComposerLockReason(
                scope = MobileScope.MOBILE_READONLY.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                authExpired = false,
                isOffline = false,
            ),
        )
        assertEquals(
            ProjectSessionComposerLockReason.AUTH_EXPIRED,
            resolveProjectSessionComposerLockReason(
                scope = MobileScope.MOBILE_READONLY.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                authExpired = true,
                isOffline = true,
            ),
        )
        assertNull(
            resolveProjectSessionComposerLockReason(
                scope = MobileScope.MOBILE_STANDARD.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
            ),
        )

        val offlineState = ProjectSessionUiState(
            sessionId = "s-1",
            projectName = "Alpha Mobile E2E",
            session = ProjectSessionSummary(
                sessionId = "s-1",
                projectId = "p-1",
                title = "Android E2E Session",
                status = "idle",
            ),
            messages = persistentListOf(
                ProjectSessionMessage(
                    messageId = "m-1",
                    role = BotChatRole.ASSISTANT,
                    content = "E2E_FAKE_CLAUDE_REPLY_OK",
                ),
            ),
            errorMessage = "Failed to connect to /10.0.2.2:19122",
            isConnectionLost = true,
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    ProjectSessionScreen(
                        state = offlineState,
                        scope = MobileScope.MOBILE_READONLY.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        isOffline = true,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }

        composeRule.onNodeWithText(projectSessionLockNoticeText(ProjectSessionComposerLockReason.OFFLINE)).assertIsDisplayed()
        composeRule.onAllNodesWithText(projectSessionLockNoticeText(ProjectSessionComposerLockReason.READ_ONLY)).assertCountEquals(0)
    }

    @Test
    fun projectSessionShowsReadOnlyNoticeWhenOnlineWithReadOnlyScope() {
        val onlineState = ProjectSessionUiState(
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
                        state = onlineState,
                        scope = MobileScope.MOBILE_READONLY.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        isOffline = false,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }

        composeRule.onNodeWithText(projectSessionLockNoticeText(ProjectSessionComposerLockReason.READ_ONLY)).assertIsDisplayed()
        composeRule.onAllNodesWithText(projectSessionLockNoticeText(ProjectSessionComposerLockReason.OFFLINE)).assertCountEquals(0)
    }

    @Test
    fun pairingHostConfirmShowsFullButtonsAndRealServerVersionOn360x740() {
        val payload = PairingPayload(
            primaryBaseUrl = "http://10.0.2.2:19122",
            tailscaleHost = null,
            lanHost = "http://10.0.2.2:19122",
            pairingCodeOrToken = "afp_test_0123456789abcdef",
            environmentId = "env-519b00ea14fa65fc8f666452",
            scope = MobileScope.MOBILE_STANDARD.wire,
            serverVersion = "0.1.0",
            agUiTemplate = "/api/ag-ui/bots/{botId}/stream",
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isExchangeCode = true,
            expiresAtEpochMs = null,
        )
        val pending = PendingPairingConfirmation(
            rawPayload = "agentflow://pair?host=http%3A%2F%2F10.0.2.2%3A19122&code=afp_test_0123456789abcdef&env=env-519b00ea14fa65fc8f666452&version=0.1.0&scope=mobile%3Astandard",
            payload = payload,
            existingProfile = null,
            activeProfile = null,
        )
        val state = ConnectionUiState(
            pendingPairingConfirmation = pending,
            pairingStep = PairingStep.HOST_CONFIRM,
            hostPreview = HostPreview(
                environmentId = "env-519b00ea14fa65fc8f666452",
                serverVersion = "0.7.14",
                afVersion = null,
            ),
        )

        var matched = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    PairingScreen(
                        state = state,
                        actions = pairingActions(onCodesMatch = { matched += 1 }),
                        devices = Loadable.Idle,
                        nowMs = 1_765_000_000_000L,
                    )
                }
            }
        }

        val confirmNode = composeRule.onNodeWithText("코드가 같습니다").assertIsDisplayed()
        val confirmBounds = confirmNode.getUnclippedBoundsInRoot()
        assertTrue("confirm button top=${confirmBounds.top}", confirmBounds.top >= 0.dp)
        assertTrue("confirm button bottom=${confirmBounds.bottom}", confirmBounds.bottom <= 740.dp)
        assertTrue("confirm button height=${confirmBounds.bottom - confirmBounds.top}", (confirmBounds.bottom - confirmBounds.top) >= 48.dp)

        val cancelNode = composeRule.onNodeWithText("다릅니다, 중단").assertIsDisplayed()
        val cancelBounds = cancelNode.getUnclippedBoundsInRoot()
        assertTrue("cancel button bottom=${cancelBounds.bottom}", cancelBounds.bottom <= 740.dp)
        assertTrue("cancel button height=${cancelBounds.bottom - cancelBounds.top}", (cancelBounds.bottom - cancelBounds.top) >= 48.dp)

        composeRule.onNodeWithText(pending.comparisonCode!!).assertIsDisplayed()
        composeRule.onNodeWithText("v0.7.14").assertIsDisplayed()
        composeRule.onAllNodesWithText("v0.1.0").assertCountEquals(0)

        confirmNode.performClick()
        assertEquals(1, matched)
    }

    @Test
    fun pairingHostConfirmDoesNotDisplayFakeZeroOneZeroWhenServerVersionMissing() {
        val payload = PairingPayload(
            primaryBaseUrl = "http://10.0.2.2:19122",
            tailscaleHost = null,
            lanHost = "http://10.0.2.2:19122",
            pairingCodeOrToken = "afp_test_0123456789abcdef",
            environmentId = "env-519b00ea14fa65fc8f666452",
            scope = MobileScope.MOBILE_STANDARD.wire,
            serverVersion = "0.1.0",
            agUiTemplate = "/api/ag-ui/bots/{botId}/stream",
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isExchangeCode = true,
            expiresAtEpochMs = null,
        )
        val pending = PendingPairingConfirmation(
            rawPayload = "agentflow://pair?host=http%3A%2F%2F10.0.2.2%3A19122&code=afp_test_0123456789abcdef&env=env-519b00ea14fa65fc8f666452&version=0.1.0&scope=mobile%3Astandard",
            payload = payload,
            existingProfile = null,
            activeProfile = null,
        )
        val state = ConnectionUiState(
            pendingPairingConfirmation = pending,
            pairingStep = PairingStep.HOST_CONFIRM,
            hostPreview = null,
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    PairingScreen(
                        state = state,
                        actions = pairingActions(),
                        devices = Loadable.Idle,
                        nowMs = 1_765_000_000_000L,
                    )
                }
            }
        }

        composeRule.onAllNodesWithText("v0.1.0").assertCountEquals(0)
        composeRule.onNodeWithText("코드가 같습니다").assertIsDisplayed()
    }

    @Test
    fun offlineProjectSessionRetryInvokesCoordinatedRefreshCallback() {
        val offlineEmptyState = ProjectSessionUiState(
            sessionId = "s-1",
            projectName = "Alpha Mobile E2E",
            session = ProjectSessionSummary(
                sessionId = "s-1",
                projectId = "p-1",
                title = "Android E2E Session",
                status = "idle",
            ),
            errorMessage = "Failed to connect to /10.0.2.2:19122",
            isConnectionLost = true,
        )
        var homeRetried = 0
        var sessionRetried = 0

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    ProjectSessionScreen(
                        state = offlineEmptyState,
                        scope = MobileScope.MOBILE_READONLY.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        isOffline = true,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {
                            homeRetried += 1
                            sessionRetried += 1
                        },
                        onBack = {},
                    )
                }
            }
        }

        composeRule.onNodeWithText("다시 시도").assertIsDisplayed().performClick()
        assertEquals(1, homeRetried)
        assertEquals(1, sessionRetried)
    }
}
