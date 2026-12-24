package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.ResumableSessionDto
import com.agentflow.mobile.core.network.dto.ResumableSessionsResponseDto
import com.agentflow.mobile.core.network.dto.ResumeRecoveryResponseDto
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class WaveBParityRepositoriesTest {
    @Test
    fun sessionRecoveryLoadsAndResumesAndBlocksReadonly() = runTest {
        val hostRepo = FakeHostRepository()
        val api = object : StubApiService() {
            override suspend fun getResumableSessions(): Response<ResumableSessionsResponseDto> =
                Response.success(
                    ResumableSessionsResponseDto(
                        sessions = listOf(
                            ResumableSessionDto(
                                id = "sess-1",
                                projectId = "proj-a",
                                title = "결제 모듈 리팩터링",
                                role = "worker",
                                status = "interrupted",
                                provider = "codex",
                                updatedAt = JsonPrimitive("2026-11-29T01:00:00Z"),
                                reason = "server_restart",
                            ),
                        ),
                    ),
                )

            override suspend fun resumeSessionRecovery(
                sessionId: String,
                body: EmptyJsonBodyDto,
            ): Response<ResumeRecoveryResponseDto> =
                Response.success(
                    ResumeRecoveryResponseDto(
                        ok = true,
                        sessionId = sessionId,
                        alreadyQueued = false,
                        turnId = "turn-9",
                    ),
                )
        }
        val repo = SessionRecoveryRepositoryImpl(hostRepo, api)
        val sessions = repo.loadResumableSessions().getOrThrow()
        assertEquals(1, sessions.size)
        assertEquals("sess-1", sessions[0].id)
        assertEquals("결제 모듈 리팩터링", sessions[0].title)

        val resumed = repo.resumeSession("sess-1").getOrThrow()
        assertTrue(resumed.ok)
        assertEquals("sess-1", resumed.sessionId)
        assertFalse(resumed.alreadyQueued)
        assertEquals("turn-9", resumed.turnId)

        hostRepo.activeProfile.value = HostProfile(
            id = "ro",
            displayName = "desk",
            baseUrl = "https://desk.tail9f.ts.net",
            scope = "mobile:readonly",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        assertTrue(repo.resumeSession("sess-1").isFailure)
    }
}
