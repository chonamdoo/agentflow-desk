package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.UnauthenticatedAgentFlowApiService
import com.agentflow.mobile.core.network.dto.EnvironmentInfoDto
import com.agentflow.mobile.core.network.dto.HealthResponseDto
import com.agentflow.mobile.core.network.dto.PairExchangeResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.storage.HostProfileStore
import com.agentflow.mobile.core.network.vpn.VpnTransportMonitor
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import okhttp3.RequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

@OptIn(ExperimentalCoroutinesApi::class)
class HostRemovalInterruptedTest {

    private class AppStopped : RuntimeException()

    private class StoppingStore : HostProfileStore {
        val savedProfiles = MutableStateFlow<List<HostProfile>>(emptyList())
        val savedTokens = mutableMapOf<String, String>()
        var writesLeft = Int.MAX_VALUE
        var afterToken: suspend () -> Unit = {}

        override val profilesFlow: Flow<List<HostProfile>> = savedProfiles

        override suspend fun readProfiles(): List<HostProfile> = savedProfiles.value

        override suspend fun saveProfiles(profiles: List<HostProfile>) {
            write { savedProfiles.value = profiles }
        }

        override suspend fun saveToken(profileId: String, token: String?) {
            write { if (token == null) savedTokens.remove(profileId) else savedTokens[profileId] = token }
            afterToken()
        }

        override suspend fun readToken(profileId: String): String? = savedTokens[profileId]

        override suspend fun forgetUnlistedTokens() {
            savedTokens.keys.retainAll(savedProfiles.value.map { it.id }.toSet())
        }

        private fun write(change: () -> Unit) {
            if (writesLeft == 0) throw AppStopped()
            writesLeft--
            change()
        }
    }

    private object NoVpn : VpnTransportMonitor {
        override val state: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override fun refresh() = Unit
    }

    private object NoNetwork : UnauthenticatedAgentFlowApiService {
        override suspend fun probeHealth(fullUrl: String): Response<HealthResponseDto> = error("not used")
        override suspend fun getEnvironmentInfo(fullUrl: String): Response<EnvironmentInfoDto> = error("not used")
        override suspend fun exchangePairingCode(
            fullUrl: String,
            request: RequestBody,
        ): Response<PairExchangeResponseDto> = error("not used")
    }

    private object NoBiometricKeys : BiometricKeyProvider {
        override fun publicKeyBase64(): String? = null
    }

    private fun host(id: String) = HostProfile(
        id = id,
        displayName = id,
        baseUrl = "https://$id.example.test",
        tailscaleHost = "https://$id.example.test",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
    )

    private fun TestScope.repository(
        store: HostProfileStore,
        dispatcher: TestDispatcher = UnconfinedTestDispatcher(testScheduler),
    ) = HostConnectionRepositoryImpl(
        store = store,
        activeHostRegistry = ActiveHostRegistry(),
        unauthenticatedApiService = NoNetwork,
        vpnMonitor = NoVpn,
        apiService = StubApiService(),
        biometricKeys = NoBiometricKeys,
        scope = TestScope(dispatcher),
        clockMs = { 1_000L },
    )

    @Test
    fun aTokenNeverOutlivesItsComputerWhereverTheAppStops() = runTest {
        for (writes in 0..2) {
            val store = StoppingStore()
            val repository = repository(store)
            repository.saveAndActivateProfile(host("kept"), "token-kept")
            repository.saveAndActivateProfile(host("removed"), "token-removed")

            store.writesLeft = writes
            val stopped = runCatching { repository.removeProfile("removed") }.exceptionOrNull()

            assertEquals(writes < 2, stopped is AppStopped)
            val listed = store.savedProfiles.value.map { it.id }.toSet()
            assertTrue("쓰기 ${writes}번 뒤 남은 토큰 ${store.savedTokens.keys}, 목록 $listed", listed.containsAll(store.savedTokens.keys))
            assertEquals("token-kept", store.savedTokens["kept"])
        }
    }

    @Test
    fun removingAgainAfterAnInterruptedRemovalFinishesIt() = runTest {
        val store = StoppingStore()
        val repository = repository(store)
        repository.saveAndActivateProfile(host("kept"), "token-kept")
        repository.saveAndActivateProfile(host("removed"), "token-removed")
        store.writesLeft = 1
        runCatching { repository.removeProfile("removed") }

        store.writesLeft = Int.MAX_VALUE
        repository(store).removeProfile("removed")

        assertEquals(listOf("kept"), store.savedProfiles.value.map { it.id })
        assertEquals(mapOf("kept" to "token-kept"), store.savedTokens.toMap())
    }

    @Test
    fun openingTheAppForgetsATokenLeftByAnOlderVersion() = runTest {
        val store = StoppingStore()
        store.savedProfiles.value = listOf(host("kept"))
        store.savedTokens += mapOf("kept" to "token-kept", "removed" to "token-removed")

        val repository = repository(store)

        assertEquals(mapOf("kept" to "token-kept"), store.savedTokens.toMap())
        assertEquals("token-kept", repository.activeBearerToken())
    }

    @Test
    fun aComputerAddedWhileTheAppOpensKeepsItsToken() = runTest {
        val store = StoppingStore()
        val tokenIsSaved = CompletableDeferred<Unit>()
        store.afterToken = { tokenIsSaved.await() }
        val repository = repository(store, StandardTestDispatcher(testScheduler))

        val adding = launch(UnconfinedTestDispatcher(testScheduler)) {
            repository.saveAndActivateProfile(host("added"), "token-added")
        }
        assertEquals(setOf("added"), store.savedTokens.keys.toSet())
        assertTrue(store.savedProfiles.value.isEmpty())
        runCurrent()
        tokenIsSaved.complete(Unit)
        adding.join()
        runCurrent()

        assertEquals(listOf("added"), store.savedProfiles.value.map { it.id })
        assertEquals("token-added", repository.activeBearerToken())
    }

    @Test
    fun aComputerAddedWhileAnotherIsRemovedStaysListedWithItsToken() = runTest {
        val store = StoppingStore()
        val repository = repository(store)
        repository.saveAndActivateProfile(host("kept"), "token-kept")
        repository.saveAndActivateProfile(host("removed"), "token-removed")
        val tokenIsSaved = CompletableDeferred<Unit>()
        store.afterToken = { tokenIsSaved.await() }

        val both = listOf(
            launch(UnconfinedTestDispatcher(testScheduler)) { repository.saveAndActivateProfile(host("added"), "token-added") },
            launch(UnconfinedTestDispatcher(testScheduler)) { repository.removeProfile("removed") },
        )
        tokenIsSaved.complete(Unit)
        both.joinAll()

        assertEquals(listOf("added", "kept"), store.savedProfiles.value.map { it.id })
        assertEquals(mapOf("added" to "token-added", "kept" to "token-kept"), store.savedTokens.toMap())
        assertEquals("token-added", repository.activeBearerToken())
    }
}
