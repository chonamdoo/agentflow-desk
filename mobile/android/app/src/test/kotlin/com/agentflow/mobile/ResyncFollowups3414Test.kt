package com.agentflow.mobile

import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProviderFailoverPolicyData
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.repository.AccountFailoverRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.notification.OngoingStatusNotifier
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.viewmodel.SettingsViewModel
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ResyncFollowups3414Test {
    private val testDispatcher = UnconfinedTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private val host = HostProfile(
        id = "h-3414",
        displayName = "Desk",
        baseUrl = "https://desk.example.ts.net",
        scope = "mobile:owner",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 1_000L,
    )

    @Test
    fun settingsViewModelEmitsReconnectResyncAndEstopChangesOnlyWhileConnected() = runTest(testDispatcher) {
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        val context = RuntimeEnvironment.getApplication()
        val vm = SettingsViewModel(
            devicePrefs = DevicePrefs(context),
            hostRepository = object : HostConnectionRepository {
                override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(host))
                override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(host)
                override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
                override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
                override suspend fun switchActiveHost(profileId: String): HostProfile? = null
                override suspend fun removeProfile(profileId: String) = Unit
                override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> = error("unused")
                override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult = error("unused")
                override suspend fun activeBearerToken(): String = "tok"
                override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
                override suspend fun previewHost(baseUrl: String): HostPreview = error("unused")
            },
            notifier = OngoingStatusNotifier(context),
            accountFailoverRepository = object : AccountFailoverRepository {
                override suspend fun load(): Result<AccountFailoverSnapshot> = Result.success(AccountFailoverSnapshot())
                override suspend fun patchPolicy(
                    provider: ProviderId,
                    autoSwitchOnLimit: Boolean?,
                    backupAccountIds: List<String>?,
                ): Result<ImmutableMap<ProviderId, ProviderFailoverPolicyData>> = error("unused")
            },
            deskRealtime = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = events
                override fun observePersonalEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
                override fun observeSessionEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
            },
        )
        var resyncCount = 0
        val estopSeen = mutableListOf<Boolean>()
        val resyncJob = backgroundScope.launch { vm.reconnectResyncs.collect { resyncCount += 1 } }
        val estopJob = backgroundScope.launch { vm.estopChanges.collect { estopSeen.add(it) } }

        vm.syncRealtime(true)
        advanceUntilIdle()
        assertEquals(1, events.subscriptionCount.value)
        events.tryEmit(DeskRealtimeEvent.Reconnected("resync_required", 1L))
        events.tryEmit(DeskRealtimeEvent.EstopChanged(true, 2L))
        events.tryEmit(DeskRealtimeEvent.Reconnected("ws_reconnected", 3L))
        advanceUntilIdle()
        assertEquals(2, resyncCount)
        assertEquals(listOf(true), estopSeen)

        vm.syncRealtime(false)
        advanceUntilIdle()
        assertEquals(0, events.subscriptionCount.value)
        events.tryEmit(DeskRealtimeEvent.Reconnected("ws_reconnected", 4L))
        events.tryEmit(DeskRealtimeEvent.EstopChanged(false, 5L))
        advanceUntilIdle()
        assertEquals(2, resyncCount)
        assertEquals(listOf(true), estopSeen)

        resyncJob.cancel()
        estopJob.cancel()
    }
}
