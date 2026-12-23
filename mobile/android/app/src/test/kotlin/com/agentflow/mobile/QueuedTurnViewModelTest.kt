package com.agentflow.mobile

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.QueuedTurnRepository
import com.agentflow.mobile.viewmodel.QueuedTurnState
import com.agentflow.mobile.viewmodel.QueuedTurnViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class QueuedTurnViewModelTest {
    private val dispatcher = StandardTestDispatcher()
    private val host = HostProfile(
        id = "desk",
        displayName = "Desk",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
    )

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun theServersRefusalIsKeptForThatMessageAndTheConversationIsReadAgain() = runTest(dispatcher) {
        val codes = mutableMapOf("delete" to "owner_required", "send" to "unsupported")
        fun answer(kind: String): Result<Unit> = codes[kind]?.let { Result.failure(ParityFailureException(it, "raw")) }
            ?: Result.success(Unit)
        val viewModel = QueuedTurnViewModel(
            object : QueuedTurnRepository {
                override suspend fun sendNow(host: HostProfile, sessionId: String, queueId: String) = answer("send")
                override suspend fun delete(host: HostProfile, sessionId: String, queueId: String) = answer("delete")
            },
        )
        var reloads = 0

        viewModel.delete(host, "s1", "turn-t2") { reloads++ }
        viewModel.sendNow(host, "s1", "turn-t3") { reloads++ }
        assertEquals("turn-t2", viewModel.state.value.pendingId)
        runCurrent()
        assertEquals("이 말은 휴대폰에서 바꿀 수 없어요. 컴퓨터에서 해 주세요.", viewModel.state.value.failure)
        assertEquals("turn-t2", viewModel.state.value.failedId)
        assertEquals(1, reloads)

        viewModel.sendNow(host, "s1", "turn-t3") { reloads++ }
        runCurrent()
        assertEquals("지금 서버는 줄 선 말을 골라 보낼 수 없어요.", viewModel.state.value.failure)

        codes.clear()
        viewModel.delete(host, "s1", "turn-t2") { reloads++ }
        runCurrent()
        assertEquals(QueuedTurnState(), viewModel.state.value)
        assertEquals(3, reloads)
    }
}
