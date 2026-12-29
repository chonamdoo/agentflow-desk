package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import com.agentflow.mobile.core.designsystem.components.nara.NaraAgentItemStatus
import com.agentflow.mobile.core.designsystem.components.nara.NaraAgentRowItem
import com.agentflow.mobile.core.designsystem.components.nara.NaraAgentsSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraLiveActivityDevice
import com.agentflow.mobile.core.designsystem.components.nara.NaraLiveActivityPill
import com.agentflow.mobile.core.designsystem.components.nara.NaraLiveActivityScrollDock
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.LiveCapabilityState
import com.agentflow.mobile.core.model.LiveSurfaceActionCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceGeometry
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.LiveSurfaceTarget
import com.agentflow.mobile.core.model.LiveSurfaceTicket
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.SubscriptionLimit
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.LiveSurfaceEventListener
import com.agentflow.mobile.domain.repository.LiveSurfaceHttpException
import com.agentflow.mobile.domain.repository.LiveSurfaceRepository
import com.agentflow.mobile.domain.repository.LiveSurfaceStreamSession
import com.agentflow.mobile.ui.components.LiveSurfaceMirrorContent
import com.agentflow.mobile.ui.components.SubscriptionStrip
import com.agentflow.mobile.ui.components.mapViewportPointToSurface
import com.agentflow.mobile.ui.screens.AccountFailoverSectionPanel
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SessionCompactAction
import com.agentflow.mobile.ui.screens.SessionCompactNotices
import com.agentflow.mobile.viewmodel.LiveSurfaceConnectionStatus
import com.agentflow.mobile.viewmodel.LiveSurfaceUiState
import com.agentflow.mobile.viewmodel.LiveSurfaceViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class NaraLiveActivityMirroringPolishTest {

    @get:Rule
    val compose = createComposeRule()

    @Test
    fun liveActivityPillAdaptsAcrossAllThreeStatesAndHidesWithKeyboard() {
        var deviceClicks = 0
        var agentClicks = 0
        var device by mutableStateOf<NaraLiveActivityDevice?>(
            NaraLiveActivityDevice(label = "Pixel 8", count = 1, onClick = { deviceClicks += 1 }),
        )
        var activeAgents by mutableStateOf(0)
        var totalAgents by mutableStateOf(0)
        var keyboardVisible by mutableStateOf(false)

        compose.setContent {
            AgentFlowTheme {
                Box(modifier = Modifier.fillMaxWidth()) {
                    NaraLiveActivityPill(
                        device = device,
                        activeAgents = activeAgents,
                        totalAgents = totalAgents,
                        onOpenAgents = { agentClicks += 1 },
                        keyboardVisible = keyboardVisible,
                    )
                }
            }
        }

        compose.onNodeWithTag("nara-live-activity-pill").assertIsDisplayed()
        compose.onNodeWithTag("nara-live-activity-device").assertIsDisplayed().performClick()
        compose.onNodeWithText("Pixel 8").assertIsDisplayed()
        compose.onAllNodesWithTag("nara-live-activity-agents").assertCountEquals(0)
        compose.onAllNodesWithTag("nara-live-activity-divider").assertCountEquals(0)
        assertEquals(1, deviceClicks)

        compose.runOnIdle {
            device = null
            activeAgents = 2
            totalAgents = 4
        }
        compose.onNodeWithTag("nara-live-activity-agents").assertIsDisplayed().performClick()
        compose.onNodeWithText("2/4 실행 중").assertIsDisplayed()
        compose.onAllNodesWithTag("nara-live-activity-device").assertCountEquals(0)
        compose.onAllNodesWithTag("nara-live-activity-divider").assertCountEquals(0)
        assertEquals(1, agentClicks)

        compose.runOnIdle {
            device = NaraLiveActivityDevice(label = "기기 2대", count = 2, onClick = { deviceClicks += 1 })
            activeAgents = 3
            totalAgents = 4
        }
        compose.onNodeWithTag("nara-live-activity-device").assertIsDisplayed().performClick()
        compose.onNodeWithTag("nara-live-activity-divider").assertIsDisplayed()
        compose.onNodeWithTag("nara-live-activity-agents").assertIsDisplayed().performClick()
        compose.onNodeWithText("3/4").assertIsDisplayed()
        assertEquals(2, deviceClicks)
        assertEquals(2, agentClicks)

        compose.runOnIdle { keyboardVisible = true }
        compose.onAllNodesWithTag("nara-live-activity-pill").assertCountEquals(0)
    }

    @Test
    fun agentsSheetShowsCountStopsAgentAndOpensInlineDetail() {
        var stoppedId: String? = null
        var dismissedNoticeId: String? = null
        val items = listOf(
            NaraAgentRowItem(
                id = "a1",
                title = "Android 레이아웃 점검",
                status = NaraAgentItemStatus.RUNNING,
                meta = "진행 중 · 1분 12초",
                detailFields = listOf("상태" to "진행 중", "유형" to "worker"),
                canStop = true,
            ),
            NaraAgentRowItem(
                id = "a2",
                title = "문서 정리",
                status = NaraAgentItemStatus.DONE,
                meta = "완료",
                noticeMessage = "정리 완료",
            ),
        )

        compose.setContent {
            AgentFlowTheme {
                NaraAgentsSheet(
                    items = items,
                    onDismiss = {},
                    onStopAgent = { stoppedId = it },
                    onDismissNotice = { dismissedNoticeId = it },
                )
            }
        }

        compose.onNodeWithText("에이전트 · 1개 실행 중").assertIsDisplayed()
        compose.onNodeWithTag("nara-agent-stop-a1").assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertEquals("a1", stoppedId)
        compose.onNodeWithTag("nara-agent-notice-dismiss-a2").performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertEquals("a2", dismissedNoticeId)

        compose.onNodeWithTag("nara-agent-detail-a1").performSemanticsAction(SemanticsActions.OnClick)
        compose.onNodeWithTag("nara-agent-detail-view").assertIsDisplayed()
        compose.onNodeWithText("에이전트 상세").assertIsDisplayed()
        compose.onNodeWithText("worker").assertIsDisplayed()
        compose.onNodeWithTag("nara-agent-detail-back").performSemanticsAction(SemanticsActions.OnClick)
        compose.onNodeWithText("에이전트 · 1개 실행 중").assertIsDisplayed()
    }

    @Test
    fun minimalMirroringBarRoutesMoreMenuActionsAndRotatesViewport() {
        var reloaded = 0
        var swiped = 0
        var stoppedSurface: String? = null
        var openedPicker = 0
        val androidSurface = LiveSurfaceSummary(
            surfaceId = "s-and",
            sessionId = "sess-1",
            kind = LiveSurfaceKind.ANDROID,
            state = LiveSurfaceState.LIVE,
            displayName = "Pixel 8",
            actions = LiveSurfaceActionCapabilities(tap = true, swipe = true, unicodeText = true, home = true, back = true),
            controlEpoch = 1L,
            canControl = true,
            geometry = LiveSurfaceGeometry(width = 360, height = 780, rotationDeg = 0),
        )
        val iosSurface = androidSurface.copy(surfaceId = "s-ios", kind = LiveSurfaceKind.IOS, displayName = "iPhone 17")
        val state = LiveSurfaceUiState(
            sessionId = "sess-1",
            capabilities = LiveSurfaceCapabilities(
                surface = LiveCapabilityState.Available,
                android = LiveCapabilityState.Available,
                ios = LiveCapabilityState.Available,
                chrome = LiveCapabilityState.Available,
                remoteControl = LiveCapabilityState.Available,
            ),
            isReadOnly = false,
            surfaces = persistentListOf(androidSurface, iosSurface),
            activeSurfaceId = "s-and",
            isOpen = true,
            connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
        )

        compose.setContent {
            AgentFlowTheme {
                LiveSurfaceMirrorContent(
                    state = state,
                    frameBytes = null,
                    onClose = {},
                    onSwitchSurface = {},
                    onReconnect = { reloaded += 1 },
                    onClaimControl = {},
                    onReleaseControl = {},
                    onTap = { _, _ -> },
                    onSwipe = { _, _, _, _, _ -> swiped += 1 },
                    onKey = {},
                    onToggleTextInput = {},
                    onEditTextDraft = {},
                    onSubmitText = {},
                    onCaptureScreenshot = {},
                    onOpenPicker = { openedPicker += 1 },
                    onStopSurface = { stoppedSurface = it },
                )
            }
        }

        compose.onNodeWithTag("live-surface-floating-bar").assertIsDisplayed()
        compose.onNodeWithTag("live-surface-close").assertIsDisplayed()
        compose.onNodeWithTag("live-surface-switch").assertIsDisplayed()
        compose.onNodeWithTag("live-surface-home").assertIsDisplayed()
        compose.onNodeWithTag("live-surface-more").assertIsDisplayed()

        val initialBounds = compose.onNodeWithTag("live-surface-viewport").getUnclippedBoundsInRoot()
        assertTrue(initialBounds.height > initialBounds.width)

        compose.onNodeWithTag("live-surface-more").performClick()
        compose.onNodeWithText("스트림 새로고침").assertIsDisplayed()
        compose.onNodeWithTag("live-surface-action-reload").assertIsDisplayed().performClick()
        assertEquals(1, reloaded)

        compose.onNodeWithTag("live-surface-more").performClick()
        compose.onNodeWithText("최근 앱").assertIsDisplayed()
        compose.onNodeWithTag("live-surface-action-recents").assertIsDisplayed().performClick()
        assertEquals(1, swiped)

        compose.onNodeWithTag("live-surface-more").performClick()
        compose.onNodeWithTag("live-surface-action-rotate").assertIsDisplayed().performClick()
        val rotatedBounds = compose.onNodeWithTag("live-surface-viewport").getUnclippedBoundsInRoot()
        assertTrue(rotatedBounds.width > rotatedBounds.height)

        compose.onNodeWithTag("live-surface-more").performClick()
        compose.onNodeWithTag("live-surface-action-switch").assertIsDisplayed().performClick()
        compose.onNodeWithTag("live-surface-switch-item-s-ios").assertIsDisplayed()
        assertEquals(0, openedPicker)
        compose.onNodeWithTag("live-surface-switch-item-s-ios").performClick()

        compose.onNodeWithTag("live-surface-more").performClick()
        compose.onNodeWithTag("live-surface-action-stop").assertIsDisplayed()
        compose.onNodeWithText("미러링 종료").assertIsDisplayed()
        compose.onAllNodesWithText("기기 종료").assertCountEquals(0)
        compose.onNodeWithTag("live-surface-action-stop").performClick()
        assertEquals("s-and", stoppedSurface)
    }

    @Test
    fun rotatedCoordinateMappingUsesFittedRectAndInverse90DegreeRotation() {
        val outsideTop = mapViewportPointToSurface(
            pointX = 360f,
            pointY = 100f,
            containerWidth = 720f,
            containerHeight = 720f,
            imageWidth = 360f,
            imageHeight = 720f,
            isRotated = true,
            clampToBounds = false,
        )
        assertNull(outsideTop)

        val rotatedMapped = mapViewportPointToSurface(
            pointX = 648f,
            pointY = 36f,
            containerWidth = 720f,
            containerHeight = 360f,
            imageWidth = 360f,
            imageHeight = 720f,
            isRotated = true,
            clampToBounds = false,
        )
        requireNotNull(rotatedMapped)
        assertEquals(0.1, rotatedMapped.first, 0.001)
        assertEquals(0.1, rotatedMapped.second, 0.001)

        val unrotatedCenter = mapViewportPointToSurface(
            pointX = 360f,
            pointY = 360f,
            containerWidth = 720f,
            containerHeight = 720f,
            imageWidth = 360f,
            imageHeight = 720f,
            isRotated = false,
            clampToBounds = false,
        )
        requireNotNull(unrotatedCenter)
        assertEquals(0.5, unrotatedCenter.first, 0.001)
        assertEquals(0.5, unrotatedCenter.second, 0.001)
    }

    @Test
    fun recentsMenuHiddenOnChromeAndSingleSurfaceSwitchOpensPicker() {
        var openedPicker = 0
        val chromeSurface = LiveSurfaceSummary(
            surfaceId = "s-chrome",
            sessionId = "sess-1",
            kind = LiveSurfaceKind.CHROME,
            state = LiveSurfaceState.LIVE,
            displayName = "Chrome",
            actions = LiveSurfaceActionCapabilities(tap = true, swipe = true, unicodeText = true, home = true, back = true),
            controlEpoch = 1L,
            canControl = true,
        )
        val state = LiveSurfaceUiState(
            sessionId = "sess-1",
            capabilities = ALL_LIVE_CAPABILITIES,
            isReadOnly = false,
            surfaces = persistentListOf(chromeSurface),
            activeSurfaceId = "s-chrome",
            isOpen = true,
            connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
        )
        compose.setContent {
            AgentFlowTheme {
                LiveSurfaceMirrorContent(
                    state = state,
                    frameBytes = null,
                    onClose = {},
                    onSwitchSurface = {},
                    onReconnect = {},
                    onClaimControl = {},
                    onReleaseControl = {},
                    onTap = { _, _ -> },
                    onKey = {},
                    onToggleTextInput = {},
                    onEditTextDraft = {},
                    onSubmitText = {},
                    onCaptureScreenshot = {},
                    onOpenPicker = { openedPicker += 1 },
                )
            }
        }
        compose.onNodeWithTag("live-surface-more").performClick()
        compose.onAllNodesWithTag("live-surface-action-recents").assertCountEquals(0)
        compose.onNodeWithTag("live-surface-action-switch").performClick()
        assertEquals(1, openedPicker)
    }

    @Test
    fun liveActivityScrollDockCoversAllFourStatesAndTouchTarget() {
        var scrolled = 0
        var device by mutableStateOf<NaraLiveActivityDevice?>(
            NaraLiveActivityDevice(label = "매우 긴 에뮬레이터 이름 Pixel 10 Pro XL Ultra", count = 1, onClick = {}),
        )
        var canScrollToBottom by mutableStateOf(false)
        var keyboardVisible by mutableStateOf(false)

        compose.setContent {
            AgentFlowTheme {
                NaraLiveActivityScrollDock(
                    device = device,
                    activeAgents = 0,
                    totalAgents = 0,
                    onOpenAgents = {},
                    canScrollToBottom = canScrollToBottom,
                    onScrollToBottom = { scrolled += 1 },
                    keyboardVisible = keyboardVisible,
                )
            }
        }

        compose.onNodeWithTag("nara-live-activity-pill").assertIsDisplayed()
        compose.onNodeWithTag("nara-live-activity-device-dot", useUnmergedTree = true).assertIsDisplayed()
        compose.onAllNodesWithTag("nara-scroll-to-bottom-btn").assertCountEquals(0)

        compose.runOnIdle { canScrollToBottom = true }
        val btn = compose.onNodeWithTag("nara-scroll-to-bottom-btn").assertIsDisplayed()
        val bounds = btn.getUnclippedBoundsInRoot()
        assertTrue(bounds.width >= 44.dp && bounds.height >= 44.dp)
        btn.performClick()
        assertEquals(1, scrolled)
        compose.onNodeWithTag("nara-live-activity-pill").assertIsDisplayed()

        compose.runOnIdle { device = null }
        compose.onAllNodesWithTag("nara-live-activity-pill").assertCountEquals(0)
        compose.onNodeWithTag("nara-scroll-to-bottom-btn").assertIsDisplayed()

        compose.runOnIdle { canScrollToBottom = false }
        compose.onAllNodesWithTag("nara-activity-scroll-dock").assertCountEquals(0)

        compose.runOnIdle {
            device = NaraLiveActivityDevice(label = "Pixel 8", count = 1, onClick = {})
            canScrollToBottom = true
            keyboardVisible = true
        }
        compose.onAllNodesWithTag("nara-activity-scroll-dock").assertCountEquals(0)
    }

    @Test
    fun agentsSheetBackButtonIsLeadingAndBackHandlerReturnsToList() {
        var backAction: (() -> Unit)? = null
        val items = listOf(
            NaraAgentRowItem(
                id = "a1",
                title = "작업 1",
                status = NaraAgentItemStatus.RUNNING,
            ),
        )
        compose.setContent {
            AgentFlowTheme {
                ProvideNaraSheetHost(
                    backHandler = { enabled, onBack ->
                        backAction = if (enabled) onBack else null
                    },
                ) {
                    NaraAgentsSheet(items = items, onDismiss = {})
                }
            }
        }
        compose.onNodeWithTag("nara-agent-detail-a1").performSemanticsAction(SemanticsActions.OnClick)
        val backBounds = compose.onNodeWithTag("nara-agent-detail-back").assertIsDisplayed().getUnclippedBoundsInRoot()
        val titleBounds = compose.onNodeWithText("에이전트 상세").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue(backBounds.right <= titleBounds.left + 1.dp)
        compose.runOnIdle { backAction?.invoke() }
        compose.onNodeWithText("에이전트 · 1개 실행 중").assertIsDisplayed()
    }

    @Test
    fun sessionCompactNoticesRendersNothingWhenEnabledAndEmpty() {
        compose.setContent {
            AgentFlowTheme {
                SessionCompactNotices(
                    enabled = true,
                    blockedReason = "차단 사유 무시",
                    noticeMessage = null,
                    errorMessage = null,
                    modifier = Modifier.testTag("compact-notices-empty"),
                )
            }
        }
        compose.onAllNodesWithTag("compact-notices-empty").assertCountEquals(0)
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun subscriptionStripRendersAllProvidersUntruncatedInLightAndDarkAt360dp() {
        val limits = listOf(
            SubscriptionLimit(
                provider = "codex",
                accountId = "cx1",
                displayName = "Codex",
                accountLabel = null,
                source = "host",
                state = "available",
                remainingPercent = 62,
                observedAtEpochMs = null,
                resetsAtEpochMs = null,
                windowId = null,
            ),
            SubscriptionLimit(
                provider = "claude",
                accountId = "cl1",
                displayName = "Claude",
                accountLabel = null,
                source = "host",
                state = "available",
                remainingPercent = 80,
                observedAtEpochMs = null,
                resetsAtEpochMs = null,
                windowId = null,
            ),
            SubscriptionLimit(
                provider = "agy",
                accountId = "ag1",
                displayName = "Antigravity",
                accountLabel = null,
                source = "host",
                state = "unknown",
                remainingPercent = null,
                observedAtEpochMs = null,
                resetsAtEpochMs = null,
                windowId = null,
            ),
        )
        var dark by mutableStateOf(false)

        compose.setContent {
            AgentFlowTheme(darkTheme = dark) {
                Box(modifier = Modifier.fillMaxWidth().padding(horizontal = AgentFlowSpacing.s4u)) {
                    SubscriptionStrip(
                        state = Loadable.Loaded(limits),
                        onReport = {},
                        onRetry = {},
                    )
                }
            }
        }

        listOf(false, true).forEach { isDark ->
            compose.runOnIdle { dark = isDark }
            compose.waitForIdle()
            listOf("Codex", "Claude", "Antigravity", "미확인", "내 사용량").forEach { label ->
                val node = compose.onNodeWithText(label, substring = true)
                node.assertIsDisplayed()
                val layoutResults = mutableListOf<TextLayoutResult>()
                val fetched = node.fetchSemanticsNode()
                fetched.config[SemanticsActions.GetTextLayoutResult].action?.invoke(layoutResults)
                assertTrue("Expected text layout for $label", layoutResults.isNotEmpty())
                val result = layoutResults.first()
                assertFalse(
                    "Text '$label' overflowed vertically in ${if (isDark) "dark" else "light"} mode (lineCount=${result.lineCount})",
                    result.didOverflowHeight,
                )
                for (line in 0 until result.lineCount) {
                    assertTrue(
                        "Text '$label' line $line exceeded maxWidth in ${if (isDark) "dark" else "light"} mode (right=${result.getLineRight(line)}, maxW=${result.layoutInput.constraints.maxWidth})",
                        result.getLineRight(line) <= result.layoutInput.constraints.maxWidth + 0.5f,
                    )
                }
            }
            val agyCardBounds = compose.onNodeWithTag("subscription-card-agy-ag1").getUnclippedBoundsInRoot()
            assertTrue(agyCardBounds.height >= 44.dp)
            val usageBounds = compose.onNodeWithTag("subscription-usage-button").getUnclippedBoundsInRoot()
            assertTrue(usageBounds.height >= 44.dp)
        }
    }

    @Test
    fun accountFailoverPanelHidesDuplicateSectionTitleWhenDisabled() {
        val snapshot = AccountFailoverSnapshot(
            policies = persistentMapOf(),
            accounts = persistentListOf(
                ProviderAccountItem(
                    id = "cx1",
                    provider = ProviderId("codex"),
                    label = "계정 1",
                    authMode = "subscription_cli",
                    enabled = true,
                    priority = 0,
                    defaultDisplayNumber = 1,
                    verificationState = "verified",
                ),
            ),
            allowConversationAccountSwitch = false,
            providers = testProviders,
        )
        val uiState = AccountFailoverUiState(slices = AccountFailoverProjection.buildSlices(snapshot))

        compose.setContent {
            AgentFlowTheme {
                AccountFailoverSectionPanel(
                    stateProvider = { uiState },
                    onRetryLoad = {},
                    hostName = "Studio Mac",
                    showSectionTitle = false,
                )
            }
        }

        compose.onAllNodesWithText("연결 계정").assertCountEquals(0)
        compose.onNodeWithTag("mobile-troubleshoot-btn").assertIsDisplayed()
    }

    @Test
    fun projectlessSessionUsesGenericPlaceholderAndSingleLineTopActions() {
        var sessionState by mutableStateOf(
            ProjectSessionUiState(
                sessionId = "sess-general",
                projectName = "",
                session = ProjectSessionSummary("sess-general", projectId = "", title = "일반 대화", status = "idle"),
            ),
        )

        compose.setContent {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = sessionState,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    compactAction = {
                        SessionCompactAction(
                            enabled = true,
                            isCompacting = false,
                            noticeMessage = null,
                            errorMessage = null,
                            showNotices = false,
                            onCompact = {},
                        )
                    },
                )
            }
        }

        compose.onNodeWithText("무엇을 할까요?").assertIsDisplayed()
        compose.onAllNodesWithText("이어서 시키기").assertCountEquals(0)

        compose.onNodeWithTag("nara-part-head").assertIsDisplayed()
        compose.onNodeWithText("일반 대화").assertIsDisplayed().performClick()
        listOf("이전 지시 찾기" to "project-session-recall-search-button", "세션 압축" to "project-session-compact-button").forEach { (label, tag) ->
            val node = compose.onNode(hasText(label) and hasAnyAncestor(hasTestTag(tag)), useUnmergedTree = true)
            val layoutResults = mutableListOf<TextLayoutResult>()
            node.fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action?.invoke(layoutResults)
            assertTrue("Expected layout result for $label", layoutResults.isNotEmpty())
            assertEquals("Button '$label' must stay single-line at 360dp", 1, layoutResults.first().lineCount)
        }

        compose.runOnIdle {
            sessionState = sessionState.copy(
                session = ProjectSessionSummary("sess-general", projectId = "proj-1", title = "프로젝트 대화", status = "idle"),
            )
        }
        compose.onNodeWithText("무엇을 할까요?").assertIsDisplayed()
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun liveSurfaceViewModelStopSurfaceAndSwitchToPickerCallRepository() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val closedStreams = mutableListOf<String>()
            val deleted = mutableListOf<String>()
            val s1 = LiveSurfaceSummary(
                surfaceId = "s-1",
                sessionId = "sess-1",
                kind = LiveSurfaceKind.ANDROID,
                state = LiveSurfaceState.LIVE,
                displayName = "Pixel 8",
                canControl = true,
            )
            var currentSurfaces = listOf(s1)
            val repo = object : LiveSurfaceRepository {
                override suspend fun listSurfaces(sessionId: String): Result<List<LiveSurfaceSummary>> =
                    Result.success(currentSurfaces)
                override suspend fun createSurface(
                    sessionId: String,
                    kind: LiveSurfaceKind,
                    targetId: String?,
                ): Result<LiveSurfaceSummary> = Result.success(s1)
                override suspend fun deleteSurface(surfaceId: String): Result<Unit> {
                    deleted += surfaceId
                    currentSurfaces = currentSurfaces.filterNot { it.surfaceId == surfaceId }
                    return Result.success(Unit)
                }
                override suspend fun listAndroidTargets(): Result<List<LiveSurfaceTarget>> =
                    Result.success(emptyList())
                override suspend fun issueTicket(surfaceId: String): Result<LiveSurfaceTicket> =
                    Result.success(LiveSurfaceTicket(surfaceId, "t", "/ws", "", 30L, "live_surface", true))
                override fun openStream(
                    ticket: LiveSurfaceTicket,
                    listener: LiveSurfaceEventListener,
                ): Result<LiveSurfaceStreamSession> = Result.success(
                    object : LiveSurfaceStreamSession {
                        override fun claimControl(expectedEpoch: Long): Boolean = true
                        override fun releaseControl(controlEpoch: Long): Boolean = true
                        override fun sendInput(controlEpoch: Long, action: com.agentflow.mobile.core.model.LiveSurfaceInputAction): String? = "1"
                        override fun pause(reason: String): Boolean = true
                        override fun resume(): Boolean = true
                        override fun close(reason: String) {
                            closedStreams += reason
                        }
                    },
                )
            }
            val vm = LiveSurfaceViewModel(repo)
            vm.attachSession(
                "sess-1",
                LiveSurfaceCapabilities(
                    surface = LiveCapabilityState.Available,
                    android = LiveCapabilityState.Available,
                    ios = LiveCapabilityState.Available,
                    chrome = LiveCapabilityState.Available,
                    remoteControl = LiveCapabilityState.Available,
                ),
                isReadOnly = false,
            )
            runCurrent()
            vm.openOverlay("s-1")
            runCurrent()
            assertTrue(vm.state.value.isOpen)

            vm.switchToPicker()
            runCurrent()
            assertTrue(vm.state.value.isOpen)
            assertTrue(vm.state.value.pickerOpen)
            assertTrue(closedStreams.isEmpty())

            vm.closePicker()
            runCurrent()
            assertTrue(vm.state.value.isOpen)
            assertFalse(vm.state.value.pickerOpen)
            assertTrue(closedStreams.isEmpty())

            vm.stopSurface("s-1")
            runCurrent()
            assertEquals(listOf("s-1"), deleted)
            assertTrue(vm.state.value.surfaces.isEmpty())
            assertFalse(vm.state.value.isOpen)
            assertEquals("미러링을 종료했어요.", vm.state.value.noticeMessage)
            vm.detachSession()
        } finally {
            Dispatchers.resetMain()
        }
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun stopSurfaceGuardsDuplicatesHandlesEndedRace404StaleListAndRecentsClaim() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val s1 = LiveSurfaceSummary(
                surfaceId = "s-1",
                sessionId = "sess-1",
                kind = LiveSurfaceKind.ANDROID,
                state = LiveSurfaceState.LIVE,
                displayName = "Pixel 8",
                actions = LiveSurfaceActionCapabilities(tap = true, swipe = true, home = true, back = true),
                controlEpoch = 1L,
                canControl = true,
            )
            val s2 = s1.copy(surfaceId = "s-2", displayName = "iPhone 17", kind = LiveSurfaceKind.IOS)
            val deleteGate = CompletableDeferred<Result<Unit>>()
            val listGate = CompletableDeferred<Result<List<LiveSurfaceSummary>>>()
            var serverSurfaces = listOf(s1, s2)
            var deleteCalls = 0
            var listCalls = 0
            var streamListener: LiveSurfaceEventListener? = null
            var claims = 0
            val sentActions = mutableListOf<com.agentflow.mobile.core.model.LiveSurfaceInputAction>()
            val repo = object : LiveSurfaceRepository {
                override suspend fun listSurfaces(sessionId: String): Result<List<LiveSurfaceSummary>> {
                    listCalls += 1
                    return if (listCalls == 2) listGate.await() else Result.success(serverSurfaces)
                }
                override suspend fun createSurface(
                    sessionId: String,
                    kind: LiveSurfaceKind,
                    targetId: String?,
                ): Result<LiveSurfaceSummary> = Result.success(s1)
                override suspend fun deleteSurface(surfaceId: String): Result<Unit> {
                    deleteCalls += 1
                    return if (surfaceId == "s-1") {
                        val result = deleteGate.await()
                        if (result.isSuccess) {
                            serverSurfaces = serverSurfaces.filterNot { it.surfaceId == surfaceId }
                        }
                        result
                    } else {
                        serverSurfaces = serverSurfaces.filterNot { it.surfaceId == surfaceId }
                        Result.failure(LiveSurfaceHttpException(404, "not_found", "already gone"))
                    }
                }
                override suspend fun listAndroidTargets(): Result<List<LiveSurfaceTarget>> =
                    Result.success(emptyList())
                override suspend fun issueTicket(surfaceId: String): Result<LiveSurfaceTicket> =
                    Result.success(LiveSurfaceTicket(surfaceId, "t", "/ws", "", 30L, "live_surface", true))
                override fun openStream(
                    ticket: LiveSurfaceTicket,
                    listener: LiveSurfaceEventListener,
                ): Result<LiveSurfaceStreamSession> {
                    streamListener = listener
                    return Result.success(
                        object : LiveSurfaceStreamSession {
                            override fun claimControl(expectedEpoch: Long): Boolean {
                                claims += 1
                                return true
                            }
                            override fun releaseControl(controlEpoch: Long): Boolean = true
                            override fun sendInput(
                                controlEpoch: Long,
                                action: com.agentflow.mobile.core.model.LiveSurfaceInputAction,
                            ): String {
                                sentActions += action
                                return "1"
                            }
                            override fun pause(reason: String): Boolean = true
                            override fun resume(): Boolean = true
                            override fun close(reason: String) = Unit
                        },
                    )
                }
            }
            val vm = LiveSurfaceViewModel(repo)
            vm.attachSession("sess-1", ALL_LIVE_CAPABILITIES, isReadOnly = false)
            runCurrent()
            vm.openOverlay("s-1")
            runCurrent()
            streamListener?.onConnected()
            runCurrent()

            vm.openRecents()
            runCurrent()
            assertEquals(1, claims)
            streamListener?.onControlChanged("s-1", 2L, com.agentflow.mobile.core.model.LiveSurfaceControlOwner.USER, "me", true)
            runCurrent()
            assertEquals(1, sentActions.size)
            assertTrue(sentActions.first() is com.agentflow.mobile.core.model.LiveSurfaceInputAction.Swipe)

            vm.stopSurface("s-1")
            vm.stopSurface("s-1")
            runCurrent()
            assertEquals(1, deleteCalls)

            streamListener?.onEnded("surface_deleted", "deleted")
            runCurrent()
            assertNull(vm.state.value.openFailure)
            assertNull(vm.state.value.errorMessage)
            assertFalse(vm.state.value.pickerOpen)
            assertEquals("s-2", vm.state.value.activeSurfaceId)

            deleteGate.complete(Result.success(Unit))
            runCurrent()
            listGate.complete(Result.success(listOf(s1, s2)))
            runCurrent()
            assertTrue(vm.state.value.surfaces.none { it.surfaceId == "s-1" })

            vm.stopSurface("s-2")
            runCurrent()
            assertNull(vm.state.value.errorMessage)
            assertEquals("미러링을 종료했어요.", vm.state.value.noticeMessage)
            vm.detachSession()
        } finally {
            Dispatchers.resetMain()
        }
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun stopSurfaceDoesNotTreatDisconnectOrTransientErrorAsDeletedAndRestoresOn500() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val s1 = LiveSurfaceSummary(
                surfaceId = "s-1",
                sessionId = "sess-1",
                kind = LiveSurfaceKind.ANDROID,
                state = LiveSurfaceState.LIVE,
                displayName = "Pixel 8",
                canControl = true,
            )
            val deleteGate = CompletableDeferred<Result<Unit>>()
            var streamListener: LiveSurfaceEventListener? = null
            var listCalls = 0
            val repo = object : LiveSurfaceRepository {
                override suspend fun listSurfaces(sessionId: String): Result<List<LiveSurfaceSummary>> {
                    listCalls += 1
                    return Result.success(listOf(s1))
                }
                override suspend fun createSurface(
                    sessionId: String,
                    kind: LiveSurfaceKind,
                    targetId: String?,
                ): Result<LiveSurfaceSummary> = Result.success(s1)
                override suspend fun deleteSurface(surfaceId: String): Result<Unit> = deleteGate.await()
                override suspend fun listAndroidTargets(): Result<List<LiveSurfaceTarget>> =
                    Result.success(emptyList())
                override suspend fun issueTicket(surfaceId: String): Result<LiveSurfaceTicket> =
                    Result.success(LiveSurfaceTicket(surfaceId, "t", "/ws", "", 30L, "live_surface", true))
                override fun openStream(
                    ticket: LiveSurfaceTicket,
                    listener: LiveSurfaceEventListener,
                ): Result<LiveSurfaceStreamSession> {
                    streamListener = listener
                    return Result.success(
                        object : LiveSurfaceStreamSession {
                            override fun claimControl(expectedEpoch: Long): Boolean = true
                            override fun releaseControl(controlEpoch: Long): Boolean = true
                            override fun sendInput(
                                controlEpoch: Long,
                                action: com.agentflow.mobile.core.model.LiveSurfaceInputAction,
                            ): String? = "1"
                            override fun pause(reason: String): Boolean = true
                            override fun resume(): Boolean = true
                            override fun close(reason: String) = Unit
                        },
                    )
                }
            }
            val vm = LiveSurfaceViewModel(repo)
            vm.attachSession("sess-1", ALL_LIVE_CAPABILITIES, isReadOnly = false)
            runCurrent()
            vm.openOverlay("s-1")
            runCurrent()
            streamListener?.onConnected()
            runCurrent()
            val listsBeforeStop = listCalls

            vm.stopSurface("s-1")
            runCurrent()
            streamListener?.onError("internal_error", "transient", true)
            runCurrent()
            streamListener?.onDisconnected("network drop")
            runCurrent()
            assertEquals("s-1", vm.state.value.activeSurfaceId)
            assertTrue(vm.state.value.surfaces.any { it.surfaceId == "s-1" })
            assertTrue(vm.state.value.isOpen)
            assertEquals(LiveSurfaceConnectionStatus.CONNECTED, vm.state.value.connectionStatus)
            assertFalse(vm.state.value.noticeMessage == "미러링을 종료했어요.")

            deleteGate.complete(Result.failure(LiveSurfaceHttpException(500, "server error", "internal_error")))
            runCurrent()
            assertTrue(listCalls > listsBeforeStop)
            assertTrue(vm.state.value.surfaces.any { it.surfaceId == "s-1" })
            assertEquals("s-1", vm.state.value.activeSurfaceId)
            assertEquals(LiveSurfaceConnectionStatus.DISCONNECTED, vm.state.value.connectionStatus)
            assertTrue(!vm.state.value.errorMessage.isNullOrBlank())
            assertFalse(vm.state.value.noticeMessage == "미러링을 종료했어요.")
            vm.detachSession()
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun projectSessionScreenShowsScrollToBottomOverlayWithQuestionDockWithoutShrinkingList() {
        val messages = (1..30).map { idx ->
            com.agentflow.mobile.core.model.ProjectSessionMessage(
                messageId = "m-$idx",
                role = if (idx % 2 == 0) com.agentflow.mobile.core.model.BotChatRole.ASSISTANT else com.agentflow.mobile.core.model.BotChatRole.USER,
                content = "긴 대화 내용 항목 $idx 입니다. 스크롤해서 맨 위로 올라갔을 때 하단 버튼이 겹치지 않고 유지되는지 확인합니다.",
            )
        }
        val questionMessage = com.agentflow.mobile.core.model.ProjectSessionMessage(
            messageId = "m-q",
            role = com.agentflow.mobile.core.model.BotChatRole.ASSISTANT,
            content = "확인할 질문입니다.",
            userQuestion = com.agentflow.mobile.core.model.SessionUserQuestion(
                requestId = "req-1",
                status = "in_progress",
                questions = persistentListOf(
                    com.agentflow.mobile.core.model.SessionQuestion(
                        id = "q1",
                        question = "어느 방식을 사용할까요?",
                        options = persistentListOf(
                            com.agentflow.mobile.core.model.SessionQuestionOption(id = "o1", label = "오버레이"),
                            com.agentflow.mobile.core.model.SessionQuestionOption(id = "o2", label = "기존"),
                        ),
                    ),
                ),
            ),
        )
        val liveState = LiveSurfaceUiState(
            sessionId = "sess-overlay-dock",
            capabilities = ALL_LIVE_CAPABILITIES,
            isReadOnly = false,
            surfaces = persistentListOf(
                LiveSurfaceSummary(
                    surfaceId = "s-1",
                    sessionId = "sess-overlay-dock",
                    kind = LiveSurfaceKind.ANDROID,
                    state = LiveSurfaceState.LIVE,
                    displayName = "Pixel 8",
                    canControl = true,
                ),
            ),
            activeSurfaceId = "s-1",
        )
        val baseState = ProjectSessionUiState(
            sessionId = "sess-overlay-dock",
            session = ProjectSessionSummary("sess-overlay-dock", projectId = "", title = "오버레이 테스트", status = "idle"),
            messages = (messages + questionMessage).let { kotlinx.collections.immutable.persistentListOf(*it.toTypedArray()) },
        )
        compose.setContent {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = baseState,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    onAnswerQuestion = { _, _ -> },
                    liveSurfaceState = liveState,
                )
            }
        }
        compose.waitForIdle()
        val listNode = compose.onNode(androidx.compose.ui.test.hasScrollToIndexAction())
        val initialHeight = listNode.getUnclippedBoundsInRoot().height
        listNode.performTouchInput { swipeDown() }
        compose.waitForIdle()
        listNode.performTouchInput { swipeDown() }
        compose.waitUntil(timeoutMillis = 5_000L) {
            compose.onAllNodesWithTag("nara-scroll-to-bottom-btn").fetchSemanticsNodes().isNotEmpty()
        }
        val scrolledHeight = listNode.getUnclippedBoundsInRoot().height
        assertEquals(initialHeight.value, scrolledHeight.value, 0.5f)
        compose.onAllNodesWithTag("nara-live-activity-pill").assertCountEquals(0)
        compose.onNodeWithTag("nara-scroll-to-bottom-btn").assertIsDisplayed()
    }
}
