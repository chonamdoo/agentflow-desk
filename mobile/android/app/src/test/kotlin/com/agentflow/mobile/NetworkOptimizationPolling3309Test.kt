package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.LiveSurfaceTarget
import com.agentflow.mobile.core.model.LiveSurfaceTicket
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.DeskSnapshotRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.LiveSurfaceEventListener
import com.agentflow.mobile.domain.repository.LiveSurfaceRepository
import com.agentflow.mobile.domain.repository.LiveSurfaceStreamSession
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.usecase.LoadHomeDashboardUseCase
import com.agentflow.mobile.domain.usecase.OrderApprovalsNarrowFirstUseCase
import com.agentflow.mobile.viewmodel.HomeViewModel
import com.agentflow.mobile.viewmodel.LiveSurfaceViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.IOException
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class NetworkOptimizationPolling3309Test {
    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun sampleHost() = HostProfile(
        id = "h1",
        displayName = "desk.tail9f.ts.net",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 1_000L,
    )

    private fun emptySnapshot() = DeskSnapshot(
        serverVersion = "0.1.0",
        generatedAt = "2026-12-28T00:00:00Z",
        estop = EstopState(active = false),
        bots = emptyList(),
        approvals = emptyList(),
        rooms = emptyList(),
        boardCards = emptyList(),
        notifications = emptyList(),
        evidence = emptyList(),
        orchestratorSessionId = null,
    )

    private class FakeHostRepo(initial: HostProfile) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOf(initial))
        override val activeProfile = MutableStateFlow<HostProfile?>(initial)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(activeProfile.value!!)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "tok"
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String): HostPreview = HostPreview()
    }

    private object UnusedLiveSurfaceRepository : LiveSurfaceRepository {
        override suspend fun listSurfaces(sessionId: String): Result<List<LiveSurfaceSummary>> = Result.success(emptyList())
        override suspend fun listAndroidTargets(): Result<List<LiveSurfaceTarget>> = Result.success(emptyList())
        override suspend fun createSurface(sessionId: String, kind: LiveSurfaceKind, targetId: String?) =
            Result.failure<LiveSurfaceSummary>(UnsupportedOperationException())
        override suspend fun deleteSurface(surfaceId: String): Result<Unit> = Result.success(Unit)
        override suspend fun issueTicket(surfaceId: String) =
            Result.failure<LiveSurfaceTicket>(UnsupportedOperationException())
        override fun openStream(ticket: LiveSurfaceTicket, listener: LiveSurfaceEventListener) =
            Result.failure<LiveSurfaceStreamSession>(UnsupportedOperationException())
    }

    @Test
    fun homeViewModelSyncsOnHandshakeRelaxesToSafetyPollRetriesOnFailureAndDebouncesEvents() = runTest(testDispatcher) {
        val disconnectedFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        var disconnectedFetches = 0
        val disconnectedVm = HomeViewModel(
            loadHomeDashboard = LoadHomeDashboardUseCase(
                object : DeskSnapshotRepository {
                    override suspend fun fetchSnapshot(): Result<DeskSnapshot> {
                        disconnectedFetches += 1
                        return Result.success(emptySnapshot())
                    }
                },
                OrderApprovalsNarrowFirstUseCase(),
            ),
            hostRepository = FakeHostRepo(sampleHost()),
            sessionExpiry = SessionExpiry(),
            onSnapshotAlerts = {},
            onClearAlerts = {},
            onSyncPush = {},
            pollIntervalMs = HomeViewModel.POLL_INTERVAL_MS,
            realtimeRepository = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = disconnectedFlow
            },
        )
        try {
            runCurrent()
            assertEquals(1, disconnectedFetches)
            advanceTimeBy(60_000L)
            runCurrent()
            assertEquals(5, disconnectedFetches)
        } finally {
            disconnectedVm.setForeground(false)
            runCurrent()
        }

        val wsFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        var wsFetches = 0
        var shouldFail = false
        val wsVm = HomeViewModel(
            loadHomeDashboard = LoadHomeDashboardUseCase(
                object : DeskSnapshotRepository {
                    override suspend fun fetchSnapshot(): Result<DeskSnapshot> {
                        wsFetches += 1
                        return if (shouldFail) Result.failure(IOException("transient")) else Result.success(emptySnapshot())
                    }
                },
                OrderApprovalsNarrowFirstUseCase(),
            ),
            hostRepository = FakeHostRepo(sampleHost()),
            sessionExpiry = SessionExpiry(),
            onSnapshotAlerts = {},
            onClearAlerts = {},
            onSyncPush = {},
            pollIntervalMs = HomeViewModel.POLL_INTERVAL_MS,
            safetyPollIntervalMs = HomeViewModel.SAFETY_POLL_INTERVAL_MS,
            realtimeRepository = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = wsFlow
            },
        )
        try {
            runCurrent()
            assertEquals(1, wsFetches)

            wsFlow.tryEmit(DeskRealtimeEvent.Reconnected(reason = "ws_connected", timestampEpochMs = 1_000L))
            runCurrent()
            assertEquals(2, wsFetches)

            advanceTimeBy(60_000L)
            runCurrent()
            assertEquals(2, wsFetches)

            advanceTimeBy(60_000L)
            runCurrent()
            assertEquals(3, wsFetches)

            wsFlow.tryEmit(DeskRealtimeEvent.BotUpdated("b1", "bot.updated", 121_000L))
            wsFlow.tryEmit(DeskRealtimeEvent.WorkspaceDomainUpdated("project.created", "p1", null, 121_050L))
            advanceTimeBy(HomeViewModel.EVENT_REFRESH_DEBOUNCE_MS)
            runCurrent()
            assertEquals(4, wsFetches)

            wsFlow.tryEmit(DeskRealtimeEvent.Disconnected(reason = "ws_closed", timestampEpochMs = 122_000L))
            runCurrent()
            assertEquals(5, wsFetches)

            advanceTimeBy(15_000L)
            runCurrent()
            assertEquals(6, wsFetches)

            shouldFail = true
            wsFlow.tryEmit(DeskRealtimeEvent.Reconnected(reason = "ws_reconnected", timestampEpochMs = 138_000L))
            runCurrent()
            assertEquals(7, wsFetches)

            shouldFail = false
            advanceTimeBy(15_000L)
            runCurrent()
            assertEquals(8, wsFetches)

            advanceTimeBy(60_000L)
            runCurrent()
            assertEquals(8, wsFetches)
        } finally {
            wsVm.setForeground(false)
            runCurrent()
        }
    }

    @Test
    fun projectSessionViewModelSyncsReadOnlyRetriesFailuresAndHandlesNewEvents() = runTest(testDispatcher) {
        val disconnectedFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        var disconnectedLoads = 0
        var sessionStatus = "idle"
        var failLoads = false
        val repoFactory = { counter: () -> Unit ->
            object : TestProjectSessionRepository {
                override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                    counter()
                    if (failLoads) return Result.failure(IOException("transient"))
                    return Result.success(
                        ProjectSessionDetail(
                            session = ProjectSessionSummary(
                                sessionId = sessionId,
                                projectId = "p1",
                                title = "idle",
                                status = sessionStatus,
                            ),
                            messages = persistentListOf(
                                ProjectSessionMessage("m1", BotChatRole.ASSISTANT, "ready"),
                            ),
                        ),
                    )
                }

                override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?) =
                    Result.success("running")
            }
        }

        val disconnectedVm = ProjectSessionViewModel(
            repository = repoFactory { disconnectedLoads += 1 },
            realtimeRepository = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = disconnectedFlow
            },
        )
        try {
            disconnectedVm.openSession("s1", projectName = "proj")
            runCurrent()
            assertEquals(1, disconnectedLoads)
            advanceTimeBy(60_000L)
            runCurrent()
            assertEquals(13, disconnectedLoads)
        } finally {
            disconnectedVm.closeSession("s1")
            runCurrent()
        }

        val wsFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        var wsLoads = 0
        val wsVm = ProjectSessionViewModel(
            repository = repoFactory { wsLoads += 1 },
            realtimeRepository = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = wsFlow
            },
        )
        try {
            wsVm.openSession("s1", projectName = "proj")
            runCurrent()
            assertEquals(1, wsLoads)

            wsFlow.tryEmit(
                DeskRealtimeEvent.Reconnected(
                    reason = "ws_connected",
                    timestampEpochMs = 1_000L,
                    hasConnectionId = false,
                ),
            )
            runCurrent()
            assertEquals(2, wsLoads)

            advanceTimeBy(60_000L)
            runCurrent()
            assertEquals(2, wsLoads)

            wsFlow.tryEmit(DeskRealtimeEvent.SessionLifecycleChanged("s1", "p1", "session.queue.updated", null, 61_000L))
            runCurrent()
            assertEquals(3, wsLoads)

            wsFlow.tryEmit(DeskRealtimeEvent.WorkspaceDomainUpdated("git.updated", "p1", "s1", 62_000L))
            runCurrent()
            assertEquals(4, wsLoads)

            failLoads = true
            wsFlow.tryEmit(DeskRealtimeEvent.SessionLifecycleChanged("s1", "p1", "checkpoint.created", null, 63_000L))
            runCurrent()
            assertEquals(5, wsLoads)

            failLoads = false
            advanceTimeBy(5_000L)
            runCurrent()
            assertEquals(6, wsLoads)

            advanceTimeBy(60_000L)
            runCurrent()
            assertEquals(6, wsLoads)

            wsFlow.tryEmit(DeskRealtimeEvent.Disconnected(reason = "ws_closed", timestampEpochMs = 130_000L))
            runCurrent()
            advanceTimeBy(5_000L)
            runCurrent()
            assertEquals(7, wsLoads)

            wsFlow.tryEmit(DeskRealtimeEvent.Reconnected(reason = "ws_reconnected", timestampEpochMs = 136_000L))
            runCurrent()
            assertEquals(8, wsLoads)

            sessionStatus = "running"
            wsFlow.tryEmit(
                DeskRealtimeEvent.SessionLifecycleChanged("s1", "p1", "agent.turn.started", "running", 137_000L),
            )
            runCurrent()
            assertEquals(9, wsLoads)

            advanceTimeBy(2_000L)
            runCurrent()
            assertEquals(10, wsLoads)
        } finally {
            wsVm.closeSession("s1")
            runCurrent()
        }
    }

    @Test
    fun liveSurfaceViewModelAppliesBoundedJitterToReconnectBackoff() {
        val minVm = LiveSurfaceViewModel(UnusedLiveSurfaceRepository, jitterRandom = { 0.0 })
        val midVm = LiveSurfaceViewModel(UnusedLiveSurfaceRepository, jitterRandom = { 0.5 })
        val maxVm = LiveSurfaceViewModel(UnusedLiveSurfaceRepository, jitterRandom = { 1.0 })

        assertEquals(800L, minVm.computeReconnectDelayMs(0))
        assertEquals(1_000L, midVm.computeReconnectDelayMs(0))
        assertEquals(1_200L, maxVm.computeReconnectDelayMs(0))

        assertEquals(1_600L, minVm.computeReconnectDelayMs(1))
        assertEquals(2_000L, midVm.computeReconnectDelayMs(1))
        assertEquals(2_400L, maxVm.computeReconnectDelayMs(1))

        assertEquals(12_000L, minVm.computeReconnectDelayMs(5))
        assertEquals(15_000L, midVm.computeReconnectDelayMs(5))
        assertEquals(15_000L, maxVm.computeReconnectDelayMs(5))
    }
}
