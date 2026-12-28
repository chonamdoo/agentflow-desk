package com.agentflow.mobile

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.CreateSessionWorkItemRequest
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ReportedTodoEntry
import com.agentflow.mobile.core.model.ReportedTodoList
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemHistorySnapshot
import com.agentflow.mobile.core.model.SessionWorkItemsSnapshot
import com.agentflow.mobile.core.model.TransitionSessionWorkItemRequest
import com.agentflow.mobile.domain.repository.SessionWorkItemsRepository
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.IOException
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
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
@Config(sdk = [34], qualifiers = "w360dp-h2000dp-xhdpi")
class SessionTodoDraftViewModelAndUiTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val testDispatcher = StandardTestDispatcher()
    private val workItems = DraftWorkItemsRepo()
    private var openedViewModel: ProjectSessionViewModel? = null

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        openedViewModel?.closeSession("s1")
        Dispatchers.resetMain()
    }

    private class DraftSessionRepo : TestProjectSessionRepository {
        override suspend fun loadSession(sessionId: String) = Result.success(
            ProjectSessionDetail(
                session = ProjectSessionSummary(sessionId = sessionId, projectId = "proj-1", title = "할 일 대화", status = "idle"),
                reportedTodo = ReportedTodoList(
                    itemId = "todo:t1",
                    todos = persistentListOf(ReportedTodoEntry("하는 일", ReportedTodoStatus.IN_PROGRESS)),
                ),
            ),
        )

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

    private class DraftWorkItemsRepo : SessionWorkItemsRepository {
        var createGate: CompletableDeferred<Unit>? = null
        var createFailure: Throwable? = null
        val createdTitles = mutableListOf<String>()

        private fun snapshot(sessionId: String) = SessionWorkItemsSnapshot(
            sessionId = sessionId,
            workItems = listOf(SessionWorkItem(id = "wi-seed", sessionId = sessionId, title = "먼저 등록한 일")),
        )

        override suspend fun listWorkItems(sessionId: String) = Result.success(snapshot(sessionId))

        override suspend fun createWorkItem(
            sessionId: String,
            request: CreateSessionWorkItemRequest,
        ): Result<SessionWorkItemsSnapshot> {
            createGate?.await()
            createFailure?.let { return Result.failure(it) }
            createdTitles += request.title
            return Result.success(snapshot(sessionId))
        }

        override suspend fun transitionWorkItem(
            sessionId: String,
            itemId: String,
            request: TransitionSessionWorkItemRequest,
        ) = Result.success(snapshot(sessionId))

        override suspend fun listHistory(sessionId: String, itemId: String?) = Result.success(
            SessionWorkItemHistorySnapshot(sessionId = sessionId, workItemId = itemId, history = emptyList()),
        )
    }

    private fun showConversation() {
        val viewModel = ProjectSessionViewModel(
            repository = DraftSessionRepo(),
            realtimeRepository = null,
            workItemsRepository = workItems,
            idlePollIntervalMs = 60_000L,
        )
        openedViewModel = viewModel
        viewModel.openSession("s1", "Project")
        composeRule.setContent {
            val state by viewModel.state.collectAsState()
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
                    workItemsActions = viewModel.workItemsActions,
                )
            }
        }
        settle()
    }

    private fun settle() {
        composeRule.waitForIdle()
        testDispatcher.scheduler.runCurrent()
        composeRule.waitForIdle()
    }

    private fun click(tag: String) {
        composeRule.onNodeWithTag(tag).performScrollTo().performClick()
        settle()
    }

    private fun closeSheet() {
        composeRule.onNodeWithTag("session_todo_close").performClick()
        settle()
    }

    private fun type(tag: String, text: String) {
        composeRule.onNodeWithTag(tag).performScrollTo().performTextReplacement(text)
        settle()
    }

    private fun assertField(tag: String, text: String) {
        composeRule.onNodeWithTag(tag).performScrollTo().assertTextContains(text)
    }

    private fun writeChecklistDraft() {
        click("work_items_open_add_btn")
        type("work_items_title_input", "체크리스트에 쓰던 글")
        type("work_items_assignee_input", "체크리스트 담당")
        type("work_items_constraint_input", "체크리스트 조건")
    }

    private fun assertChecklistDraftKept() {
        assertField("work_items_title_input", "체크리스트에 쓰던 글")
        assertField("work_items_assignee_input", "체크리스트 담당")
        assertField("work_items_constraint_input", "체크리스트 조건")
    }

    private fun openTodoForm() {
        click("reported_todo_open_list")
        click("session_todo_add_btn")
    }

    private fun writeTodoDraft() {
        type("session_todo_title_input", "창에 쓰던 글")
        type("session_todo_assignee_input", "창 담당")
        type("session_todo_constraint_input", "창 조건")
    }

    private fun assertTodoDraftKept() {
        assertField("session_todo_title_input", "창에 쓰던 글")
        assertField("session_todo_assignee_input", "창 담당")
        assertField("session_todo_constraint_input", "창 조건")
    }

    @Test
    fun savingInTheTodoSheetClearsOnlyTheSheetDraft() {
        showConversation()
        writeChecklistDraft()
        openTodoForm()
        writeTodoDraft()

        click("session_todo_save_btn")

        assertEquals(listOf("창에 쓰던 글"), workItems.createdTitles)
        composeRule.onAllNodesWithTag("session_todo_title_input").assertCountEquals(0)
        click("session_todo_add_btn")
        composeRule.onAllNodesWithText("창에 쓰던 글").assertCountEquals(0)
        closeSheet()
        assertChecklistDraftKept()
    }

    @Test
    fun savingInTheChecklistClearsOnlyTheChecklistDraft() {
        val gate = CompletableDeferred<Unit>()
        workItems.createGate = gate
        showConversation()
        writeChecklistDraft()
        click("work_items_save_btn")
        openTodoForm()
        writeTodoDraft()

        gate.complete(Unit)
        settle()

        assertEquals(listOf("체크리스트에 쓰던 글"), workItems.createdTitles)
        assertTodoDraftKept()
        closeSheet()
        composeRule.onAllNodesWithTag("work_items_title_input").assertCountEquals(0)
    }

    @Test
    fun anOfflineSaveFromTheTodoSheetKeepsBothDrafts() {
        showConversation()
        writeChecklistDraft()
        openTodoForm()
        writeTodoDraft()
        workItems.createFailure = IOException("network offline")

        click("session_todo_save_btn")
        click("session_todo_refresh_btn")

        assertEquals(emptyList<String>(), workItems.createdTitles)
        assertTodoDraftKept()
        closeSheet()
        assertChecklistDraftKept()
    }

    @Test
    fun anOfflineSaveFromTheChecklistKeepsBothDrafts() {
        val gate = CompletableDeferred<Unit>()
        workItems.createGate = gate
        showConversation()
        writeChecklistDraft()
        click("work_items_save_btn")
        openTodoForm()
        writeTodoDraft()
        workItems.createFailure = IOException("network offline")

        gate.complete(Unit)
        settle()
        click("session_todo_refresh_btn")

        assertEquals(emptyList<String>(), workItems.createdTitles)
        assertTodoDraftKept()
        closeSheet()
        assertChecklistDraftKept()
    }

    @Test
    fun aRefusedSaveKeepsBothDraftsFromEitherSide() {
        workItems.createFailure = IllegalStateException("server refused")
        showConversation()
        writeChecklistDraft()
        click("work_items_save_btn")
        assertChecklistDraftKept()

        openTodoForm()
        writeTodoDraft()
        click("session_todo_save_btn")

        assertEquals(emptyList<String>(), workItems.createdTitles)
        assertTodoDraftKept()
        closeSheet()
        assertChecklistDraftKept()
    }

    @Test
    fun closingTheTodoFormStillDiscardsItsDraft() {
        showConversation()
        openTodoForm()
        writeTodoDraft()

        click("session_todo_add_btn")
        click("session_todo_add_btn")

        composeRule.onAllNodesWithText("창에 쓰던 글").assertCountEquals(0)
        composeRule.onAllNodesWithText("창 담당").assertCountEquals(0)
        composeRule.onAllNodesWithText("창 조건").assertCountEquals(0)
    }
}
