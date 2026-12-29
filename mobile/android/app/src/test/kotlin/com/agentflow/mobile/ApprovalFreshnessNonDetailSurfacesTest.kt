package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalReadFailureKind
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.domain.mvi.HomeReducer
import com.agentflow.mobile.domain.mvi.HomeUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.navigation.TopLevelTab
import com.agentflow.mobile.ui.buildTopLevelTabSpecs
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import com.agentflow.mobile.ui.screens.approvalReadState
import com.agentflow.mobile.ui.screens.hasAuthoritativeApprovals
import com.agentflow.mobile.ui.screens.visibleApprovals
import com.agentflow.mobile.ui.screens.visibleBotApprovals
import com.agentflow.mobile.ui.screens.visiblePendingConfirmCount
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ApprovalFreshnessNonDetailSurfacesTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val nowMs = 1_797_077_679_232L

    private fun host() = HostProfile(
        id = "host-1478",
        displayName = "Studio Mac",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
    )

    private fun sampleBot() = BotSummary(
        botId = "bot-slack",
        slug = "slack-bot",
        displayName = "Slack Bot",
        role = "comms",
        cardState = CardState.IDLE,
        characterState = BotCharacterState.IDLE,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
        stateRaw = "active",
        hasServerSlug = true,
    )

    private fun sampleApproval() = BotApprovalItem(
        approvalId = "apr-remote-1",
        botId = "bot-slack",
        botDisplayName = "Slack Bot",
        runId = "run-1",
        actionId = "slack.send",
        descriptor = ActionDescriptor(
            toolName = "slack.send",
            actionClass = ActionClass.SEND,
            target = "C_TEST",
            payloadSha256 = "a".repeat(64),
            policyEpoch = 1,
            reversible = false,
            tainted = false,
        ),
        botProseNote = "다른 기기에서 처리될 수 있는 전송 승인입니다.",
        createdAtEpochMs = nowMs - 300_000L,
        expiresAtEpochMs = nowMs + 600_000L,
        cardId = "apr:apr-remote-1",
    )

    private fun workingTaskCard() = BoardCard(
        id = "run:proj-1:run-work",
        title = "빌드 실행 중",
        meta = "proj-1",
        cardState = CardState.WORKING,
        waitingKind = WaitingKind.NONE,
        runId = "run-work",
    )

    private fun snapshot(
        approvals: List<BotApprovalItem>,
        extraCards: List<BoardCard> = emptyList(),
        feedState: ApprovalFeedState = ApprovalFeedState.Loaded(approvals),
    ): DeskSnapshot = DeskSnapshot(
        serverVersion = "0.8.0",
        generatedAt = "2026-12-16T04:00:00Z",
        estop = EstopState(active = false),
        bots = listOf(sampleBot()),
        approvals = approvals,
        rooms = emptyList(),
        boardCards = DeskMappers.mapBoard(null, approvals, nowMs) + extraCards,
        notifications = emptyList(),
        evidence = emptyList(),
        orchestratorSessionId = "sess-1478",
        approvalFeedState = feedState,
    )

    @Test
    fun tabBadgeHomeAttentionAndBotThreadShareFreshnessAcrossDisconnectRetryAndRemoteResolution() {
        val approval = sampleApproval()
        val working = workingTaskCard()
        val initialSnapshot = snapshot(listOf(approval), listOf(working))
        var state = HomeUiState(activeHost = host(), snapshot = initialSnapshot)

        assertEquals(ApprovalScreenReadState.Authoritative, state.approvalReadState())
        assertTrue(state.hasAuthoritativeApprovals())
        assertEquals(1, state.visiblePendingConfirmCount())
        assertEquals(
            1,
            buildTopLevelTabSpecs(state.visiblePendingConfirmCount())
                .first { it.label == TopLevelTab.APPROVALS.labelKo }
                .badgeCount,
        )
        assertEquals(listOf(approval), state.visibleBotApprovals("bot-slack"))
        assertEquals(1, DeskMappers.mapThreadBots(initialSnapshot.bots, state.visibleApprovals(), false).single().pendingCount)
        val initialAttention = HomeBriefingHelpers.buildAttentionSection(
            contentState = HomeContentState.from(state),
            pendingConfirmCount = state.visiblePendingConfirmCount(),
            pendingQaCount = 0,
            nowMs = nowMs,
            approvalsAuthoritative = state.hasAuthoritativeApprovals(),
        )
        assertNotNull(initialAttention)
        assertEquals("확인 1 · 작업 1", initialAttention?.badgeText)
        assertEquals(2, initialAttention?.cards?.size)
        assertTrue(initialAttention?.summaryLines?.any { it.contains("가장 오래 기다린 확인") } == true)

        state = HomeReducer.reduce(state, HomeUiIntent.LoadFailed("Failed to connect to /127.0.0.1:19122")).state
        assertTrue(state.approvalReadState() is ApprovalScreenReadState.Error)
        assertFalse(state.hasAuthoritativeApprovals())
        assertEquals(0, state.visiblePendingConfirmCount())
        assertEquals(
            0,
            buildTopLevelTabSpecs(state.visiblePendingConfirmCount())
                .first { it.label == TopLevelTab.APPROVALS.labelKo }
                .badgeCount,
        )
        assertTrue(state.visibleBotApprovals("bot-slack").isEmpty())
        assertEquals(0, DeskMappers.mapThreadBots(initialSnapshot.bots, state.visibleApprovals(), false).single().pendingCount)
        val offlineAttention = HomeBriefingHelpers.buildAttentionSection(
            contentState = HomeContentState.from(state),
            pendingConfirmCount = 1,
            pendingQaCount = 0,
            nowMs = nowMs,
            approvalsAuthoritative = state.hasAuthoritativeApprovals(),
        )
        assertNotNull(offlineAttention)
        assertEquals("작업 1", offlineAttention?.badgeText)
        assertEquals(listOf(working), offlineAttention?.cards)
        assertEquals(0, offlineAttention?.pendingConfirmCount)
        assertTrue(offlineAttention?.summaryLines?.none { it.contains("확인 필요") || it.contains("가장 오래 기다린 확인") } == true)

        state = HomeReducer.reduce(state, HomeUiIntent.Refresh).state
        assertEquals(ApprovalScreenReadState.Loading, state.approvalReadState())
        assertFalse(state.hasAuthoritativeApprovals())
        assertEquals(0, state.visiblePendingConfirmCount())
        assertTrue(state.visibleBotApprovals("bot-slack").isEmpty())
        val retryingAttention = HomeBriefingHelpers.buildAttentionSection(
            contentState = HomeContentState.from(state),
            pendingConfirmCount = state.visiblePendingConfirmCount(),
            pendingQaCount = 0,
            nowMs = nowMs,
            approvalsAuthoritative = state.hasAuthoritativeApprovals(),
        )
        assertNotNull(retryingAttention)
        assertEquals(listOf(working), retryingAttention?.cards)
        assertEquals("작업 1", retryingAttention?.badgeText)

        val next = approval.copy(approvalId = "apr-remote-2", cardId = "apr:apr-remote-2")
        val partial = snapshot(listOf(approval, next), listOf(working), ApprovalFeedState.Loaded(listOf(next)))
        state = HomeReducer.reduce(state, HomeUiIntent.SnapshotLoaded(partial)).state
        assertEquals(1, state.visiblePendingConfirmCount())
        assertEquals(listOf(next), state.visibleBotApprovals("bot-slack"))
        val currentAttention = HomeBriefingHelpers.buildAttentionSection(
            contentState = HomeContentState.from(state),
            pendingConfirmCount = state.visiblePendingConfirmCount(),
            pendingQaCount = 0,
            nowMs = nowMs,
            approvalsAuthoritative = state.hasAuthoritativeApprovals(),
        )
        assertEquals(listOf(next.approvalId), currentAttention?.cards?.mapNotNull { it.approvalId })
        assertEquals("확인 1 · 작업 1", currentAttention?.badgeText)

        val resolvedOnOtherDevice = partial.copy(approvalFeedState = ApprovalFeedState.Loaded(emptyList()))
        state = HomeReducer.reduce(state, HomeUiIntent.SnapshotLoaded(resolvedOnOtherDevice)).state
        assertEquals(ApprovalScreenReadState.Authoritative, state.approvalReadState())
        assertTrue(state.hasAuthoritativeApprovals())
        assertEquals(0, state.visiblePendingConfirmCount())
        assertTrue(state.visibleBotApprovals("bot-slack").isEmpty())
        val resolvedAttention = HomeBriefingHelpers.buildAttentionSection(
            contentState = HomeContentState.from(state),
            pendingConfirmCount = state.visiblePendingConfirmCount(),
            pendingQaCount = 0,
            nowMs = nowMs,
            approvalsAuthoritative = state.hasAuthoritativeApprovals(),
        )
        assertNotNull(resolvedAttention)
        assertEquals(listOf(working), resolvedAttention?.cards)
        assertEquals("작업 1", resolvedAttention?.badgeText)
    }

    @Test
    fun approvalOnlyHomeAttentionAndFeedErrorsHideStaleApprovals() {
        val approval = sampleApproval()
        val approvalOnly = snapshot(listOf(approval))
        val offlineState = HomeReducer.reduce(
            HomeUiState(activeHost = host(), snapshot = approvalOnly),
            HomeUiIntent.LoadFailed("Failed to connect"),
        ).state
        assertNull(
            HomeBriefingHelpers.buildAttentionSection(
                contentState = HomeContentState.from(offlineState),
                pendingConfirmCount = 1,
                pendingQaCount = 0,
                nowMs = nowMs,
                approvalsAuthoritative = offlineState.hasAuthoritativeApprovals(),
            ),
        )

        val feedErrorSnapshot = approvalOnly.copy(
            approvalFeedState = ApprovalFeedState.Error(
                kind = ApprovalReadFailureKind.FORBIDDEN,
                message = "승인 요청 권한이 없습니다",
                httpStatus = 403,
            ),
        )
        val feedErrorState = HomeUiState(activeHost = host(), snapshot = feedErrorSnapshot)
        assertFalse(feedErrorState.hasAuthoritativeApprovals())
        assertEquals(0, feedErrorState.visiblePendingConfirmCount())
        assertTrue(feedErrorState.visibleBotApprovals("bot-slack").isEmpty())
        assertNull(
            HomeBriefingHelpers.buildAttentionSection(
                contentState = HomeContentState.from(feedErrorState),
                pendingConfirmCount = 1,
                pendingQaCount = 0,
                nowMs = nowMs,
                approvalsAuthoritative = feedErrorState.hasAuthoritativeApprovals(),
            ),
        )
    }

    private fun assertApprovalBadge(pending: Boolean) {
        val tab = isSelectable() and hasContentDescription("확인")
        composeRule.onAllNodesWithText("1").assertCountEquals(0)
        if (pending) {
            composeRule.onNode(tab and hasStateDescription("대기 중 1건")).assertIsDisplayed()
            composeRule.onNodeWithText("1", useUnmergedTree = true).assertIsDisplayed()
        } else {
            val noCount = SemanticsMatcher.keyNotDefined(SemanticsProperties.StateDescription)
            composeRule.onNode(tab and noCount).assertIsDisplayed()
            composeRule.onAllNodesWithText("1", useUnmergedTree = true).assertCountEquals(0)
        }
    }

    @Test
    fun renderedTabBarHomeScreenAndBotThreadHideStaleApprovalsDuringDisconnectAndRetry() {
        val approval = sampleApproval()
        val working = workingTaskCard()
        val bot = sampleBot()
        var homeState by mutableStateOf(
            HomeUiState(activeHost = host(), snapshot = snapshot(listOf(approval), listOf(working))),
        )
        var screenMode by mutableStateOf(0)

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    when (screenMode) {
                        0 -> AgentFlowTabBar(
                            tabs = buildTopLevelTabSpecs(homeState.visiblePendingConfirmCount()),
                            selectedIndex = TopLevelTab.HOME.ordinal,
                            onSelect = {},
                        )
                        1 -> BriefingScreen(
                            home = homeState,
                            state = BriefingUiState(),
                            unreadCount = 0,
                            pendingConfirmCount = homeState.visiblePendingConfirmCount(),
                            estopActive = false,
                            nowMs = nowMs,
                            onEdit = {},
                            onSend = {},
                            onRetry = {},
                            onOpenSettings = {},
                            onOpenNotifications = {},
                            onOpenHalt = {},
                            onOpenPairing = {},
                            onOpenApprovals = {},
                            modifier = Modifier.fillMaxSize(),
                        )
                        else -> BotThreadScreen(
                            bot = bot,
                            live = BotLiveUiState(
                                bot = bot,
                                streamState = AgUiStreamState(connectionStatus = AgUiConnectionStatus.LIVE),
                            ),
                            composerStateFlow = MutableStateFlow(BotChatComposerState()),
                            approvals = homeState.visibleBotApprovals(bot.botId),
                            inbox = InboxUiState(readState = homeState.approvalReadState()),
                            nowMs = nowMs,
                            dispatchInbox = {},
                            formStates = persistentMapOf(),
                            onSubmitForm = { _, _ -> },
                            onLoadModels = { Result.success(emptyList()) },
                            onSelectModel = {},
                            onOpenApproval = {},
                            onBack = {},
                            scope = MobileScope.MOBILE_STANDARD.wire,
                            modifier = Modifier.fillMaxSize(),
                        )
                    }
                }
            }
        }

        assertApprovalBadge(pending = true)

        screenMode = 1
        composeRule.waitForIdle()
        composeRule.onNodeWithText("확인 1 · 작업 1").assertIsDisplayed()
        composeRule.onNodeWithText("진행 · 확인 카드").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("slack.send → C_TEST").assertIsDisplayed()
        composeRule.onNodeWithText("빌드 실행 중").assertIsDisplayed()

        screenMode = 2
        composeRule.waitForIdle()
        composeRule.onNodeWithText("확인 대기").assertIsDisplayed()
        composeRule.onNodeWithText("slack.send").assertIsDisplayed()

        homeState = HomeReducer.reduce(homeState, HomeUiIntent.LoadFailed("Failed to connect to /127.0.0.1:19122")).state
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("확인 대기").assertCountEquals(0)
        composeRule.onAllNodesWithText("slack.send").assertCountEquals(0)

        screenMode = 1
        composeRule.waitForIdle()
        composeRule.onNodeWithText("작업 1").assertIsDisplayed()
        composeRule.onAllNodesWithText("확인 1 · 작업 1").assertCountEquals(0)
        composeRule.onNodeWithText("진행 · 확인 카드").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("빌드 실행 중").assertIsDisplayed()
        composeRule.onAllNodesWithText("slack.send → C_TEST").assertCountEquals(0)
        composeRule.onAllNodesWithText("가장 오래 기다린 확인", substring = true).assertCountEquals(0)

        screenMode = 0
        composeRule.waitForIdle()
        assertApprovalBadge(pending = false)

        homeState = HomeReducer.reduce(homeState, HomeUiIntent.Refresh).state
        composeRule.waitForIdle()
        assertApprovalBadge(pending = false)

        screenMode = 1
        composeRule.waitForIdle()
        composeRule.onNodeWithText("작업 1").assertIsDisplayed()
        composeRule.onNodeWithText("진행 · 확인 카드").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("빌드 실행 중").assertIsDisplayed()
        composeRule.onAllNodesWithText("slack.send → C_TEST").assertCountEquals(0)

        screenMode = 2
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("확인 대기").assertCountEquals(0)
        composeRule.onAllNodesWithText("slack.send").assertCountEquals(0)

        homeState = HomeReducer.reduce(
            homeState,
            HomeUiIntent.SnapshotLoaded(snapshot(emptyList(), listOf(working))),
        ).state
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("확인 대기").assertCountEquals(0)

        screenMode = 0
        composeRule.waitForIdle()
        assertApprovalBadge(pending = false)

        screenMode = 1
        composeRule.waitForIdle()
        composeRule.onNodeWithText("작업 1").assertIsDisplayed()
        composeRule.onNodeWithText("진행 · 확인 카드").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("빌드 실행 중").assertIsDisplayed()
        composeRule.onAllNodesWithText("slack.send → C_TEST").assertCountEquals(0)

        val fresh = approval.copy(
            approvalId = "apr-new",
            cardId = "apr:apr-new",
            descriptor = approval.descriptor.copy(target = "C_NEW"),
        )
        homeState = HomeReducer.reduce(
            homeState,
            HomeUiIntent.SnapshotLoaded(snapshot(listOf(fresh), listOf(working))),
        ).state
        composeRule.waitForIdle()
        composeRule.onNodeWithText("확인 1 · 작업 1").assertIsDisplayed()
        composeRule.onNodeWithText("slack.send → C_NEW").assertIsDisplayed()
        composeRule.onAllNodesWithText("slack.send → C_TEST").assertCountEquals(0)

        screenMode = 0
        composeRule.waitForIdle()
        assertApprovalBadge(pending = true)

        screenMode = 2
        composeRule.waitForIdle()
        composeRule.onNodeWithText("확인 대기").assertIsDisplayed()
        composeRule.onNodeWithText("slack.send").assertIsDisplayed()
        composeRule.onNodeWithText("C_NEW").assertIsDisplayed()
        composeRule.onAllNodesWithText("C_TEST").assertCountEquals(0)
    }

    @Test
    fun botThreadScreenGuardHidesApprovalsWhenInboxReadStateIsNonAuthoritative() {
        val approval = sampleApproval()
        val bot = sampleBot()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BotThreadScreen(
                        bot = bot,
                        live = BotLiveUiState(
                            bot = bot,
                            streamState = AgUiStreamState(connectionStatus = AgUiConnectionStatus.LIVE),
                        ),
                        composerStateFlow = MutableStateFlow(BotChatComposerState()),
                        approvals = persistentListOf(approval),
                        inbox = InboxUiState(
                            readState = ApprovalScreenReadState.Error(
                                kind = ApprovalReadFailureKind.OFFLINE,
                                message = "Failed to connect",
                            ),
                        ),
                        nowMs = nowMs,
                        dispatchInbox = {},
                        formStates = persistentMapOf(),
                        onSubmitForm = { _, _ -> },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onOpenApproval = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("확인 대기").assertCountEquals(0)
        composeRule.onAllNodesWithText("slack.send").assertCountEquals(0)
    }
}
