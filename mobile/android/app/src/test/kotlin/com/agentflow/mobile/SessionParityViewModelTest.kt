package com.agentflow.mobile

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.SessionCompactReceipt
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.ToolApprovalRiskLevel
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionParityRepository
import com.agentflow.mobile.viewmodel.SessionParityViewModel
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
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
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class SessionParityViewModelTest {
    private val dispatcher = StandardTestDispatcher()
    private val host = HostProfile(
        id = "h1",
        displayName = "Host",
        baseUrl = "https://host.ts.net",
        scope = MobileScope.MOBILE_STANDARD.wire,
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        pairedAtEpochMs = 1L,
    )
    private val hash = "a".repeat(64)

    private fun approval(id: String) = SessionToolApproval(
        approvalId = id,
        sessionId = "s1",
        turnId = "t1",
        provider = "codex",
        requestId = "r-$id",
        toolName = "Read",
        toolInput = null,
        riskLevel = ToolApprovalRiskLevel.LOW,
        mobileApprovable = true,
        actionHash = hash,
        status = "pending",
        decision = null,
        decisionReason = null,
        decidedBy = null,
        createdAt = "2026-12-22T00:00:00Z",
        expiresAt = "2099-01-01T00:00:00Z",
        decidedAt = null,
        consumedAt = null,
    )

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun refreshToolApprovalsDiscardsStaleOlderResponse() = runTest {
        val gateFirst = CompletableDeferred<Result<List<SessionToolApproval>>>()
        var call = 0
        val repo = object : SessionParityRepository {
            override suspend fun compactSession(host: HostProfile, sessionId: String, focus: String?): Result<SessionCompactReceipt> =
                Result.success(SessionCompactReceipt(true, 1L, sessionId, "t1", null, null, "idle"))
            override suspend fun listToolApprovals(host: HostProfile, sessionId: String, status: String?): Result<List<SessionToolApproval>> {
                call++
                return if (call == 1) gateFirst.await() else Result.success(listOf(approval("fresh")))
            }
            override suspend fun decideToolApproval(host: HostProfile, sessionId: String, approvalId: String, decision: String, actionHash: String, reason: String?, nowEpochMs: Long): Result<SessionToolApproval> =
                Result.success(approval(approvalId).copy(status = "approved", decision = decision))
            override suspend fun respondToQuestion(host: HostProfile, sessionId: String, requestId: String, answers: Map<String, List<String>>): Result<Unit> =
                error("Unexpected respondToQuestion")
        }
        val vm = SessionParityViewModel(repo)
        vm.bind(host, "s1")
        runCurrent()
        vm.refreshToolApprovals()
        runCurrent()
        gateFirst.complete(Result.success(listOf(approval("stale"))))
        advanceUntilIdle()

        assertEquals(listOf("fresh"), vm.state.value.toolApprovals.map { it.approvalId })
    }

    @Test
    fun decideToolApprovalUpdatesListAndCompactStoresReceipt() = runTest {
        var pending = listOf(approval("a1"))
        val repo = object : SessionParityRepository {
            override suspend fun compactSession(host: HostProfile, sessionId: String, focus: String?): Result<SessionCompactReceipt> =
                Result.success(SessionCompactReceipt(true, 9L, sessionId, "t1", null, null, "idle"))
            override suspend fun listToolApprovals(host: HostProfile, sessionId: String, status: String?): Result<List<SessionToolApproval>> =
                Result.success(pending)
            override suspend fun decideToolApproval(host: HostProfile, sessionId: String, approvalId: String, decision: String, actionHash: String, reason: String?, nowEpochMs: Long): Result<SessionToolApproval> {
                pending = emptyList()
                return Result.success(approval(approvalId).copy(status = "approved", decision = decision))
            }
            override suspend fun respondToQuestion(host: HostProfile, sessionId: String, requestId: String, answers: Map<String, List<String>>): Result<Unit> =
                error("Unexpected respondToQuestion")
        }
        val vm = SessionParityViewModel(repo)
        vm.bind(host, "s1")
        advanceUntilIdle()
        assertEquals(1, vm.state.value.toolApprovals.size)

        vm.decideToolApproval(approval("a1"), "approve", nowEpochMs = 1_700_000_000_000L)
        advanceUntilIdle()
        assertTrue(vm.state.value.toolApprovals.isEmpty())

        vm.compactSession()
        advanceUntilIdle()
        assertEquals(9L, vm.state.value.lastCompactReceipt?.seq)
    }

    @Test
    fun globalApprovalErrorSurvivesRefreshPolicyIncrementsRevisionAndExportWaitsForAsyncCopy() = runTest {
        val copyGate = CompletableDeferred<Unit>()
        var queueCalls = 0
        val repo = object : SessionParityRepository {
            override suspend fun compactSession(host: HostProfile, sessionId: String, focus: String?): Result<SessionCompactReceipt> =
                Result.success(SessionCompactReceipt(true, 1L, sessionId, "t1", null, null, "idle"))
            override suspend fun listToolApprovals(host: HostProfile, sessionId: String, status: String?): Result<List<SessionToolApproval>> =
                Result.success(emptyList())
            override suspend fun listAllToolApprovals(host: HostProfile, status: String?): Result<List<SessionToolApproval>> =
                Result.success(emptyList())
            override suspend fun decideToolApproval(host: HostProfile, sessionId: String, approvalId: String, decision: String, actionHash: String, reason: String?, nowEpochMs: Long): Result<SessionToolApproval> =
                Result.failure(ParityFailureException("already_decided", "이미 처리된 승인입니다."))
            override suspend fun respondToQuestion(host: HostProfile, sessionId: String, requestId: String, answers: Map<String, List<String>>): Result<Unit> =
                error("Unexpected respondToQuestion")
            override suspend fun listQueuedMessages(host: HostProfile, sessionId: String): Result<List<com.agentflow.mobile.core.model.SessionQueuedMessage>> {
                queueCalls += 1
                return Result.success(emptyList())
            }
            override suspend fun updateCompactionPolicy(host: HostProfile, sessionId: String, mode: String, thresholdPercent: Int?): Result<Unit> =
                Result.success(Unit)
            override suspend fun exportSessionJson(host: HostProfile, sessionId: String): Result<String> =
                Result.success("""{"schemaVersion":1}""")
        }
        val vm = SessionParityViewModel(repo)
        vm.bind(host, "s1")
        advanceUntilIdle()
        assertEquals(0, queueCalls)

        vm.saveCompactionPolicy("custom", 70)
        advanceUntilIdle()
        assertEquals(1L, vm.state.value.compactionPolicyRevision)
        assertEquals("압축 정책을 저장했어요.", vm.state.value.compactionPolicyNotice)

        vm.refreshGlobalToolApprovals(host)
        advanceUntilIdle()
        vm.decideGlobalToolApproval(host, approval("a1"), "approve", nowEpochMs = 1_700_000_000_000L)
        advanceUntilIdle()
        assertEquals("이미 처리된 승인입니다.", vm.state.value.globalApprovalsError)

        var copiedText: String? = null
        vm.exportSessionJson { jsonText ->
            copiedText = jsonText
            copyGate.await()
        }
        runCurrent()
        assertEquals("""{"schemaVersion":1}""", copiedText)
        assertTrue(vm.state.value.exportingSession)
        assertNull(vm.state.value.answerMenuNotice)

        copyGate.complete(Unit)
        advanceUntilIdle()
        assertFalse(vm.state.value.exportingSession)
        assertEquals("대화 JSON을 복사했어요.", vm.state.value.answerMenuNotice)

        vm.exportSessionJson {
            throw IllegalStateException("클립보드 오류")
        }
        advanceUntilIdle()
        assertNull(vm.state.value.answerMenuNotice)
        assertEquals("클립보드 오류", vm.state.value.answerMenuError)
    }

    @Test
    fun exportSessionJsonRethrowsCancellationExceptionWithoutSettingError() = runTest {
        val repo = object : SessionParityRepository {
            override suspend fun compactSession(host: HostProfile, sessionId: String, focus: String?): Result<SessionCompactReceipt> =
                Result.success(SessionCompactReceipt(true, 1L, sessionId, "t1", null, null, "idle"))
            override suspend fun listToolApprovals(host: HostProfile, sessionId: String, status: String?): Result<List<SessionToolApproval>> =
                Result.success(emptyList())
            override suspend fun decideToolApproval(host: HostProfile, sessionId: String, approvalId: String, decision: String, actionHash: String, reason: String?, nowEpochMs: Long): Result<SessionToolApproval> =
                Result.success(approval(approvalId).copy(status = "approved", decision = decision))
            override suspend fun respondToQuestion(host: HostProfile, sessionId: String, requestId: String, answers: Map<String, List<String>>): Result<Unit> =
                error("Unexpected respondToQuestion")
            override suspend fun exportSessionJson(host: HostProfile, sessionId: String): Result<String> =
                Result.success("""{"schemaVersion":1}""")
        }
        val vm = SessionParityViewModel(repo)
        vm.bind(host, "s1")
        advanceUntilIdle()

        vm.exportSessionJson {
            throw CancellationException("cancelled")
        }
        advanceUntilIdle()
        assertFalse(vm.state.value.exportingSession)
        assertNull(vm.state.value.answerMenuNotice)
        assertNull(vm.state.value.answerMenuError)
    }
}
