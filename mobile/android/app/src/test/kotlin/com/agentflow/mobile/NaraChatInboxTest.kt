package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QueuedSessionMessage
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.SubagentItem
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.core.model.ToolApprovalRiskLevel
import com.agentflow.mobile.core.network.dto.InboxItemDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.DeskSnapshotRepository
import com.agentflow.mobile.domain.repository.InboxDismissResult
import com.agentflow.mobile.domain.repository.NotificationReadStore
import com.agentflow.mobile.domain.subagent.SubagentUiState
import com.agentflow.mobile.ui.screens.NaraConversationCardDeck
import com.agentflow.mobile.ui.screens.NaraDeckEntry
import com.agentflow.mobile.ui.screens.NaraHeldQueueCopy
import com.agentflow.mobile.ui.screens.NaraInboxSiftPolicy
import com.agentflow.mobile.ui.screens.NaraPendingQueueBubble
import com.agentflow.mobile.ui.screens.NaraQueuedMessageItem
import com.agentflow.mobile.ui.screens.NaraStoppedWorkCopy
import com.agentflow.mobile.ui.screens.NotificationsScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SessionTodoSheet
import com.agentflow.mobile.ui.screens.SessionToolApprovalsSection
import com.agentflow.mobile.ui.screens.isInaccessibleSessionError
import com.agentflow.mobile.viewmodel.NotificationsViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SessionParityUiState
import com.agentflow.mobile.viewmodel.SessionWorkItemsActions
import com.agentflow.mobile.viewmodel.SessionWorkItemsUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.serialization.json.JsonPrimitive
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
class NaraChatInboxTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun siftPolicyUsesRawKindThroughDeskMappersAndProtectsAllSevenKinds() {
        val protectedKinds = listOf(
            "approval",
            "question",
            "triage",
            "spec_approval",
            "pr_review",
            "conflict",
            "setup_change",
        )
        val mappedProtected = protectedKinds.mapIndexed { idx, kind ->
            DeskMappers.mapNotification(
                InboxItemDto(
                    id = "p-$idx",
                    kind = kind,
                    title = "보호 $kind",
                    createdAt = "2026-12-26T00:00:00Z",
                ),
            )
        }
        val mappedOther = DeskMappers.mapNotification(
            InboxItemDto(
                id = "o-1",
                kind = "info",
                title = "일반 안내",
                createdAt = "2026-12-26T00:01:00Z",
            ),
        )
        val entries = mappedProtected + mappedOther
        val partition = NaraInboxSiftPolicy.partition(entries)
        assertEquals(protectedKinds.size, partition.protected.size)
        assertEquals(listOf("o-1"), partition.siftable.map { it.id })

        var dismissedId = ""
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                NotificationsScreen(
                    entries = entries,
                    connected = true,
                    filter = NotificationFilter.ALL,
                    lastReadEpochMs = 0L,
                    nowMs = 3_000L,
                    onSelectFilter = {},
                    onMarkAllRead = {},
                    routeFor = { null },
                    onOpenRoute = {},
                    onBack = {},
                    canDismiss = true,
                    onDismissEntry = { dismissedId = it },
                )
            }
        }
        compose.onNodeWithTag("nara-sift-protected-note").assertIsDisplayed()
        compose.onNodeWithText("보호 항목 7건은 한 번에 닫지 않아요").assertIsDisplayed()
        compose.onNodeWithText("한 장씩 정리").performClick()
        compose.onNodeWithTag("nara-part-sift").assertIsDisplayed()
        compose.onNodeWithText("남은 수 1").assertIsDisplayed()
        compose.onNodeWithText("빼기").performClick()
        assertEquals("o-1", dismissedId)
    }

    @Test
    fun cardDeckCollapsesExpandsRespectsOfflineAndBlockingAsk() {
        val entries = listOf(
            NaraDeckEntry(id = "turn", title = "답을 만드는 중", detail = "진행 중"),
            NaraDeckEntry(id = "todo", title = "진행 현황 · 1건 끝남", detail = "정리"),
            NaraDeckEntry(id = "host", title = "메모리 부족", detail = "90%", isCritical = true),
        )
        var offline by mutableStateOf(false)
        var hasBlockingAsk by mutableStateOf(false)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                NaraConversationCardDeck(
                    entries = entries,
                    offline = offline,
                    hasBlockingAsk = hasBlockingAsk,
                    deckKey = "s-deck",
                )
            }
        }
        compose.onNodeWithText("외 2").assertIsDisplayed()
        compose.onNodeWithTag("nara-card-deck-toggle").performClick()
        compose.onNodeWithText("지금 3").assertIsDisplayed()
        compose.onNodeWithText("접기").performClick()
        compose.onNodeWithText("외 2").assertIsDisplayed()

        compose.runOnIdle { hasBlockingAsk = true }
        compose.onNodeWithText("메모리 부족").assertIsDisplayed()
        compose.onAllNodesWithTag("nara-card-deck-item-todo").assertCountEquals(0)

        compose.runOnIdle { offline = true }
        compose.onAllNodesWithTag("nara-card-deck").assertCountEquals(0)
    }

    @Test
    fun queueControlsDisableForReadOnlyEstopAndInaccessible() {
        var scope by mutableStateOf(MobileScope.MOBILE_READONLY.wire)
        var estopActive by mutableStateOf(false)
        var errorStatus by mutableStateOf<Int?>(null)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-1",
                        projectName = "Nara",
                        session = ProjectSessionSummary(sessionId = "s-1", projectId = "p-1", title = "대화", status = "running"),
                        queuedMessages = persistentListOf(
                            com.agentflow.mobile.core.model.QueuedSessionMessage("q-1", "대기 중"),
                        ),
                        errorMessage = errorStatus?.let { "HTTP $it" },
                        errorHttpStatus = errorStatus,
                    ),
                    scope = scope,
                    estopActive = estopActive,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        compose.onNodeWithTag("nara-queue-send-now").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-after-turn").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-cancel").assertIsNotEnabled()

        compose.runOnIdle {
            scope = MobileScope.MOBILE_STANDARD.wire
            estopActive = true
        }
        compose.onNodeWithTag("nara-queue-send-now").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-cancel").assertIsNotEnabled()

        compose.runOnIdle {
            estopActive = false
            errorStatus = 403
        }
        compose.onNodeWithTag("nara-queue-send-now").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-cancel").assertIsNotEnabled()
    }

    @Test
    fun queuedAlreadySentErrorUsesKoreanCopy() {
        val fakeApi = java.lang.reflect.Proxy.newProxyInstance(
            com.agentflow.mobile.core.network.api.AgentFlowApiService::class.java.classLoader,
            arrayOf(com.agentflow.mobile.core.network.api.AgentFlowApiService::class.java),
        ) { _, method, _ ->
            if (method.name == "sendQueuedMessageNow" || method.name == "deleteQueuedMessage") {
                retrofit2.Response.error<kotlinx.serialization.json.JsonObject>(
                    409,
                    okhttp3.ResponseBody.create(
                        null,
                        """{"error":{"code":"already_sent","message":"Message was already sent"}}""",
                    ),
                )
            } else {
                error("unexpected: ${method.name}")
            }
        } as com.agentflow.mobile.core.network.api.AgentFlowApiService
        val host = com.agentflow.mobile.core.model.HostProfile(
            id = "h1",
            displayName = "Desk",
            baseUrl = "https://desk.example.ts.net",
            transportKind = com.agentflow.mobile.core.model.TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = MobileScope.MOBILE_STANDARD.wire,
            isActive = true,
        )
        val repo = com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl(
            hostRepository = object : com.agentflow.mobile.domain.repository.HostConnectionRepository {
                override val profiles = kotlinx.coroutines.flow.MutableStateFlow(listOf(host))
                override val activeProfile = kotlinx.coroutines.flow.MutableStateFlow<com.agentflow.mobile.core.model.HostProfile?>(host)
                override val vpnState = kotlinx.coroutines.flow.MutableStateFlow(com.agentflow.mobile.core.model.VpnTransportState())
                override suspend fun saveAndActivateProfile(profile: com.agentflow.mobile.core.model.HostProfile, bearerToken: String?) = Unit
                override suspend fun switchActiveHost(profileId: String) = host
                override suspend fun removeProfile(profileId: String) = Unit
                override suspend fun pairFromPayload(payload: com.agentflow.mobile.core.model.PairingPayload, deviceLabel: String) = Result.success(host)
                override suspend fun probeHost(baseUrl: String, bearerToken: String?) = com.agentflow.mobile.core.model.HostProbeResult(reachable = true)
                override suspend fun activeBearerToken() = "tok"
                override suspend fun signOutActiveDevice() = Result.success(Unit)
                override suspend fun previewHost(baseUrl: String) = com.agentflow.mobile.core.model.HostPreview()
            },
            api = fakeApi,
        )
        val sendNowErr = kotlinx.coroutines.runBlocking { repo.sendQueuedMessageNow("s1", "m1") }.exceptionOrNull()
        val cancelErr = kotlinx.coroutines.runBlocking { repo.cancelQueuedMessage("s1", "m1") }.exceptionOrNull()
        assertEquals("이미 보냈거나 지운 말이에요.", sendNowErr?.message)
        assertEquals("이미 보냈거나 지운 말이에요.", cancelErr?.message)
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun pendingQueueBubbleTriggersSendNowHoldCancelAndLocksOffline() {
        val actions = mutableListOf<String>()
        var offline by mutableStateOf(false)
        var canControl by mutableStateOf(true)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                NaraPendingQueueBubble(
                    items = listOf(
                        NaraQueuedMessageItem("q1", "먼저 보낸 말"),
                        NaraQueuedMessageItem("q2", "새로 보낸 말"),
                    ),
                    offline = offline,
                    controlsEnabled = canControl,
                    onSendNow = { actions += "send:$it" },
                    onKeepAfterTurn = { actions += "hold:$it" },
                    onCancel = { actions += "cancel:$it" },
                )
            }
        }
        compose.onNodeWithText("기다리는 말 1").assertIsDisplayed()
        compose.onNodeWithText(NaraStoppedWorkCopy.SEND_NOW_WARNING).assertIsDisplayed()
        compose.onNodeWithTag("nara-queue-send-now").performClick()
        compose.onNodeWithTag("nara-queue-after-turn").performClick()
        compose.onNodeWithTag("nara-queue-cancel").performClick()
        assertEquals(listOf("send:q2", "hold:q2", "cancel:q2"), actions)

        actions.clear()
        compose.onNodeWithTag("nara-queue-open").performClick()
        val sheet = hasAnyAncestor(hasTestTag("nara-part-sheet"))
        compose.onAllNodes(hasText(NaraStoppedWorkCopy.SEND_NOW_WARNING) and sheet).assertCountEquals(1)
        compose.onAllNodes(hasText("고치기") and sheet).assertCountEquals(0)
        compose.onNodeWithTag("nara-queue-sheet-send-now-q1").performClick()
        compose.onNodeWithTag("nara-queue-sheet-cancel-q2").performClick()
        assertEquals(listOf("send:q1", "cancel:q2"), actions)

        compose.runOnIdle { canControl = false }
        compose.onNodeWithTag("nara-queue-sheet-send-now-q1").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-sheet-cancel-q2").assertIsNotEnabled()

        compose.runOnIdle {
            canControl = true
            offline = true
        }
        compose.onNodeWithTag("nara-queue-sheet-send-now-q1").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-sheet-cancel-q2").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-send-now").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-after-turn").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-cancel").assertIsNotEnabled()
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun idlePendingQueueShowsWaitingStateAndManualGuide() {
        var isRunning by mutableStateOf(false)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                NaraPendingQueueBubble(
                    items = listOf(
                        NaraQueuedMessageItem("q1", "남은 말", holdForTurnEnd = true),
                    ),
                    offline = false,
                    controlsEnabled = true,
                    isRunning = isRunning,
                    onSendNow = {},
                    onKeepAfterTurn = {},
                    onCancel = {},
                )
            }
        }
        compose.onNodeWithText("대기 중").assertIsDisplayed()
        compose.onNodeWithText("답이 끝나면 보내요").assertDoesNotExist()
        compose.onNodeWithText(NaraHeldQueueCopy.IDLE_QUEUE_GUIDE).assertIsDisplayed()
        compose.onNodeWithText(NaraStoppedWorkCopy.SEND_NOW_WARNING).assertDoesNotExist()
        compose.onNodeWithTag("nara-queue-send-now").assertIsEnabled()
        compose.onNodeWithTag("nara-queue-after-turn").assertDoesNotExist()
        compose.onNodeWithTag("nara-queue-cancel").assertIsEnabled()

        compose.runOnIdle { isRunning = true }
        compose.onNodeWithText("답이 끝나면 보내요").assertIsDisplayed()
        compose.onNodeWithText(NaraStoppedWorkCopy.SEND_NOW_WARNING).assertIsDisplayed()
        compose.onNodeWithTag("nara-queue-after-turn").assertIsDisplayed()
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun activeTurnKeepsRunningQueueGuideAndSendNowWarningWhileSending() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-run",
                        projectName = "프로젝트",
                        session = ProjectSessionSummary(
                            sessionId = "s-run",
                            projectId = "p-1",
                            title = "실행 중 대화",
                            status = "running",
                        ),
                        isSending = true,
                        queuedMessages = persistentListOf(QueuedSessionMessage("q1", "기다리는 말")),
                        heldQueuedMessageIds = persistentSetOf("q1"),
                    ),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        compose.onNodeWithText(NaraHeldQueueCopy.IDLE_QUEUE_GUIDE).assertDoesNotExist()
        compose.onNodeWithText(NaraStoppedWorkCopy.SEND_NOW_WARNING).assertIsDisplayed()
        compose.onNodeWithText("답이 끝나면 보내요").assertIsDisplayed()
        compose.onNodeWithTag("nara-queue-after-turn").assertIsDisplayed()
    }

    @Test
    fun inaccessibleSessionUsesStructuredStatusBlocksSendAndOffersRetry() {
        assertFalse(isInaccessibleSessionError(httpStatus = 500, errorCode = "request_14040"))
        assertTrue(isInaccessibleSessionError(httpStatus = 404, errorCode = null))
        assertTrue(isInaccessibleSessionError(httpStatus = null, errorCode = "project_forbidden"))

        var retries = 0
        var backClicks = 0
        val subagent = SubagentItem(
            itemId = "sub-1",
            sessionId = "s-1",
            childThreadId = "child-1",
            title = "코드 정리",
            status = SubagentStatus.IN_PROGRESS,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-1",
                        projectName = "Nara",
                        session = ProjectSessionSummary(
                            sessionId = "s-1",
                            projectId = "p-1",
                            title = "대화 1",
                            provider = "claude",
                            model = "sonnet",
                            status = "running",
                        ),
                        errorMessage = "대화 404",
                        errorHttpStatus = 404,
                        errorCode = "session_not_found",
                        subagents = SubagentUiState(
                            items = persistentListOf(subagent),
                            stopUnknownItemIds = persistentSetOf("sub-1"),
                        ),
                    ),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = { retries += 1 },
                    onBack = { backClicks += 1 },
                )
            }
        }
        compose.onNodeWithTag("nara-inaccessible-session-note").assertIsDisplayed()
        compose.onNodeWithText(NaraStoppedWorkCopy.INACCESSIBLE_TITLE).assertIsDisplayed()
        compose.onAllNodesWithTag("nara-input-meta").assertCountEquals(0)
        compose.onNodeWithText("다시 확인").performClick()
        assertEquals(1, retries)
        compose.onNodeWithText("목록으로").performClick()
        assertEquals(1, backClicks)
        compose.onNodeWithText(NaraStoppedWorkCopy.STOP_UNKNOWN).performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("이전 지시 찾기").assertCountEquals(0)
    }

    @Test
    fun interruptAlertHonorsSingleSlotGuardAndDismissesOnTurnChange() {
        val controller = NaraSheetController()
        controller.openAlert(
            NaraAlertSpec(
                title = "기존 알럿",
                body = "먼저 열린 창",
                confirmLabel = "확인",
                onConfirm = {},
            ),
        )
        var turnStart by mutableStateOf(1_000L)
        var interrupts = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller) {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            sessionId = "s-1",
                            projectName = "Nara",
                            session = ProjectSessionSummary(
                                sessionId = "s-1",
                                projectId = "p-1",
                                title = "대화",
                                status = "running",
                            ),
                            turnStartedAtEpochMs = turnStart,
                        ),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onInterrupt = { interrupts += 1 },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }
        compose.onNodeWithContentDescription("멈추기").performClick()
        compose.onAllNodesWithText(NaraStoppedWorkCopy.INTERRUPT_TITLE).assertCountEquals(0)
        compose.onNodeWithText("기존 알럿").assertIsDisplayed()

        compose.runOnIdle { controller.dismissAlert() }
        compose.onNodeWithContentDescription("멈추기").performClick()
        compose.onNodeWithText(NaraStoppedWorkCopy.INTERRUPT_TITLE).assertIsDisplayed()

        compose.runOnIdle { turnStart = 2_000L }
        compose.onAllNodesWithText(NaraStoppedWorkCopy.INTERRUPT_TITLE).assertCountEquals(0)
        assertNull(controller.activeAlert)
        assertEquals(0, interrupts)
    }

    @Test
    fun turnCardShowsElapsedWithAllSubagentsOpensSheetAndResetsWhenCleared() {
        val startedAt = System.currentTimeMillis() - (5 * 3_600 + 47 * 60 + 5) * 1_000L
        val initialItems = persistentListOf(
            SubagentItem("i-1", "s-1", childThreadId = "c-1", title = "시험 고치기", status = SubagentStatus.IN_PROGRESS),
            SubagentItem("i-2", "s-1", childThreadId = "c-2", title = "문서 찾기", status = SubagentStatus.COMPLETED),
        )
        var screenState by mutableStateOf(
            ProjectSessionUiState(
                sessionId = "s-1",
                projectName = "Nara",
                session = ProjectSessionSummary("s-1", "p-1", "대화", "running", provider = "claude"),
                turnStartedAtEpochMs = startedAt,
                subagents = SubagentUiState(items = initialItems),
            ),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = screenState,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        compose.onNodeWithText("5시간 47분 · 하위 작업 2").assertIsDisplayed()
        compose.onNodeWithTag("nara-card-deck-single").performClick()
        compose.onNodeWithTag("session-subagents-sheet").assertIsDisplayed()
        compose.onNode(hasText("시험 고치기") and hasAnyAncestor(hasTestTag("session-subagents-sheet"))).assertExists()
        compose.onNode(hasText("문서 찾기") and hasAnyAncestor(hasTestTag("session-subagents-sheet"))).assertExists()

        compose.runOnIdle { screenState = screenState.copy(subagents = SubagentUiState()) }
        compose.waitForIdle()
        compose.onAllNodesWithTag("session-subagents-sheet").assertCountEquals(0)

        compose.runOnIdle { screenState = screenState.copy(subagents = SubagentUiState(items = initialItems)) }
        compose.waitForIdle()
        compose.onAllNodesWithTag("session-subagents-sheet").assertCountEquals(0)
    }

    @Test
    fun elapsedLabelFreezesWhileMotionIsPaused() {
        val startedAt = System.currentTimeMillis() - 10_000L
        var paused by mutableStateOf(true)
        var initialLabel: String? = null
        compose.setContent {
            androidx.compose.runtime.CompositionLocalProvider(
                com.agentflow.mobile.core.designsystem.components.nara.LocalNaraMotionPaused provides paused,
            ) {
                AgentFlowTheme(darkTheme = false) {
                    val label = com.agentflow.mobile.ui.screens.rememberElapsedLabel(startedAt)
                    if (initialLabel == null) initialLabel = label
                    androidx.compose.material3.Text(label.orEmpty())
                }
            }
        }
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(3_000L)
        compose.waitForIdle()
        compose.onNodeWithText(requireNotNull(initialLabel)).assertIsDisplayed()
        compose.runOnIdle { paused = false }
    }

    @Test
    fun toolApprovalConfirmDialogRendersScrollableLongCommand() {
        val longCommand = (1..121).joinToString("\n") { "echo line-$it" }
        val approval = SessionToolApproval(
            approvalId = "ta-1",
            sessionId = "s-1",
            turnId = "t-1",
            provider = "local",
            requestId = "req-1",
            toolName = "bash",
            toolInput = JsonPrimitive(longCommand),
            riskLevel = ToolApprovalRiskLevel.LOW,
            mobileApprovable = true,
            actionHash = "a".repeat(64),
            status = "pending",
            decision = null,
            decisionReason = null,
            decidedBy = null,
            createdAt = "2026-12-26T00:00:00Z",
            expiresAt = "2026-12-26T01:00:00Z",
            decidedAt = null,
            consumedAt = null,
        )
        var decided = ""
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                SessionToolApprovalsSection(
                    state = SessionParityUiState(toolApprovals = persistentListOf(approval)),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    nowMs = 1_000L,
                    onRefresh = {},
                    onDecide = { _, decision -> decided = decision },
                )
            }
        }
        compose.onNodeWithText("승인").performClick()
        compose.onNodeWithTag("tool-approval-confirm-scroll").assertIsDisplayed()
        compose.onNode(hasText("echo line-121", substring = true) and hasAnyAncestor(isDialog())).performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("승인 실행").performClick()
        assertEquals("approve", decided)
    }

    @Test
    fun sessionTodoSheetRespectsActiveNaraSheetSlotGuard() {
        val controller = NaraSheetController()
        controller.openSheet("existing-sheet")
        var dismissed = false
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller) {
                    SessionTodoSheet(
                        sessionId = "s-1",
                        state = SessionWorkItemsUiState(),
                        canEdit = false,
                        lockReason = null,
                        isArchived = false,
                        actions = SessionWorkItemsActions(),
                        onDismiss = { dismissed = true },
                    )
                }
            }
        }
        compose.onAllNodesWithTag("session_todo_sheet").assertCountEquals(0)
        assertTrue(dismissed)
        assertEquals("existing-sheet", controller.activeSheetId)
    }

    @Test
    @OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
    fun dismissNotificationRespectsSkippedAfIdsUpdatedZeroAndClearsOnSnapshot() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val readStore = object : NotificationReadStore {
                override val lastReadEpochMs: StateFlow<Long> = MutableStateFlow(0L)
                override fun markAllRead(nowEpochMs: Long) = Unit
            }
            val responses = mutableMapOf(
                "af:p:c:attach_failed" to Result.success(InboxDismissResult(updated = 0, skippedAfIds = listOf("af:p:c:attach_failed"))),
                "n-zero" to Result.success(InboxDismissResult(updated = 0)),
                "n-ok" to Result.success(InboxDismissResult(updated = 1)),
            )
            val repo = object : DeskSnapshotRepository {
                override suspend fun fetchSnapshot() = error("unused")
                override suspend fun dismissInboxItems(ids: List<String>): Result<InboxDismissResult> =
                    responses.getValue(ids.single())
            }
            val vm = NotificationsViewModel(readStore = readStore, snapshotRepository = repo)
            var refreshes = 0

            vm.dismissNotification("af:p:c:attach_failed") { refreshes += 1 }
            advanceUntilIdle()
            assertTrue(vm.state.value.dismissedIds.isEmpty())
            assertEquals("치울 수 없는 항목이에요.", vm.state.value.dismissNotice)
            assertEquals(0, refreshes)

            vm.dismissNotification("n-zero") { refreshes += 1 }
            advanceUntilIdle()
            assertTrue(vm.state.value.dismissedIds.isEmpty())
            assertEquals("이미 처리됐거나 치울 수 없는 항목이에요.", vm.state.value.dismissNotice)
            assertEquals(0, refreshes)

            vm.dismissNotification("n-ok") { refreshes += 1 }
            advanceUntilIdle()
            assertEquals(setOf("n-ok"), vm.state.value.dismissedIds)
            assertEquals("알림을 정리했어요.", vm.state.value.dismissNotice)
            assertEquals(1, refreshes)

            vm.onSnapshotRefreshed()
            assertTrue(vm.state.value.dismissedIds.isEmpty())
            assertEquals("알림을 정리했어요.", vm.state.value.dismissNotice)
        } finally {
            Dispatchers.resetMain()
        }
    }
}
