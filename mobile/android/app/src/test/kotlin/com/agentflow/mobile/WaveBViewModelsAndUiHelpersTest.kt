package com.agentflow.mobile

import com.agentflow.mobile.core.model.ResumableSession
import com.agentflow.mobile.core.model.ResumeRecoveryResult
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.SessionRecoveryRepository
import com.agentflow.mobile.viewmodel.SessionRecoveryViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class WaveBViewModelsAndUiHelpersTest {
    private val mainDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun sessionRecoveryViewModelLoadsAndResumesSessions() = runTest(mainDispatcher) {
        val session = ResumableSession(id = "s-1", projectId = "p-1", title = "작업 이어하기", status = "interrupted")
        val repo = object : SessionRecoveryRepository {
            override suspend fun loadResumableSessions() = Result.success(listOf(session))
            override suspend fun resumeSession(sessionId: String) =
                Result.success(ResumeRecoveryResult(ok = true, sessionId = sessionId, alreadyQueued = false, turnId = "t-1"))
        }
        val vm = SessionRecoveryViewModel(repo)
        vm.load()
        runCurrent()
        assertEquals(1, vm.state.value.sessions.size)

        vm.resume("s-1")
        runCurrent()
        assertTrue(vm.state.value.sessions.isEmpty())
        assertEquals("중단된 대화를 다시 시작했습니다", vm.messages.first())
    }
}
