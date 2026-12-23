package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ToolApprovalWait
import com.agentflow.mobile.core.network.dto.SessionToolApprovalDto
import com.agentflow.mobile.core.network.dto.SessionToolApprovalsListDto
import kotlinx.coroutines.runBlocking
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Test
import retrofit2.Response

class ToolApprovalWaitsTest {
    private fun waits(answer: Response<SessionToolApprovalsListDto>): List<ToolApprovalWait> {
        val api = object : StubApiService() {
            override suspend fun getToolApprovals(status: String): Response<SessionToolApprovalsListDto> {
                assertEquals("pending", status)
                return answer
            }
        }
        return runBlocking { DeskSnapshotRepositoryImpl(FakeHostRepository(), api).fetchSnapshot().getOrThrow() }.toolApprovalWaits
    }

    @Test
    fun pendingToolApprovalsOfEveryProviderReachTheSnapshot() {
        val providers = listOf("claude", "codex", "agy", "some-new-runner")
        val pending = providers.map {
            SessionToolApprovalDto(
                sessionId = "s-$it",
                provider = it,
                toolName = "Edit",
                riskLevel = "medium",
                status = "pending",
                createdAt = "2026-12-20T00:00:00Z",
            )
        }
        val others = listOf(
            SessionToolApprovalDto(sessionId = "s-done", status = "approved"),
            SessionToolApprovalDto(sessionId = null, status = "pending"),
        )
        val read = waits(Response.success(SessionToolApprovalsListDto(approvals = pending + others)))
        assertEquals(providers.map { "s-$it" }, read.map { it.sessionId })
        assertEquals(List(providers.size) { "Edit (보통 위험)" }, read.map { it.title })
    }

    @Test
    fun aRefusedReadLeavesTheSnapshotAsItWas() {
        assertEquals(emptyList<ToolApprovalWait>(), waits(Response.error(403, "".toResponseBody(null))))
    }
}
