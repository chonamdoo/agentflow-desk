package com.agentflow.mobile

import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionCompactReceipt
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.ToolApprovalRiskLevel
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionParityRepository
import com.agentflow.mobile.ui.screens.FollowSessionToolApprovals
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SessionToolApprovalsSection
import com.agentflow.mobile.ui.screens.lastQuestionId
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.SessionParityUiState
import com.agentflow.mobile.viewmodel.SessionParityViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class SessionToolApprovalLiveTest {
    @get:Rule
    val compose = createComposeRule()

    private val standard = MobileScope.MOBILE_STANDARD.wire
    private val host = HostProfile(
        id = "h1",
        displayName = "Host",
        baseUrl = "https://host.ts.net",
        scope = standard,
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        pairedAtEpochMs = 1L,
    )

    private fun approval(id: String, provider: String = "codex", tool: String = "Edit") = SessionToolApproval(
        approvalId = id,
        sessionId = "s1",
        turnId = "t1",
        provider = provider,
        requestId = "r-$id",
        toolName = tool,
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

    private class Server : SessionParityRepository {
        val all = mutableListOf<SessionToolApproval>()
        var refusal: ParityFailureException? = null
        var listFailure: ParityFailureException? = null
        var historyFailure: ParityFailureException? = null
        val lostAnswers = ArrayDeque<CompletableDeferred<Unit>>()

        fun settle(id: String, status: String, decision: String? = null, reason: String? = null) {
            all.replaceAll { if (it.approvalId == id) it.copy(status = status, decision = decision, decisionReason = reason) else it }
        }

        override suspend fun compactSession(host: HostProfile, sessionId: String, focus: String?): Result<SessionCompactReceipt> =
            error("Unexpected compactSession")

        val slowReads = ArrayDeque<CompletableDeferred<Unit>>()

        override suspend fun listToolApprovals(host: HostProfile, sessionId: String, status: String?): Result<List<SessionToolApproval>> {
            val read = all.filter { it.sessionId == sessionId && (status == null || it.status == status) }
            slowReads.removeFirstOrNull()?.await()
            listFailure?.let { return Result.failure(it) }
            historyFailure?.takeIf { status == null }?.let { return Result.failure(it) }
            return Result.success(read)
        }

        override suspend fun decideToolApproval(
            host: HostProfile,
            sessionId: String,
            approvalId: String,
            decision: String,
            actionHash: String,
            reason: String?,
            nowEpochMs: Long,
        ): Result<SessionToolApproval> {
            refusal?.let { return Result.failure(it) }
            settle(approvalId, if (decision == "approve") "approved" else "denied", decision)
            lostAnswers.removeFirstOrNull()?.let {
                it.await()
                return Result.failure(disconnected)
            }
            return Result.success(all.first { it.approvalId == approvalId })
        }

        override suspend fun respondToQuestion(
            host: HostProfile,
            sessionId: String,
            requestId: String,
            answers: Map<String, List<String>>,
        ): Result<Unit> = error("Unexpected respondToQuestion")
    }

    private companion object {
        val disconnected = ParityFailureException("network_error", "연결이 끊겼습니다. 다시 불러오세요.")
    }

    private val server = Server()
    private val changes = MutableSharedFlow<String>(extraBufferCapacity = 4)
    private val vm = SessionParityViewModel(server)

    private fun openConversation() {
        compose.setContent { FollowSessionToolApprovals(host, "s1", null, changes, vm) }
        compose.waitForIdle()
    }

    private fun announce(sessionId: String = "s1") {
        changes.tryEmit(sessionId)
        compose.waitForIdle()
    }

    private fun shown() = vm.state.value.toolApprovals.map { it.approvalId }

    @Test
    fun aRequestThatArrivesWhileTheConversationIsOpenAppearsForEveryProvider() {
        openConversation()
        assertEquals(emptyList<String>(), shown())

        val providers = listOf("claude", "codex", "agy", "never-seen-provider")
        providers.forEach { provider ->
            server.all += approval("ask-$provider", provider)
            announce()
            assertEquals("ask-$provider", shown().last())
        }
        assertEquals(providers.size, shown().size)
        assertNull(vm.state.value.approvalNotice)
    }

    @Test
    fun serverEventsAndReconnectsReachTheOpenConversation() {
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 4)
        val realtime = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = events
        }
        val sessions = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                Result.failure(IllegalStateException("not needed"))

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                Result.failure(IllegalStateException("not needed"))
        }
        val conversation = ProjectSessionViewModel(sessions, realtime)
        compose.setContent { FollowSessionToolApprovals(host, "s1", null, conversation.toolApprovalChanges, vm) }
        conversation.openSession("s1")
        compose.waitForIdle()

        server.all += approval("a1")
        events.tryEmit(DeskRealtimeEvent.SessionToolApprovalsChanged("s2", 1L))
        compose.waitForIdle()
        assertEquals(emptyList<String>(), shown())
        events.tryEmit(DeskRealtimeEvent.SessionToolApprovalsChanged("s1", 2L))
        compose.waitForIdle()
        assertEquals(listOf("a1"), shown())

        server.all += approval("a2")
        events.tryEmit(DeskRealtimeEvent.Reconnected(reason = "ws_connected", timestampEpochMs = 3L))
        compose.waitForIdle()
        assertEquals(listOf("a1", "a2"), shown())
        conversation.closeSession("s1")
    }

    @Test
    fun anotherConversationDoesNotRefreshThisOne() {
        openConversation()
        server.all += approval("a1")
        announce("s2")
        assertEquals(emptyList<String>(), shown())
    }

    @Test
    fun returningToTheSameConversationLoadsWhatArrivedMeanwhile() {
        openConversation()
        server.all += approval("a1")
        vm.bind(host, "s1")
        compose.waitForIdle()
        assertEquals(listOf("a1"), shown())
    }

    @Test
    fun aRequestSettledElsewhereExplainsWhyItDisappeared() {
        openConversation()
        listOf(
            Triple("expired", null, "expired") to "답할 시간이 지나 Edit 요청이 자동으로 거절됐어요.",
            Triple("expired", null, "provider_timeout") to "기다리는 시간이 지나 CLI가 Edit 요청을 취소했어요.",
            Triple("expired", null, "tool_ended") to "도구가 먼저 끝나 Edit 요청에 답할 필요가 없어졌어요.",
            Triple("expired", null, "turn_cancelled") to "작업이 멈춰 Edit 요청이 취소됐어요.",
            Triple("approved", "approve", null) to "다른 기기에서 Edit 실행을 승인했어요.",
            Triple("denied", "deny", null) to "다른 기기에서 Edit 실행을 거절했어요.",
        ).forEachIndexed { index, (outcome, notice) ->
            server.all += approval("a$index")
            announce()
            assertNull(vm.state.value.approvalNotice)
            server.settle("a$index", outcome.first, outcome.second, outcome.third)
            announce()
            assertEquals(emptyList<String>(), shown())
            assertEquals(notice, vm.state.value.approvalNotice)
        }
    }

    @Test
    fun myOwnDecisionIsNotReportedAsAnotherDevice() {
        server.all += approval("a1")
        openConversation()
        vm.decideToolApproval(server.all.single(), "approve")
        announce()
        assertEquals(emptyList<String>(), shown())
        assertEquals("도구 실행을 승인했습니다.", vm.state.value.approvalNotice)
    }

    @Test
    fun aRefusedDecisionReloadsTheListAndTellsWhatHappened() {
        server.all += listOf(approval("a1"), approval("a2"))
        openConversation()
        server.refusal = ParityFailureException("tool_approval_not_found", "찾을 수 없습니다.", httpStatus = 404)
        server.settle("a1", "denied", "deny")
        vm.decideToolApproval(approval("a1"), "approve")
        compose.waitForIdle()
        assertEquals(listOf("a2"), shown())
        assertEquals("다른 기기에서 Edit 실행을 거절했어요.", vm.state.value.approvalNotice)
        assertNull(vm.state.value.approvalsError)

        server.refusal = ParityFailureException("action_hash_mismatch", "승인 대상이 변경됐습니다.", isConflict = true)
        vm.decideToolApproval(approval("a2"), "approve")
        compose.waitForIdle()
        assertEquals(listOf("a2"), shown())
        assertEquals("승인 대상이 변경됐습니다.", vm.state.value.approvalsError)
    }

    @Test
    fun anAnswerSentAfterTheRequestEndedStillTellsWhatHappened() {
        server.all += approval("a1")
        openConversation()
        val asked = vm.state.value.toolApprovals.single()
        server.settle("a1", "expired", reason = "expired")
        announce()
        assertEquals(emptyList<String>(), shown())

        server.refusal = ParityFailureException("tool_approval_not_found", "찾을 수 없습니다.", httpStatus = 404)
        vm.decideToolApproval(asked, "approve")
        compose.waitForIdle()
        assertEquals("답할 시간이 지나 Edit 요청이 자동으로 거절됐어요.", vm.state.value.approvalNotice)
        assertNull(vm.state.value.approvalsError)
    }

    @Test
    fun aSlowListAfterMyAnswerDoesNotHideANewerRequest() {
        server.all += approval("a1")
        openConversation()
        val slow = CompletableDeferred<Unit>()
        server.slowReads += slow
        vm.decideToolApproval(server.all.single(), "approve")
        compose.waitForIdle()
        assertEquals(emptyList<String>(), shown())

        server.all += approval("a2")
        announce()
        assertEquals(listOf("a2"), shown())
        slow.complete(Unit)
        compose.waitForIdle()
        assertEquals(listOf("a2"), shown())
    }

    @Test
    fun anAnswerWhoseResultWasLostIsNotBlamedOnAnotherDevice() {
        server.all += approval("a1")
        openConversation()
        server.refusal = disconnected
        vm.decideToolApproval(server.all.single(), "approve")
        compose.waitForIdle()
        assertEquals(listOf("a1"), shown())
        assertEquals("연결이 끊겼습니다. 다시 불러오세요.", vm.state.value.approvalsError)

        server.settle("a1", "approved", "approve")
        announce()
        assertEquals(emptyList<String>(), shown())
        assertEquals("Edit 요청이 승인으로 처리됐어요.", vm.state.value.approvalNotice)
    }

    private fun loseTheAnswerAfterTheListDroppedTheRequest(): CompletableDeferred<Unit> {
        server.all += approval("a1", provider = "never-seen-provider")
        openConversation()
        val lost = CompletableDeferred<Unit>()
        server.lostAnswers += lost
        vm.decideToolApproval(server.all.single(), "approve")
        announce()
        assertEquals(emptyList<String>(), shown())
        assertNull(vm.state.value.approvalNotice)
        return lost
    }

    @Test
    fun aLostAnswerIsExplainedWhenTheRequestAlreadyLeftTheList() {
        loseTheAnswerAfterTheListDroppedTheRequest().complete(Unit)
        compose.waitForIdle()
        assertEquals("Edit 요청이 승인으로 처리됐어요.", vm.state.value.approvalNotice)
        assertNull(vm.state.value.approvalsError)
    }

    @Test
    fun aLostAnswerIsExplainedOnceTheConnectionReturns() {
        val lost = loseTheAnswerAfterTheListDroppedTheRequest()
        server.listFailure = disconnected
        lost.complete(Unit)
        compose.waitForIdle()
        assertNull(vm.state.value.approvalNotice)
        assertEquals(disconnected.message, vm.state.value.approvalsError)

        server.listFailure = null
        announce()
        assertEquals("Edit 요청이 승인으로 처리됐어요.", vm.state.value.approvalNotice)
        assertNull(vm.state.value.approvalsError)
    }

    @Test
    fun requestsThatEndTogetherAreAllExplained() {
        server.all += listOf(approval("a1"), approval("a2", tool = "Bash"))
        openConversation()
        server.settle("a1", "denied", "deny")
        server.settle("a2", "expired", reason = "expired")
        announce()
        assertEquals(
            setOf("다른 기기에서 Edit 실행을 거절했어요.", "답할 시간이 지나 Bash 요청이 자동으로 거절됐어요."),
            vm.state.value.approvalNotice.orEmpty().lines().toSet(),
        )
    }

    @Test
    fun aRefusalIsStillToldWhenARefreshOvertakesTheReload() {
        server.all += approval("a1", provider = "never-seen-provider")
        openConversation()
        server.refusal = ParityFailureException("action_hash_mismatch", "승인 대상이 변경됐습니다.", isConflict = true)
        val slow = CompletableDeferred<Unit>()
        server.slowReads += slow
        vm.decideToolApproval(server.all.single(), "approve")
        compose.waitForIdle()
        announce()
        slow.complete(Unit)
        compose.waitForIdle()
        assertEquals(listOf("a1"), shown())
        assertEquals("승인 대상이 변경됐습니다.", vm.state.value.approvalsError)

        announce()
        assertNull(vm.state.value.approvalsError)
    }

    @Test
    fun aReasonThatCouldNotBeReadIsReadAgainOnTheNextRefresh() {
        server.all += approval("a1", provider = "never-seen-provider")
        openConversation()
        server.settle("a1", "denied", "deny")
        server.historyFailure = disconnected
        announce()
        assertEquals(emptyList<String>(), shown())
        assertNull(vm.state.value.approvalNotice)

        server.historyFailure = null
        announce()
        assertEquals("다른 기기에서 Edit 실행을 거절했어요.", vm.state.value.approvalNotice)
    }

    @Test
    fun theConfirmationClosesWhenTheRequestEndsMeanwhile() {
        var parity by mutableStateOf(SessionParityUiState(toolApprovals = persistentListOf(approval("a1"))))
        val sent = mutableListOf<String>()
        compose.setContent {
            AgentFlowTheme {
                SessionToolApprovalsSection(parity, standard, 1_000L, onRefresh = {}, onDecide = { asked, _ -> sent += asked.approvalId })
            }
        }
        compose.onNodeWithText("승인").performClick()
        compose.onNodeWithText("승인 실행").assertIsDisplayed()
        parity = parity.copy(toolApprovals = persistentListOf(), approvalNotice = "답할 시간이 지나 Edit 요청이 자동으로 거절됐어요.")
        compose.waitForIdle()
        compose.onAllNodesWithText("승인 실행").assertCountEquals(0)
        compose.onNodeWithText("답할 시간이 지나 Edit 요청이 자동으로 거절됐어요.").assertIsDisplayed()
        assertEquals(emptyList<String>(), sent)
    }

    @Test
    fun theCardSaysWhyItCannotBeAnsweredNow() {
        var offline by mutableStateOf(true)
        var scope by mutableStateOf(standard)
        var nowMs by mutableStateOf(1_000L)
        var authExpired by mutableStateOf(false)
        compose.setContent {
            AgentFlowTheme {
                SessionToolApprovalsSection(
                    state = SessionParityUiState(toolApprovals = persistentListOf(approval("a1"))),
                    scope = scope,
                    nowMs = nowMs,
                    onRefresh = {},
                    onDecide = { _, _ -> },
                    offline = offline,
                    authExpired = authExpired,
                )
            }
        }
        compose.onNodeWithText("연결이 끊겨 지금은 답할 수 없어요. 다시 연결되면 답할 수 있어요.").assertIsDisplayed()
        compose.onNodeWithText("승인").assertIsNotEnabled()
        compose.onNodeWithText("거절").assertIsNotEnabled()

        offline = false
        compose.onNodeWithText("승인").assertIsEnabled()
        compose.onNodeWithText("거절").assertIsEnabled()

        scope = MobileScope.MOBILE_READONLY.wire
        compose.onNodeWithText("이 기기는 보기만 할 수 있어요. 답하려면 승인·검토 권한으로 다시 연결해 주세요.").assertIsDisplayed()
        compose.onNodeWithText("승인").assertIsNotEnabled()

        authExpired = true
        compose.onAllNodesWithText(NaraReconnectionCopy.COMPOSER_CLEARED).assertCountEquals(0)
        compose.onAllNodesWithText("이 기기는 보기만 할 수 있어요. 답하려면 승인·검토 권한으로 다시 연결해 주세요.").assertCountEquals(0)
        compose.onNodeWithText("승인").assertIsNotEnabled()
        compose.onNodeWithText("거절").assertIsNotEnabled()

        authExpired = false
        scope = standard
        nowMs = 5_000_000_000_000L
        compose.onNodeWithText("답할 시간이 지났어요.").assertIsDisplayed()
        compose.onNodeWithText("거절").assertIsNotEnabled()
    }

    private fun answers(range: IntRange) = range.map {
        ProjectSessionMessage("m$it", BotChatRole.ASSISTANT, "답변 $it", createdAtEpochMs = it.toLong())
    }

    private fun question(index: Int) =
        ProjectSessionMessage("m$index", BotChatRole.USER, "질문 $index", createdAtEpochMs = index.toLong())

    private fun conversation(messages: List<ProjectSessionMessage>) = ProjectSessionUiState(
        sessionId = "s1",
        session = ProjectSessionSummary(
            sessionId = "s1",
            projectId = "p1",
            title = "긴 대화",
            status = "running",
            updatedAtEpochMs = 1L,
        ),
        messages = messages.toImmutableList(),
    )

    @Composable
    private fun Conversation(state: ProjectSessionUiState, parity: SessionParityUiState) {
        ProjectSessionScreen(
            state = state,
            scope = standard,
            estopActive = false,
            hostMode = HostMode.NORMAL,
            onEditInput = {},
            onSendMessage = {},
            onLoadModels = { Result.success(emptyList()) },
            onSelectModel = {},
            onRetry = {},
            onBack = {},
            parityState = parity,
            toolApprovalsSlot = {
                SessionToolApprovalsSection(parity, standard, 1_000L, onRefresh = {}, onDecide = { _, _ -> })
            },
        )
    }

    @Test
    fun aPastResultStaysWithItsQuestionWhenTheConversationIsReopened() {
        var state by mutableStateOf(conversation(listOf(question(0)) + answers(1..40)))
        var open by mutableStateOf(true)
        compose.setContent {
            AgentFlowTheme {
                if (open) {
                    val parity by vm.state.collectAsState()
                    FollowSessionToolApprovals(host, "s1", state.lastQuestionId, changes, vm)
                    Conversation(state, parity)
                }
            }
        }
        fun reopen() {
            val loaded = state
            open = false
            state = conversation(emptyList())
            compose.waitForIdle()
            open = true
            compose.waitForIdle()
            state = loaded
            compose.waitForIdle()
        }
        compose.waitForIdle()
        server.all += approval("a1")
        announce()
        vm.decideToolApproval(server.all.single(), "approve")
        compose.waitForIdle()
        compose.onNodeWithText("도구 실행을 승인했습니다.").assertIsDisplayed()
        reopen()
        compose.onNodeWithText("도구 실행을 승인했습니다.").assertIsDisplayed()

        state = conversation(state.messages + question(41) + answers(42..80))
        compose.waitForIdle()
        compose.onAllNodesWithText("도구 실행을 승인했습니다.").assertCountEquals(0)
        reopen()
        compose.onAllNodesWithText("도구 실행을 승인했습니다.").assertCountEquals(0)

        server.listFailure = disconnected
        reopen()
        compose.onNodeWithText("연결이 끊겼습니다. 다시 불러오세요.").assertIsDisplayed()
        compose.onAllNodesWithText("도구 실행을 승인했습니다.").assertCountEquals(0)
    }

    @Test
    fun aWaitingRequestIsVisibleAtTheEndOfALongConversation() {
        var parity by mutableStateOf(SessionParityUiState(sessionId = "s1"))
        var messages by mutableStateOf(
            answers(1..40).toImmutableList(),
        )
        compose.setContent {
            AgentFlowTheme {
                Conversation(conversation(messages), parity)
            }
        }
        compose.waitForIdle()
        parity = parity.copy(toolApprovals = persistentListOf(approval("a1")))
        compose.waitForIdle()
        compose.onNodeWithTag("tool-approval-a1").assertIsDisplayed()

        parity = parity.copy(toolApprovals = persistentListOf(), approvalNotice = "도구 실행을 승인했습니다.")
        compose.onNodeWithText("도구 실행을 승인했습니다.").assertIsDisplayed()
        parity = parity.copy(approvalNotice = null, approvalsError = "승인 목록을 읽지 못했습니다.")
        compose.onNodeWithText("승인 목록을 읽지 못했습니다.").assertIsDisplayed()

        parity = parity.copy(approvalNotice = "도구 실행을 승인했습니다.", approvalsError = null)
        compose.waitForIdle()
        messages = (
            messages +
                ProjectSessionMessage("m41", BotChatRole.USER, "다음 질문", createdAtEpochMs = 41L) +
                ProjectSessionMessage("m42", BotChatRole.ASSISTANT, "다음 답변", createdAtEpochMs = 42L)
            ).toImmutableList()
        compose.waitForIdle()
        compose.onAllNodesWithText("도구 실행을 승인했습니다.").assertCountEquals(0)
    }
}
