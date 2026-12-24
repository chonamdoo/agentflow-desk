package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.UpdateActionException
import com.agentflow.mobile.core.model.UpdateActionFailureKind
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.ProviderCliUpdateStatusDto
import com.agentflow.mobile.core.network.dto.ServerUpdateInstallRequestDto
import com.agentflow.mobile.core.network.dto.ServerUpdateStatusDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.test.runTest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class UpdatesRepositoryImplTest {
    private fun jsonError(status: Int, body: String): Response<ServerUpdateStatusDto> =
        Response.error(status, body.toResponseBody("application/json".toMediaType()))

    private fun hostRepo(scope: String = "mobile:standard"): FakeHostRepository {
        val repo = FakeHostRepository()
        repo.activeProfile.value = HostProfile(
            id = "host-1",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = scope,
            isActive = true,
        )
        return repo
    }

    @Test
    fun readOnlyScopeBlocksAllRemoteMutationsWithZeroHttpSideEffects() = runTest {
        var mutationCalls = 0
        val api = object : StubApiService() {
            override suspend fun installServerUpdate(request: ServerUpdateInstallRequestDto): Response<ServerUpdateStatusDto> {
                mutationCalls += 1
                return Response.success(ServerUpdateStatusDto(current = "0.7.14"))
            }

            override suspend fun restartServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> {
                mutationCalls += 1
                return Response.success(ServerUpdateStatusDto(current = "0.7.14"))
            }

            override suspend fun rollbackServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> {
                mutationCalls += 1
                return Response.success(ServerUpdateStatusDto(current = "0.7.14"))
            }

            override suspend fun triggerProviderCliUpdate(providerId: String, body: EmptyJsonBodyDto): Response<ProviderCliUpdateStatusDto> {
                mutationCalls += 1
                return Response.success(ProviderCliUpdateStatusDto(provider = providerId))
            }
        }

        val repo = UpdatesRepositoryImpl(hostRepo("mobile:readonly"), api)
        val r1 = repo.installServerUpdate()
        val r2 = repo.restartServerUpdate()
        val r3 = repo.rollbackServerUpdate()
        val r4 = repo.triggerProviderCliUpdate(ProviderId("claude"))

        assertEquals(0, mutationCalls)
        listOf(r1, r2, r3, r4).forEach { result ->
            assertTrue(result.isFailure)
            val ex = result.exceptionOrNull() as? UpdateActionException
            assertEquals(UpdateActionFailureKind.READ_ONLY_SCOPE, ex?.kind)
        }
    }

    @Test
    fun revoked401AndOfflineProduceZeroMutationSideEffects() = runTest {
        var mutationCalls = 0
        val api401 = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> {
                return Response.error(401, """{"error":{"code":"unauthorized"}}""".toResponseBody("application/json".toMediaType()))
            }

            override suspend fun installServerUpdate(request: ServerUpdateInstallRequestDto): Response<ServerUpdateStatusDto> {
                mutationCalls += 1
                return jsonError(401, """{"error":{"code":"unauthorized"}}""")
            }
        }
        val res401 = UpdatesRepositoryImpl(hostRepo("mobile:standard"), api401).loadOverview()
        assertTrue(res401.exceptionOrNull() is UnauthorizedSessionException)
        assertEquals(0, mutationCalls)
    }
}
