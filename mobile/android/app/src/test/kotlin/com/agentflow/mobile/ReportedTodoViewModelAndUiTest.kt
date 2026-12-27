package com.agentflow.mobile

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ReportedTodoEntry
import com.agentflow.mobile.core.model.ReportedTodoList
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemHistoryEntry
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.SessionFailoverNotice
import com.agentflow.mobile.viewmodel.SessionWorkItemsActions
import com.agentflow.mobile.viewmodel.SessionWorkItemsUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ReportedTodoViewModelAndUiTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private class FakeRealtimeRepo : DeskRealtimeRepository {
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        override fun observeEvents(): Flow<DeskRealtimeEvent> = events
    }

    private class FakeSessionRepo : TestProjectSessionRepository {
        var todo: ReportedTodoList? = null
        var pending: CompletableDeferred<Result<ProjectSessionDetail>>? = null

        fun detail(sessionId: String, todoList: ReportedTodoList?) = ProjectSessionDetail(
            session = ProjectSessionSummary(sessionId = sessionId, projectId = "proj-1", title = "할 일 대화", status = "idle"),
            reportedTodo = todoList,
        )

        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
            pending?.also { pending = null }?.await() ?: Result.success(detail(sessionId, todo))

        override suspend fun loadModels(sessionId: String) = Result.success(emptyList<ChatModelOption>())
        override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?) = Result.success("ok")
        override suspend fun sendMessage(
            sessionId: String,
            text: String,
            selection: ChatModelOption?,
            attachments: List<ChatAttachmentDraft>,
        ) = Result.success("ok")

        override suspend fun interruptSession(sessionId: String) = Result.success("ok")
    }

    private fun todoList(vararg entries: Pair<String, ReportedTodoStatus>, itemId: String = "todo:t1") = ReportedTodoList(
        itemId = itemId,
        todos = entries.map { ReportedTodoEntry(it.first, it.second) }.toImmutableList(),
    )

    private fun updated(sessionId: String, list: ReportedTodoList) =
        DeskRealtimeEvent.ReportedTodoUpdated(sessionId = sessionId, todoList = list, timestampEpochMs = 1L)

    @Test
    fun liveUpdatesReplaceTheListAndSurviveReloadsAndOtherSessionsAreIgnored() = runTest(testDispatcher) {
        val first = todoList("조사하기" to ReportedTodoStatus.IN_PROGRESS)
        val second = todoList("조사하기" to ReportedTodoStatus.COMPLETED)
        val repo = FakeSessionRepo().apply { todo = first }
        val realtime = FakeRealtimeRepo()
        val vm = ProjectSessionViewModel(repository = repo, realtimeRepository = realtime, idlePollIntervalMs = 60_000L)

        vm.openSession("s1", "Project")
        runCurrent()
        assertEquals(first, vm.state.value.reportedTodo)

        realtime.events.emit(updated("s2", todoList("남의 일" to ReportedTodoStatus.PENDING)))
        runCurrent()
        assertEquals(first, vm.state.value.reportedTodo)

        repo.todo = second
        realtime.events.emit(updated("s1", second))
        runCurrent()
        assertEquals(second, vm.state.value.reportedTodo)

        vm.refresh()
        runCurrent()
        assertEquals(second, vm.state.value.reportedTodo)

        vm.openSession("s2", "Project")
        assertNull(vm.state.value.reportedTodo)
        vm.closeSession("s2")
    }

    @Test
    fun aLoadThatStartedBeforeALiveUpdateDoesNotPutTheOldListBack() = runTest(testDispatcher) {
        val old = todoList("조사하기" to ReportedTodoStatus.IN_PROGRESS)
        val fresh = todoList("조사하기" to ReportedTodoStatus.COMPLETED)
        val repo = FakeSessionRepo().apply { todo = old }
        val realtime = FakeRealtimeRepo()
        val vm = ProjectSessionViewModel(repository = repo, realtimeRepository = realtime, idlePollIntervalMs = 60_000L)
        vm.openSession("s1", "Project")
        runCurrent()

        val slow = CompletableDeferred<Result<ProjectSessionDetail>>()
        repo.pending = slow
        vm.refresh()
        runCurrent()
        realtime.events.emit(updated("s1", fresh))
        runCurrent()
        slow.complete(Result.success(repo.detail("s1", old)))
        runCurrent()

        assertEquals(fresh, vm.state.value.reportedTodo)
        vm.closeSession("s1")
    }

    private fun showScreen(
        todoList: ReportedTodoList?,
        workItems: List<SessionWorkItem> = emptyList(),
        scope: MobileScope = MobileScope.MOBILE_STANDARD,
        fontScale: Float = 1f,
        actions: SessionWorkItemsActions = SessionWorkItemsActions(),
        history: List<SessionWorkItemHistoryEntry> = emptyList(),
        showHistory: Boolean = false,
    ) {
        val state = ProjectSessionUiState(
            sessionId = "s1",
            session = ProjectSessionSummary(sessionId = "s1", projectId = "proj-1", title = "할 일 대화", status = "idle"),
            messages = persistentListOf(ProjectSessionMessage("m1", BotChatRole.ASSISTANT, "진행할게요")),
            reportedTodo = todoList,
            workItems = SessionWorkItemsUiState(
                items = workItems.toImmutableList(),
                isLoadedOnce = true,
                history = history.toImmutableList(),
                showHistory = showHistory,
            ),
        )
        composeRule.setContent {
            val density = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(density.density, fontScale)) {
                AgentFlowTheme {
                    ProjectSessionScreen(
                        state = state,
                        scope = scope.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        workItemsActions = actions,
                    )
                }
            }
        }
    }

    private fun showCard() {
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("reported_todo_card"))
    }

    private fun openList() {
        showCard()
        composeRule.onNodeWithTag("reported_todo_open_list").performScrollTo().performClick()
    }

    private fun workItem(id: String, status: SessionWorkItemStatus, constraint: String? = null) = SessionWorkItem(
        id = id,
        sessionId = "s1",
        title = "항목 $id",
        status = status,
        verbatimConstraint = constraint,
    )

    private val everyStatus = arrayOf(
        "끝난 일" to ReportedTodoStatus.COMPLETED,
        "하는 일" to ReportedTodoStatus.IN_PROGRESS,
        "남은 일" to ReportedTodoStatus.PENDING,
        "그만둔 일" to ReportedTodoStatus.CANCELLED,
        "모르는 상태의 일" to ReportedTodoStatus.UNKNOWN,
    )

    @Test
    fun theCardCountsWithoutCancelledRowsAndNamesUnknownOnes() {
        showScreen(todoList(*everyStatus))
        showCard()

        composeRule.onNodeWithText("할 일 1/4").assertIsDisplayed()
        composeRule.onNodeWithTag("reported_todo_row_0").assertTextContains("완료")
        composeRule.onNodeWithTag("reported_todo_row_1").assertTextContains("진행 중")
        composeRule.onNodeWithTag("reported_todo_row_2").assertTextEquals("남은 일")
        composeRule.onNodeWithTag("reported_todo_row_3").assertTextContains("취소")
        composeRule.onNodeWithTag("reported_todo_row_4").assertTextContains("미확인")
    }

    @Test
    fun longRowsWrapAtDoubleFontSizeOn360WideScreens() {
        val long = "신청 화면에 남은 자리를 계산해서 보여 주고 마감되면 신청 단추를 끄는 일을 끝까지 확인하기"
        showScreen(todoList(long to ReportedTodoStatus.IN_PROGRESS), fontScale = 2f)
        showCard()

        val layouts = mutableListOf<TextLayoutResult>()
        composeRule.onNodeWithText(long, useUnmergedTree = true)
            .performScrollTo()
            .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        assertFalse(layouts.single().hasVisualOverflow)
        composeRule.onNodeWithTag("reported_todo_open_list").performScrollTo().assertIsDisplayed().assertHeightIsAtLeast(48.dp)
    }

    @Test
    fun aConversationWithoutAReportedListHasNoCard() {
        showScreen(null)

        composeRule.onAllNodesWithTag("reported_todo_card").assertCountEquals(0)
    }

    @Test
    fun theListButtonOpensThisSessionsWorkItemsAndDoneNeedsEvidence() {
        val transitions = mutableListOf<Triple<String, SessionWorkItemStatus, String?>>()
        showScreen(
            todoList = todoList("하는 일" to ReportedTodoStatus.IN_PROGRESS),
            workItems = listOf(workItem("wi-1", SessionWorkItemStatus.OPEN, constraint = "저녁에는 보내지 않기")),
            actions = SessionWorkItemsActions(onTransitionItem = { id, status, evidence -> transitions += Triple(id, status, evidence) }),
        )
        composeRule.onAllNodesWithTag("session_todo_sheet").assertCountEquals(0)

        openList()

        composeRule.onNodeWithTag("session_todo_sheet").assertIsDisplayed()
        composeRule.onNodeWithTag("session_todo_row_wi-1").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        composeRule.onNodeWithText("저녁에는 보내지 않기").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("session_todo_done_wi-1").performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithTag("session_todo_evidence_wi-1").performScrollTo().performTextReplacement("검사 통과")
        composeRule.onNodeWithTag("session_todo_done_wi-1").performScrollTo().assertIsEnabled().performClick()
        composeRule.onNodeWithTag("session_todo_block_wi-1").performScrollTo().performClick()
        composeRule.onNodeWithTag("session_todo_start_wi-1").performScrollTo().performClick()
        composeRule.onNodeWithTag("session_todo_drop_wi-1").performScrollTo().performClick()

        assertEquals(
            listOf<Triple<String, SessionWorkItemStatus, String?>>(
                Triple("wi-1", SessionWorkItemStatus.VERIFIED_DONE, "검사 통과"),
                Triple("wi-1", SessionWorkItemStatus.BLOCKED, null),
                Triple("wi-1", SessionWorkItemStatus.IN_PROGRESS, null),
                Triple("wi-1", SessionWorkItemStatus.DROPPED_BY_USER, "검사 통과"),
            ),
            transitions,
        )
        composeRule.onNodeWithTag("session_todo_close").performClick()
        composeRule.onAllNodesWithTag("session_todo_sheet").assertCountEquals(0)
    }

    @Test
    fun theSheetAddsItemsAndShowsTheChangeLog() {
        val created = mutableListOf<Triple<String, String?, String?>>()
        var historyToggles = 0
        showScreen(
            todoList = todoList("하는 일" to ReportedTodoStatus.IN_PROGRESS),
            actions = SessionWorkItemsActions(
                onCreateTodoSheetItem = { title, assignee, constraint -> created += Triple(title, assignee, constraint) },
                onToggleHistory = { historyToggles += 1 },
            ),
        )
        openList()

        composeRule.onNodeWithTag("session_todo_add_btn").performScrollTo().performClick()
        composeRule.onNodeWithTag("session_todo_save_btn").performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithTag("session_todo_title_input").performScrollTo().performTextReplacement("문자 보내기")
        composeRule.onNodeWithTag("session_todo_constraint_input").performScrollTo().performTextReplacement("9시 전")
        composeRule.onNodeWithTag("session_todo_save_btn").performScrollTo().assertIsEnabled().performClick()
        composeRule.onNodeWithTag("session_todo_history_btn").performScrollTo().performClick()

        assertEquals(listOf(Triple<String, String?, String?>("문자 보내기", null, "9시 전")), created)
        assertEquals(1, historyToggles)
    }

    private val changes = List(3) { index ->
        SessionWorkItemHistoryEntry(
            id = index.toLong(), sessionId = "s1", workItemId = "wi-1", revision = index.toLong(), action = "created",
            actor = "phone", toStatus = SessionWorkItemStatus.OPEN, title = "항목 wi-1",
        )
    }

    @Test
    fun aClosedChangeLogShowsNoCountThatCouldBeOldAndTheSheetSaysTheListsDiffer() {
        showScreen(todoList = todoList("하는 일" to ReportedTodoStatus.IN_PROGRESS), history = changes)
        openList()
        composeRule.onNodeWithTag("session_todo_source_note").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("바뀐 기록").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("바뀐 기록 3").assertCountEquals(0)
    }

    @Test
    fun anOpenChangeLogShowsItsCount() {
        showScreen(todoList = todoList("하는 일" to ReportedTodoStatus.IN_PROGRESS), history = changes, showHistory = true)
        openList()
        composeRule.onNodeWithText("바뀐 기록 3").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun aReadOnlyPhoneSeesTheListButCannotChangeIt() {
        showScreen(
            todoList = todoList("하는 일" to ReportedTodoStatus.IN_PROGRESS),
            workItems = listOf(workItem("wi-1", SessionWorkItemStatus.OPEN)),
            scope = MobileScope.MOBILE_READONLY,
        )

        openList()

        composeRule.onNodeWithTag("session_todo_lock_notice").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithTag("session_todo_add_btn").assertCountEquals(0)
        composeRule.onNodeWithTag("session_todo_row_wi-1").performScrollTo().performClick()
        composeRule.onAllNodesWithTag("session_todo_done_wi-1").assertCountEquals(0)
        composeRule.onAllNodesWithTag("session_todo_evidence_wi-1").assertCountEquals(0)
    }

    private fun failover(scope: String, targetId: String) = DeskRealtimeEvent.ProviderFailover(
        scope = scope,
        reason = "usage_limit_reached",
        fromProvider = "claude",
        fromAccountLabel = "집 계정",
        toProvider = "claude",
        toAccountLabel = "회사 계정",
        resetsAt = null,
        targetId = targetId,
        projectId = null,
        title = null,
        body = null,
        timestampEpochMs = 1L,
    )

    @Test
    fun failoverNoticeStaysInItsOwnSessionAndClearsOnReconnectSwitchAndDelete() = runTest(testDispatcher) {
        val realtime = FakeRealtimeRepo()
        val vm = ProjectSessionViewModel(repository = FakeSessionRepo(), realtimeRepository = realtime, idlePollIntervalMs = 60_000L)
        vm.openSession("s1", "Project")
        runCurrent()

        realtime.events.emit(failover("bot", "s1"))
        realtime.events.emit(failover("session", "s2"))
        realtime.events.emit(failover("session", ""))
        runCurrent()
        assertNull(vm.state.value.failoverNotice)

        val own = failover("session", "s1")
        realtime.events.emit(own)
        runCurrent()
        assertEquals(own, vm.state.value.failoverNotice?.event)
        vm.refresh()
        runCurrent()
        assertEquals(own, vm.state.value.failoverNotice?.event)

        realtime.events.emit(DeskRealtimeEvent.Reconnected(reason = "ws_reconnected", timestampEpochMs = 2L))
        runCurrent()
        assertNull(vm.state.value.failoverNotice)

        realtime.events.emit(own)
        runCurrent()
        vm.openSession("s2", "Project")
        runCurrent()
        assertNull(vm.state.value.failoverNotice)

        val second = failover("session", "s2")
        realtime.events.emit(second)
        runCurrent()
        assertEquals(second, vm.state.value.failoverNotice?.event)
        realtime.events.emit(DeskRealtimeEvent.SessionDeleted(sessionId = "s2", projectId = null, timestampEpochMs = 3L))
        runCurrent()
        assertTrue(vm.state.value.isDeleted)
        assertNull(vm.state.value.failoverNotice)
        vm.closeSession("s2")
    }

    @Test
    fun failoverLineRendersRightAfterTheMessageItFollowed() {
        val state = ProjectSessionUiState(
            sessionId = "s1",
            session = ProjectSessionSummary(sessionId = "s1", projectId = "proj-1", title = "계정 전환", status = "idle"),
            messages = persistentListOf(
                ProjectSessionMessage("m1", BotChatRole.USER, "저장을 확인해 줘"),
                ProjectSessionMessage("m2", BotChatRole.ASSISTANT, "저장을 확인했어요"),
            ),
            failoverNotice = SessionFailoverNotice(failover("session", "s1"), "m1"),
        )
        composeRule.setContent {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = state,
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
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("session-failover-line"))
        val line = composeRule.onNodeWithText("집 계정 한도 도달 → 회사 계정으로 이어서 실행").assertIsDisplayed()
        val lineTop = line.getUnclippedBoundsInRoot().top
        assertTrue(composeRule.onNodeWithText("저장을 확인해 줘").getUnclippedBoundsInRoot().top < lineTop)
        assertTrue(lineTop < composeRule.onNodeWithText("저장을 확인했어요").getUnclippedBoundsInRoot().top)
    }
}
