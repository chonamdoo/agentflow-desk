package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.UnauthenticatedAgentFlowApiService
import com.agentflow.mobile.core.network.dto.BotsListResponseDto
import com.agentflow.mobile.core.network.dto.EnvironmentInfoDto
import com.agentflow.mobile.core.network.dto.HealthResponseDto
import com.agentflow.mobile.core.network.dto.PairExchangeResponseDto
import com.agentflow.mobile.core.network.dto.SignOutResponseDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.storage.HostProfileStore
import com.agentflow.mobile.core.network.vpn.VpnTransportMonitor
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import okhttp3.RequestBody
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

@OptIn(ExperimentalCoroutinesApi::class)
class HostConnectionRepositoryImplTest {

    private class RecordingHostProfileStore : HostProfileStore {
        private val mutableProfiles = MutableStateFlow<List<HostProfile>>(emptyList())
        private val tokens = LinkedHashMap<String, String>()
        val operations = mutableListOf<String>()

        override val profilesFlow: Flow<List<HostProfile>> = mutableProfiles

        override suspend fun readProfiles(): List<HostProfile> = mutableProfiles.value

        override suspend fun saveProfiles(profiles: List<HostProfile>) {
            operations += "saveProfiles:${profiles.firstOrNull()?.id}"
            mutableProfiles.value = profiles
        }

        override suspend fun saveToken(profileId: String, token: String?) {
            operations += "saveToken:$profileId:${token ?: "null"}"
            if (token.isNullOrBlank()) {
                tokens.remove(profileId)
            } else {
                tokens[profileId] = token
            }
        }

        override suspend fun readToken(profileId: String): String? = tokens[profileId]
        override suspend fun forgetUnlistedTokens() {
            tokens.keys.retainAll(mutableProfiles.value.map { it.id }.toSet())
        }
    }

    private class FakeVpnMonitor : VpnTransportMonitor {
        override val state: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override fun refresh() = Unit
    }

    private class StubUnauthenticatedApi : UnauthenticatedAgentFlowApiService {
        override suspend fun probeHealth(fullUrl: String): Response<HealthResponseDto> =
            Response.success(HealthResponseDto(ok = true, version = "0.7.10"))

        override suspend fun getEnvironmentInfo(fullUrl: String): Response<EnvironmentInfoDto> =
            Response.success(EnvironmentInfoDto(environmentId = "env-1"))

        override suspend fun exchangePairingCode(
            fullUrl: String,
            request: RequestBody,
        ): Response<PairExchangeResponseDto> = throw UnsupportedOperationException()
    }

    private val noBiometricKeys = object : BiometricKeyProvider {
        override fun publicKeyBase64(): String? = null
    }

    private fun sampleProfile(id: String = "pair-desk-tail9f-ts-net") = HostProfile(
        id = id,
        displayName = "desk.tail9f.ts.net",
        baseUrl = "https://desk.tail9f.ts.net",
        tailscaleHost = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
    )

    @Test
    fun saveAndActivateProfileWritesTokenBeforeProfilesAndUpdatesRegistryBeforeStateFlow() = runTest {
        val store = RecordingHostProfileStore()
        val registry = ActiveHostRegistry()
        val repoScope = TestScope(UnconfinedTestDispatcher(testScheduler))
        val repo = HostConnectionRepositoryImpl(
            store = store,
            activeHostRegistry = registry,
            unauthenticatedApiService = StubUnauthenticatedApi(),
            vpnMonitor = FakeVpnMonitor(),
            apiService = StubApiService(),
            biometricKeys = noBiometricKeys,
            scope = repoScope,
            clockMs = { 1_000L },
        )

        val tokensObservedOnActiveProfileEmit = mutableListOf<String?>()
        val collectorJob = backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) {
            repo.activeProfile.collect { active ->
                if (active != null) {
                    tokensObservedOnActiveProfileEmit += registry.snapshot()?.bearerToken
                }
            }
        }

        repo.saveAndActivateProfile(sampleProfile(), "tok_initial_1")
        repoScope.advanceUntilIdle()
        advanceUntilIdle()
        collectorJob.cancel()

        assertEquals(
            listOf(
                "saveToken:pair-desk-tail9f-ts-net:tok_initial_1",
                "saveProfiles:pair-desk-tail9f-ts-net",
            ),
            store.operations,
        )
        assertTrue(tokensObservedOnActiveProfileEmit.isNotEmpty())
        assertTrue(tokensObservedOnActiveProfileEmit.all { it == "tok_initial_1" })
        assertEquals("tok_initial_1", registry.snapshot()?.bearerToken)
    }

    @Test
    fun rePairingSameHostWithRotatedTokenEmitsNewProfileWithoutStateFlowConflation() = runTest {
        val store = RecordingHostProfileStore()
        val registry = ActiveHostRegistry()
        val repoScope = TestScope(UnconfinedTestDispatcher(testScheduler))
        val repo = HostConnectionRepositoryImpl(
            store = store,
            activeHostRegistry = registry,
            unauthenticatedApiService = StubUnauthenticatedApi(),
            vpnMonitor = FakeVpnMonitor(),
            apiService = StubApiService(),
            biometricKeys = noBiometricKeys,
            scope = repoScope,
            clockMs = { 5_000L },
        )

        val emittedProfiles = mutableListOf<HostProfile>()
        val collectorJob = backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) {
            repo.activeProfile.collect { active ->
                if (active != null) emittedProfiles += active
            }
        }

        val profile = sampleProfile()
        repo.saveAndActivateProfile(profile, "tok_v1")
        repoScope.advanceUntilIdle()
        advanceUntilIdle()

        repo.saveAndActivateProfile(profile, "tok_v2")
        repoScope.advanceUntilIdle()
        advanceUntilIdle()
        collectorJob.cancel()

        assertEquals(2, emittedProfiles.size)
        assertTrue(emittedProfiles[1].pairedAtEpochMs > emittedProfiles[0].pairedAtEpochMs)
        assertEquals("tok_v2", registry.snapshot()?.bearerToken)
        assertEquals("tok_v2", repo.activeBearerToken())
    }

    @Test
    fun deskSnapshotRepositoryFailsFastWithUnauthorizedSessionExceptionOn401() = runTest {
        var botsRequested = false
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.error(401, """{"error":{"code":"unauthorized"}}""".toResponseBody())

            override suspend fun getBots(): Response<BotsListResponseDto> {
                botsRequested = true
                return super.getBots()
            }
        }
        val repo = DeskSnapshotRepositoryImpl(FakeHostRepository(), api)
        val result = repo.fetchSnapshot()

        assertTrue(result.isFailure)
        assertTrue(result.exceptionOrNull() is UnauthorizedSessionException)
        assertFalse(botsRequested)
    }

    @Test
    fun signOutActiveDeviceRemovesProfileOn401ButKeepsItOn403() = runTest {
        val store = RecordingHostProfileStore()
        val registry = ActiveHostRegistry()
        val repoScope = TestScope(UnconfinedTestDispatcher(testScheduler))
        var statusCode = 403
        val api = object : StubApiService() {
            override suspend fun signOut(): Response<SignOutResponseDto> =
                Response.error(statusCode, """{"error":{"code":"err"}}""".toResponseBody())
        }
        val repo = HostConnectionRepositoryImpl(
            store = store,
            activeHostRegistry = registry,
            unauthenticatedApiService = StubUnauthenticatedApi(),
            vpnMonitor = FakeVpnMonitor(),
            apiService = api,
            biometricKeys = noBiometricKeys,
            scope = repoScope,
            clockMs = { 9_000L },
        )
        val profile = sampleProfile()
        repo.saveAndActivateProfile(profile, "tok_active")
        repoScope.advanceUntilIdle()
        advanceUntilIdle()

        assertTrue(repo.signOutActiveDevice().isFailure)
        assertEquals(1, store.readProfiles().size)
        assertEquals(profile.id, repo.activeProfile.value?.id)
        assertEquals("tok_active", store.readToken(profile.id))

        statusCode = 401
        assertTrue(repo.signOutActiveDevice().isSuccess)
        assertTrue(store.readProfiles().isEmpty())
        assertNull(repo.activeProfile.value)
        assertNull(store.readToken(profile.id))
    }
}
