package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ProjectSessionViewModelTest {

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun openSessionLoadsMessagesAndSendMessageRefreshesHistory() = runTest(testDispatcher) {
        val storedMessages = mutableListOf(
            ProjectSessionMessage("m1", BotChatRole.USER, "하잉"),
            ProjectSessionMessage("m2", BotChatRole.ASSISTANT, "안녕하세요"),
        )
        val repo = object : ProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(
                        sessionId = sessionId,
                        projectId = "proj-desk",
                        title = "하잉",
                        status = "idle",
                        cardState = CardState.IDLE,
                    ),
                    messages = storedMessages.toImmutableList(),
                ),
            )

            override suspend fun sendMessage(sessionId: String, text: String): Result<String> {
                storedMessages += ProjectSessionMessage("m3", BotChatRole.USER, text)
                return Result.success("running")
            }
        }

        val vm = ProjectSessionViewModel(repo)
        vm.openSession("sess-1", projectName = "agentflow-desk")
        advanceUntilIdle()

        assertFalse(vm.state.value.isLoading)
        assertEquals("agentflow-desk", vm.state.value.projectName)
        assertEquals("하잉", vm.state.value.session?.title)
        assertEquals(2, vm.state.value.messages.size)

        vm.editInput("상태 알려줘")
        vm.sendMessage()
        advanceUntilIdle()

        assertEquals("", vm.state.value.inputText)
        assertEquals(3, vm.state.value.messages.size)
        assertEquals("상태 알려줘", vm.state.value.messages.last().content)
    }
}
