package com.agentflow.mobile

import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.LocalSheetNotice
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PersonalActionKind
import com.agentflow.mobile.core.model.PersonalActionState
import com.agentflow.mobile.core.model.PersonalActionSummaryModel
import com.agentflow.mobile.core.model.PersonalAssistCapabilities
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaRequest
import com.agentflow.mobile.core.model.QaRequestState
import com.agentflow.mobile.core.model.SessionQuestion
import com.agentflow.mobile.core.model.SessionQuestionOption
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.ToolApprovalRiskLevel
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.ConnectionReducer
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.actionScope
import com.agentflow.mobile.ui.components.expiredSheetNotice
import com.agentflow.mobile.ui.screens.ApprovalScreen
import com.agentflow.mobile.ui.screens.BoardScreen
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.EvidenceDetailScreen
import com.agentflow.mobile.ui.screens.EvidenceListScreen
import com.agentflow.mobile.ui.screens.PairingActions
import com.agentflow.mobile.ui.screens.PairingCamera
import com.agentflow.mobile.ui.screens.PairingCameraAccess
import com.agentflow.mobile.ui.screens.PairingEntryScreen
import com.agentflow.mobile.ui.screens.PersonalAssistantScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.QaDetailScreen
import com.agentflow.mobile.ui.screens.QaListScreen
import com.agentflow.mobile.ui.screens.SessionCompactAction
import com.agentflow.mobile.ui.screens.SessionToolApprovalsSection
import com.agentflow.mobile.ui.screens.ThreadsScreen
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import com.agentflow.mobile.viewmodel.PersonalAssistantUiState
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.QaAndHostUiState
import com.agentflow.mobile.viewmodel.SessionParityUiState
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

private const val SHORT = "연결이 만료됐어요. 다시 연결해 주세요."
private const val DRAFT_LOST = "연결이 만료됐어요. 쓰던 글은 지워졌어요. 다시 연결한 뒤 써 주세요."
private const val ACTION = "다시 연결"
private const val ICON_NAME = "연결 만료, 다시 연결"

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1600dp-xhdpi")
class ConnectionExpiredNoticeTest {
    @get:Rule
    val compose = createComposeRule()

    private var expired by mutableStateOf(true)
    private var reconnects = 0
    private var retries = 0

    private val host = HostProfile(
        id = "first",
        displayName = "Studio Mac",
        baseUrl = "http://127.0.0.1:19129",
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
    )

    private val card = BoardCard("card-1", "저장된 작업", "", CardState.BLOCKED, WaitingKind.CI, runId = "run")

    private fun snapshot() = DeskSnapshot(
        serverVersion = "0.8.0",
        generatedAt = "2026-12-24T00:00:00Z",
        estop = EstopState(active = false),
        bots = emptyList(),
        approvals = emptyList(),
        rooms = emptyList(),
        boardCards = listOf(card),
        notifications = emptyList(),
        evidence = emptyList(),
        orchestratorSessionId = "session",
        approvalFeedState = ApprovalFeedState.Loaded(emptyList()),
    )

    private fun homeState() = HomeUiState(activeHost = host, snapshot = snapshot(), authExpired = expired)

    private fun assertOneNotice(sentence: String = SHORT) {
        compose.onAllNodesWithText(sentence).assertCountEquals(1)
        compose.onNodeWithText(sentence).assertIsDisplayed()
        compose.onAllNodesWithText("지워졌어요", substring = true)
            .assertCountEquals(if (sentence == DRAFT_LOST) 1 else 0)
        compose.onNodeWithContentDescription(ICON_NAME).assertIsDisplayed()
            .assertHeightIsAtLeast(48.dp)
        compose.onNodeWithText(ACTION).assertHeightIsAtLeast(48.dp)
        compose.onAllNodesWithText("다시 연결이 필요합니다").assertCountEquals(0)
        compose.onAllNodesWithText("기기 다시 연결").assertCountEquals(0)
        compose.onAllNodesWithText("재연결 필요").assertCountEquals(0)
    }

    private fun assertNoNotice() {
        compose.onAllNodesWithText("연결이 만료", substring = true).assertCountEquals(0)
        compose.onAllNodesWithContentDescription(ICON_NAME).assertCountEquals(0)
    }

    private fun assertBothEntriesReconnect() {
        compose.onNodeWithText(ACTION).performClick()
        compose.onNodeWithContentDescription(ICON_NAME).performClick()
        compose.runOnIdle { assertEquals(2, reconnects) }
    }

    @Test
    fun homeShowsOneLineAndBlocksSendWithoutLockingInput() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BriefingScreen(
                    home = homeState(),
                    state = BriefingUiState(sessionId = "session", input = "보낼 글"),
                    unreadCount = 0,
                    pendingConfirmCount = 0,
                    estopActive = false,
                    nowMs = 0L,
                    activeScope = MobileScope.MOBILE_STANDARD.wire,
                    onEdit = {},
                    onSend = {},
                    onRetry = {},
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenPairing = { reconnects++ },
                    onOpenApprovals = {},
                )
            }
        }

        assertOneNotice(DRAFT_LOST)
        compose.onNodeWithTag("composer-input").assertIsEnabled()
        compose.onNodeWithTag("composer-primary-action").assertIsNotEnabled().assertHasNoClickAction()
        assertBothEntriesReconnect()

        compose.runOnIdle { expired = false }
        assertNoNotice()
        compose.onNodeWithTag("composer-primary-action").assertIsEnabled()
    }

    @Test
    fun boardShowsOneLineAtTopInsteadOfTheCard() {
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                BoardScreen(
                    state = homeState(),
                    unreadCount = 0,
                    estopActive = true,
                    nowMs = 0L,
                    onSelectFilter = {},
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenCard = {},
                    onRetry = { retries++ },
                    onOpenPairing = { reconnects++ },
                )
            }
        }

        assertOneNotice()
        compose.onNodeWithText("정지 중").assertIsDisplayed()
        compose.onNodeWithText("다시 시도").performClick()
        compose.runOnIdle { assertEquals(1, retries) }
        assertBothEntriesReconnect()

        compose.runOnIdle { expired = false }
        assertNoNotice()
        compose.onNodeWithText("저장된 작업").assertIsDisplayed()
    }

    @Test
    fun projectListShowsOneLineAtTopInsteadOfTheCard() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                EvidenceListScreen(
                    title = "프로젝트",
                    targets = emptyList(),
                    connected = true,
                    authExpired = expired,
                    onRetry = { retries++ },
                    onOpenPairing = { reconnects++ },
                    onOpen = {},
                )
            }
        }

        assertOneNotice()
        compose.onNodeWithText("다시 시도").performClick()
        compose.runOnIdle { assertEquals(1, retries) }
        assertBothEntriesReconnect()

        compose.runOnIdle { expired = false }
        assertNoNotice()
    }

    @Test
    fun threadsListShowsOneLineAtTopInsteadOfTheCard() {
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                ThreadsScreen(
                    bots = persistentListOf(),
                    rooms = persistentListOf(),
                    connected = true,
                    authExpired = expired,
                    onOpenPairing = { reconnects++ },
                    onRetry = { retries++ },
                    onOpenBot = {},
                )
            }
        }

        compose.onAllNodesWithText(SHORT).assertCountEquals(1)
        compose.onAllNodesWithText("지워졌어요", substring = true).assertCountEquals(0)
        compose.onAllNodesWithText("다시 연결이 필요합니다").assertCountEquals(0)
        compose.onNodeWithText("다시 시도").performClick()
        compose.onNodeWithText(ACTION).assertHeightIsAtLeast(48.dp).performClick()
        compose.runOnIdle {
            assertEquals(1, reconnects)
            assertEquals(1, retries)
        }

        compose.runOnIdle { expired = false }
        assertNoNotice()
    }

    @Test
    fun projectSessionBehavesTheSameForAnyProvider() {
        var provider by mutableStateOf("fake-alpha")
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "sess-1",
                        projectName = "AgentFlow",
                        session = ProjectSessionSummary(
                            sessionId = "sess-1",
                            projectId = "proj-1",
                            title = "만료 대화",
                            status = "idle",
                            provider = provider,
                        ),
                        inputText = "보낼 글",
                        messages = persistentListOf(
                            ProjectSessionMessage(
                                "m-1",
                                BotChatRole.ASSISTANT,
                                "어디에 배포할까요?",
                                createdAtEpochMs = 1L,
                                userQuestion = SessionUserQuestion(
                                    requestId = "r-1",
                                    status = "in_progress",
                                    questions = persistentListOf(
                                        SessionQuestion(
                                            id = "q-1",
                                            question = "어디에 배포할까요?",
                                            options = persistentListOf(SessionQuestionOption("o-1", "스테이징")),
                                            allowFreeText = false,
                                        ),
                                    ),
                                ),
                            ),
                        ),
                        errorMessage = if (expired) "session_revoked" else null,
                    ),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    authExpired = expired,
                    onReconnect = { reconnects++ },
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    onAnswerQuestion = { _, _ -> },
                    toolApprovalsSlot = { Text("도구 승인 자리") },
                )
            }
        }

        listOf("fake-alpha", "fake-beta").forEach { name ->
            compose.runOnIdle {
                provider = name
                expired = true
                reconnects = 0
            }
            assertOneNotice(DRAFT_LOST)
            compose.onAllNodesWithText(SHORT).assertCountEquals(0)
            compose.onNodeWithText("스테이징").assertIsNotEnabled()
            compose.onAllNodesWithTag("composer-primary-action").assertCountEquals(0)
            compose.onNodeWithText("도구 승인 자리").assertIsDisplayed()
            compose.onAllNodesWithText("대화를 불러오지 못했습니다").assertCountEquals(0)
            assertBothEntriesReconnect()

            compose.runOnIdle { expired = false }
            assertNoNotice()
            compose.onNodeWithText("스테이징").assertIsEnabled()
            compose.onNodeWithTag("composer-primary-action").assertIsEnabled()
            compose.onNodeWithText("도구 승인 자리").assertIsDisplayed()
        }
    }

    @Test
    fun expiredSessionApprovalsAndCompactionAddNoRedCardOrSecondSentence() {
        val pending = SessionToolApproval(
            approvalId = "a1",
            sessionId = "sess-1",
            turnId = "t1",
            provider = "fake-alpha",
            requestId = "r-a1",
            toolName = "Edit",
            toolInput = null,
            riskLevel = ToolApprovalRiskLevel.MEDIUM,
            mobileApprovable = true,
            actionHash = "a".repeat(64),
            status = "pending",
            decision = null,
            decisionReason = null,
            decidedBy = null,
            createdAt = "2026-12-22T00:00:00Z",
            expiresAt = "2099-01-01T00:00:00Z",
            decidedAt = null,
            consumedAt = null,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(sessionId = "sess-1", projectName = "AgentFlow"),
                    scope = MobileScope.MOBILE_READONLY.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    authExpired = true,
                    onReconnect = { reconnects++ },
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    compactAction = {
                        SessionCompactAction(
                            enabled = false,
                            isCompacting = false,
                            noticeMessage = null,
                            errorMessage = SHORT,
                            onCompact = {},
                            authExpired = true,
                        )
                    },
                    toolApprovalsSlot = {
                        SessionToolApprovalsSection(
                            state = SessionParityUiState(approvalsError = SHORT, toolApprovals = persistentListOf(pending)),
                            scope = MobileScope.MOBILE_STANDARD.wire,
                            nowMs = 1_000L,
                            onRefresh = {},
                            onDecide = { _, _ -> },
                            authExpired = true,
                        )
                    },
                )
            }
        }

        assertOneNotice(DRAFT_LOST)
        compose.onAllNodesWithText(SHORT).assertCountEquals(0)
        compose.onAllNodesWithText("도구 승인 알림").assertCountEquals(0)
        compose.onAllNodesWithText("세션 압축 실패").assertCountEquals(0)
        compose.onNodeWithText("승인").performScrollTo().assertIsNotEnabled()
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Test
    fun aSheetOpenWhileExpiredShowsTheLineAndClosesBeforeReconnecting() {
        val calls = mutableListOf<String>()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(
                    LocalSheetNotice provides expiredSheetNotice({ calls += "reconnect" }.takeIf { expired }),
                ) {
                    AgentFlowModalBottomSheet(onDismissRequest = { calls += "close" }) { Text("시트 내용") }
                }
            }
        }

        compose.onAllNodesWithText(SHORT).assertCountEquals(1)
        compose.onNodeWithText(ACTION).assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle { assertEquals(listOf("close", "reconnect"), calls) }

        compose.runOnIdle { expired = false }
        assertNoNotice()
    }

    @Test
    fun evidenceThatFailedToLoadWhileExpiredShowsOneLineAndNoRedCard() {
        val target = EvidenceTarget(
            runId = "run-1",
            projectId = "proj-1",
            title = "만료 변경",
            cardState = CardState.NEEDS_YOU,
            sessionId = null,
            headSha = "abc1234",
            actions = emptyList(),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                EvidenceDetailScreen(
                    target = target,
                    unlocked = true,
                    state = EvidenceViewModel.State(detail = Loadable.Failed(SHORT), unlockedRunId = "run-1"),
                    onUnlock = {},
                    onSetMode = {},
                    onAct = { _, _ -> },
                    onLoadImage = {},
                    onRetry = {},
                    onBack = {},
                    onReconnectExpired = if (expired) ({ reconnects++ }) else null,
                )
            }
        }

        assertOneNotice()
        compose.onAllNodesWithText("작업 증거를 불러오지 못했습니다").assertCountEquals(0)
        compose.onAllNodesWithText("다시 시도").assertCountEquals(0)

        compose.runOnIdle { expired = false }
        compose.onNodeWithText("작업 증거를 불러오지 못했습니다").assertIsDisplayed()
    }

    @Test
    fun evidenceActionCannotBePressedWhileExpired() {
        val action = AfActionRef(index = 0, op = "approve", label = "변경 승인", actionKey = "action-1")
        val target = EvidenceTarget(
            runId = "run-1",
            projectId = "proj-1",
            title = "만료 변경",
            cardState = CardState.NEEDS_YOU,
            sessionId = null,
            headSha = "abc1234",
            actions = listOf(action),
        )
        val acted = mutableListOf<AfActionRef>()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                EvidenceDetailScreen(
                    target = target,
                    unlocked = true,
                    state = EvidenceViewModel.State(
                        detail = Loadable.Loaded(
                            EvidenceDetail(
                                target = target,
                                files = emptyList(),
                                diffUnavailableReason = null,
                                visual = emptyList(),
                                runDone = null,
                            ),
                        ),
                        unlockedRunId = "run-1",
                    ),
                    onUnlock = {},
                    onSetMode = {},
                    onAct = { action, _ -> acted += action },
                    onLoadImage = {},
                    onRetry = {},
                    onBack = {},
                    onReconnectExpired = if (expired) ({ reconnects++ }) else null,
                )
            }
        }

        assertOneNotice()
        compose.onNodeWithText("변경 승인").assertIsNotEnabled().performClick()
        compose.runOnIdle { assertEquals(emptyList<AfActionRef>(), acted) }
        assertBothEntriesReconnect()

        compose.runOnIdle { expired = false }
        assertNoNotice()
        compose.onNodeWithText("변경 승인").assertIsEnabled()
    }

    @Test
    fun approvalHasNoApproveOrRejectWhileExpired() {
        val approval = BotApprovalItem(
            approvalId = "apr-1",
            botId = "bot-1",
            botDisplayName = "Release Bot",
            runId = "run-1",
            actionId = "message.send",
            descriptor = ActionDescriptor(
                toolName = "message.send",
                actionClass = ActionClass.SEND,
                target = "C_TEST",
                payloadSha256 = "a".repeat(64),
                policyEpoch = 1,
                reversible = false,
                tainted = false,
            ),
            botProseNote = "변경 요약을 보냅니다.",
            createdAtEpochMs = 0L,
            expiresAtEpochMs = 900_000L,
            cardId = "apr:apr-1",
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                ApprovalScreen(
                    item = approval,
                    inbox = InboxUiState(
                        readState = if (expired) {
                            ApprovalScreenReadState.AuthExpired
                        } else {
                            ApprovalScreenReadState.Authoritative
                        },
                    ),
                    nowMs = 1_000L,
                    dispatch = {},
                    onBack = {},
                    onReconnect = { reconnects++ },
                )
            }
        }

        assertOneNotice()
        compose.onAllNodesWithText("승인").assertCountEquals(0)
        compose.onAllNodesWithText("거절").assertCountEquals(0)
        compose.onAllNodesWithText("인증이 만료되었습니다. 호스트에 다시 연결하세요.").assertCountEquals(0)
        assertBothEntriesReconnect()

        compose.runOnIdle { expired = false }
        assertNoNotice()
        compose.onNodeWithText("승인").assertIsDisplayed()
        compose.onNodeWithText("거절").assertIsDisplayed()
    }

    private val qaDraft = QaRequest(
        requestId = "req-42",
        projectId = "proj-1",
        afRun = "run_91c4",
        cardKey = "card:#142",
        commitSha = "7c1e4d9",
        suiteId = "af-mobile-smoke",
        suiteVersion = "v4",
        requiredPlatforms = listOf(QaPlatform.ANDROID),
        payloadSha256 = "sha256-fixed",
        state = QaRequestState.DRAFT,
    )

    @Test
    fun expiredHomeOnlyGrantsReadOnlyScope() {
        val standard = MobileScope.MOBILE_STANDARD.wire
        assertEquals(MobileScope.MOBILE_READONLY.wire, homeState().actionScope(standard))
        expired = false
        assertEquals(standard, homeState().actionScope(standard))
    }

    @Test
    fun personalAssistantKeepsItsContentAndBlocksApproveAndReject() {
        val action = PersonalActionSummaryModel(
            actionId = "act-1",
            approvalId = "apr-1",
            owner = "owner-1",
            deviceScope = "any_owner_device",
            botId = "bot-pa",
            conversationId = "conv-1",
            connectionId = "conn-1",
            connectorId = "ext-1",
            serviceKind = "gmail",
            accountId = "alice@example.com",
            actionKind = PersonalActionKind.MAIL_SEND,
            rawState = "pending_approval",
            effectiveState = PersonalActionState.resolve("pending_approval", null),
            canonicalPayloadSha256 = "sha-1",
            effectFingerprint = "fp-1",
            effectId = "eff-1",
            permissionVersion = 1L,
            policyEpoch = 1L,
            expiresAtEpochMs = 1_900_000_000_000L,
            confirmRepeat = false,
            targetRef = "bob@example.com",
            previewSummary = "받는 사람: bob@example.com",
            approvedAt = null,
            approvedBy = null,
            approvedDevice = null,
            completedAt = null,
            outcomeCode = null,
            externalRef = null,
            createdAt = 1_800_000_000_000L,
            updatedAt = 1_800_000_000_000L,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                PersonalAssistantScreen(
                    state = PersonalAssistantUiState(
                        connected = true,
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                        capabilities = PersonalAssistCapabilities(verified = true, action = true),
                        actions = listOf(action),
                    ),
                    onRefresh = {},
                    onCalendarPermissionResult = {},
                    onToggleCalendar = {},
                    onPrepareCalendarPreview = {},
                    onPrepareContactPreview = { _, _ -> },
                    onConfirmShareConsent = {},
                    onCancelConsentPreview = {},
                    onDenyDeviceQuery = {},
                    onRequestBiometricForAction = {},
                    onRejectAction = {},
                    onExecuteAction = {},
                    onReconcileAction = {},
                    onWebHandoffSessionInputChange = {},
                    onRefreshWebHandoffStatus = {},
                    onBack = {},
                    onReconnectExpired = if (expired) ({ reconnects++ }) else null,
                )
            }
        }
        val list = compose.onNodeWithTag("personal_assistant_screen")

        assertOneNotice()
        assertBothEntriesReconnect()
        list.performScrollToNode(hasTestTag("personal_reject_action_act-1"))
        compose.onNodeWithTag("personal_approve_action_act-1").assertIsNotEnabled()
        compose.onNodeWithTag("personal_reject_action_act-1").assertIsNotEnabled()

        compose.runOnIdle { expired = false }
        assertNoNotice()
        list.performScrollToNode(hasTestTag("personal_reject_action_act-1"))
        compose.onNodeWithTag("personal_approve_action_act-1").assertIsEnabled()
        compose.onNodeWithTag("personal_reject_action_act-1").assertIsEnabled()
    }

    @Test
    fun qaListKeepsItsRequestsAndTheyStillOpen() {
        val opened = mutableListOf<QaRequest>()
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                QaListScreen(
                    state = QaAndHostUiState(
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                        requests = Loadable.Loaded(listOf(qaDraft)),
                    ),
                    connected = true,
                    onSelectFilter = {},
                    onRefresh = {},
                    onResumeHost = {},
                    onOpenHostDetail = {},
                    onOpenRequest = { opened += it },
                    onBack = {},
                    onReconnectExpired = if (expired) ({ reconnects++ }) else null,
                )
            }
        }

        assertOneNotice()
        assertBothEntriesReconnect()
        compose.onNodeWithText("card:#142").performClick()
        compose.runOnIdle { assertEquals(listOf(qaDraft), opened) }

        compose.runOnIdle { expired = false }
        assertNoNotice()
    }

    @Test
    fun qaDraftStaysVisibleButCannotBeApprovedOrDiscarded() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                QaDetailScreen(
                    state = QaAndHostUiState(
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                        detail = Loadable.Loaded(qaDraft),
                    ),
                    onSelectAttempt = {},
                    onApprove = {},
                    onCancel = { _, _, _ -> },
                    onRerun = { _, _ -> },
                    onLoadArtifact = { _, _, _, _ -> },
                    onRetry = {},
                    onBack = {},
                    onReconnectExpired = if (expired) ({ reconnects++ }) else null,
                )
            }
        }

        assertOneNotice()
        assertBothEntriesReconnect()
        compose.onNodeWithText("승인하고 실행").assertIsNotEnabled()
        compose.onNodeWithText("초안 버리기").assertIsNotEnabled()

        compose.runOnIdle { expired = false }
        assertNoNotice()
        compose.onNodeWithText("승인하고 실행").assertIsEnabled()
        compose.onNodeWithText("초안 버리기").assertIsEnabled()
    }

    @Test
    fun reconnectScreenSaysExpiredInsteadOfTheConnectedCard() {
        showReconnect(probedState())

        compose.onAllNodesWithText("연결이 만료됐어요").assertCountEquals(1)
        compose.onAllNodesWithText("다시 연결해 주세요.").assertCountEquals(1)
        compose.onAllNodesWithText("연결했습니다").assertCountEquals(0)

        expired = false

        compose.onAllNodesWithText("연결이 만료됐어요").assertCountEquals(0)
        compose.onAllNodesWithText("연결했습니다").assertCountEquals(1)
    }

    @Test
    fun reconnectScreenKeepsTheErrorTitleForAWrongAddress() {
        val failed = ConnectionReducer.reduce(
            probedState(),
            ConnectionUiIntent.OperationFailed("연결 정보를 확인해 주세요"),
        ).state

        showReconnect(failed)

        compose.onAllNodesWithText("연결할 수 없습니다").assertCountEquals(1)
        compose.onAllNodesWithText("연결 정보를 확인해 주세요").assertCountEquals(1)
        compose.onAllNodesWithText("연결이 만료됐어요").assertCountEquals(0)
    }

    private fun probedState() = ConnectionReducer.reduce(
        ConnectionUiState(),
        ConnectionUiIntent.ProbeCompleted(HostProbeResult(reachable = true, latencyMs = 12)),
    ).state

    private fun showReconnect(state: ConnectionUiState) {
        val actions = PairingActions(
            onUpdateInput = {},
            onStage = {},
            onConfirmQrSummary = {},
            onCodesMatch = {},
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
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                PairingEntryScreen(
                    state = state,
                    actions = actions,
                    camera = PairingCamera(PairingCameraAccess.FIRST_REQUEST, false, {}, {}),
                    sessionExpired = expired,
                )
            }
        }
    }
}
