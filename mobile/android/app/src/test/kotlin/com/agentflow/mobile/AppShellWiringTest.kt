package com.agentflow.mobile

import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OwnerRotationEdit
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.PersonalActionState
import com.agentflow.mobile.core.model.ProviderFailoverPolicyData
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.domain.repository.AccountFailoverRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.PushQuietHours
import com.agentflow.mobile.domain.repository.PushRegistrationRepository
import com.agentflow.mobile.notification.OngoingStatusNotifier
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.push.PushRegistrar
import com.agentflow.mobile.push.PushTokenSource
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import com.agentflow.mobile.viewmodel.PersonalAssistantViewModel
import com.agentflow.mobile.viewmodel.SettingsViewModel
import java.security.Security
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class AppShellWiringTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val sockets = CopyOnWriteArrayList<WebSocket>()
    private val executeCalls = CopyOnWriteArrayList<String>()
    private val executeGate = CountDownLatch(1)

    @Volatile
    private var estop = false

    private val first = desk("첫 컴퓨터 방")
    private val second = desk("둘째 컴퓨터 방")
    private val store by lazy {
        EncryptedHostProfileStore(RuntimeEnvironment.getApplication(), KeystoreTokenCipher(), NetworkModule.provideJson())
    }
    private lateinit var scenario: ActivityScenario<MainActivity>

    private fun desk(roomName: String) = MockWebServer().apply {
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                if (request.getHeader("Upgrade").equals("websocket", ignoreCase = true)) {
                    return MockResponse().withWebSocketUpgrade(
                        object : WebSocketListener() {
                            override fun onOpen(webSocket: WebSocket, response: Response) {
                                sockets += webSocket
                            }
                        },
                    )
                }
                val path = request.path.orEmpty().substringBefore('?')
                return when {
                    path == "/api/snapshot" -> MockResponse().setBody(
                        """{"seq":1,"capabilities":{"schema":1,"items":{"personal_assist.action":{"state":"available"}}}}""",
                    )
                    path == "/api/bots/status" -> MockResponse().setBody("""{"estop":$estop}""")
                    path == "/api/bots/rooms" -> MockResponse().setBody("""{"rooms":[{"roomId":"room-1","name":"$roomName"}]}""")
                    path == "/api/personal-connections/actions" -> MockResponse().setBody("""{"actions":[${action("pending_approval")}]}""")
                    path.endsWith("/execute") -> {
                        executeCalls += path
                        executeGate.await(30, TimeUnit.SECONDS)
                        MockResponse().setBody("""{"ok":true,"state":"succeeded","actionId":"act-1","action":${action("succeeded")}}""")
                    }
                    path == "/api/personal-connections/actions/act-1" ->
                        MockResponse().setBody("""{"action":${action(currentState())}}""")
                    else -> MockResponse().setResponseCode(404).setBody("""{"error":{"code":"not_found","message":"missing"}}""")
                }
            }
        }
        start()
    }

    private fun currentState() = when {
        executeCalls.isEmpty() -> "pending_approval"
        executeGate.count == 0L -> "succeeded"
        else -> "claimed"
    }

    private fun action(state: String) =
        """{"actionId":"act-1","approvalId":"apr-1","botId":"bot-pa","connectionId":"conn-1","actionKind":"mail.send","state":"$state",
           "canonicalPayloadSha256":"sha-1","effectId":"eff-1","permissionVersion":1,"expiresAt":4000000000000,"approvedAt":1800000005000}"""

    private fun host(id: String, server: MockWebServer, active: Boolean) = HostProfile(
        id = id,
        displayName = id,
        baseUrl = server.url("/").toString().trimEnd('/'),
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
        scope = MobileScope.MOBILE_STANDARD.wire,
        isActive = active,
        pairedAtEpochMs = 1L,
    )

    private fun settingsViewModel(
        events: MutableSharedFlow<DeskRealtimeEvent>,
        accounts: suspend () -> Result<AccountFailoverSnapshot>,
    ): SettingsViewModel {
        val context = RuntimeEnvironment.getApplication()
        val profile = host("desk-resync", first, active = true)
        val devicePrefs = DevicePrefs(context)
        val hostRepo = object : HostConnectionRepository {
            override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(profile))
            override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(profile)
            override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
            override suspend fun switchActiveHost(profileId: String): HostProfile? = null
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> = error("unused")
            override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult = error("unused")
            override suspend fun activeBearerToken(): String = "tok"
            override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
            override suspend fun previewHost(baseUrl: String): HostPreview = error("unused")
        }
        return SettingsViewModel(
            devicePrefs = devicePrefs,
            hostRepository = hostRepo,
            notifier = OngoingStatusNotifier(context),
            approvalNotifier = com.agentflow.mobile.notification.ApprovalNotifier(context),
            accountFailoverRepository = object : AccountFailoverRepository {
                override suspend fun load(): Result<AccountFailoverSnapshot> = accounts()
                override suspend fun patchPolicy(
                    provider: ProviderId,
                    edit: OwnerRotationEdit,
                ): Result<ImmutableMap<ProviderId, ProviderFailoverPolicyData>> = error("unused")
            },
            deskRealtime = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = events
                override fun observePersonalEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
                override fun observeSessionEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
            },
            pushRegistrar = PushRegistrar(
                repository = object : PushRegistrationRepository {
                    override suspend fun registerFcmToken(token: String, quietHours: PushQuietHours?): Result<Boolean> = Result.success(false)
                    override suspend fun remove(): Result<Unit> = Result.success(Unit)
                },
                tokenSource = object : PushTokenSource {
                    override suspend fun currentToken(): String? = null
                },
                devicePrefs = devicePrefs,
                hostRepository = hostRepo,
                isEnabled = { false },
                currentZoneId = java.time.ZoneId::systemDefault,
            ),
        )
    }

    @Before
    fun launch() {
        SoftwareAndroidKeyStore.key.set(null)
        Security.addProvider(SoftwareAndroidKeyStore)
        runBlocking {
            store.saveProfiles(listOf(host("desk-a", first, active = true), host("desk-b", second, active = false)))
            store.saveToken("desk-a", "token-a")
            store.saveToken("desk-b", "token-b")
        }
        scenario = ActivityScenario.launch(MainActivity::class.java)
        await { sockets.isNotEmpty() }
    }

    @After
    fun close() {
        executeGate.countDown()
        scenario.close()
        sockets.forEach { it.close(1000, null) }
        runBlocking {
            store.saveProfiles(emptyList())
            store.saveToken("desk-a", null)
            store.saveToken("desk-b", null)
        }
        first.shutdown()
        second.shutdown()
        Security.removeProvider(SoftwareAndroidKeyStore.name)
    }

    private inline fun <reified T : ViewModel> shell(): T {
        lateinit var vm: T
        scenario.onActivity { vm = ViewModelProvider(it)[T::class.java] }
        return vm
    }

    private fun await(condition: () -> Boolean) = composeRule.waitUntil(30_000) {
        composeRule.waitForIdle()
        condition()
    }

    private fun readyToExecute(): PersonalAssistantViewModel {
        val vm = shell<PersonalAssistantViewModel>()
        scenario.onActivity { vm.refreshAll() }
        await { vm.state.value.run { actions.singleOrNull()?.let { canExecuteAction(it) } == true } }
        return vm
    }

    @Test
    fun switchingTheComputerLeavesARoomOfTheOldComputer() {
        await { composeRule.onAllNodesWithTag("home-drawer-button").fetchSemanticsNodes().isNotEmpty() }
        composeRule.onNodeWithTag("home-drawer-button").performClick()
        await { composeRule.onAllNodesWithText("그룹 대화").fetchSemanticsNodes().isNotEmpty() }
        composeRule.onAllNodesWithText("그룹 대화").onFirst().performClick()
        await { composeRule.onAllNodesWithText("첫 컴퓨터 방").fetchSemanticsNodes().isNotEmpty() }
        composeRule.onNodeWithText("첫 컴퓨터 방").performClick()
        await { composeRule.onAllNodes(hasSetTextAction()).fetchSemanticsNodes().isNotEmpty() }
        val connection = shell<ConnectionViewModel>()
        scenario.onActivity { connection.switchHost("desk-b") }
        await { connection.state.value.activeProfile?.id == "desk-b" }
        await { composeRule.onAllNodesWithText("둘째 컴퓨터 방").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, composeRule.onAllNodes(hasSetTextAction()).fetchSemanticsNodes().size)
    }

    @Test
    fun aGlobalStopFromTheServerReachesTheExecuteButtonWithoutARefresh() {
        val vm = readyToExecute()
        val event = """{"type":"events","events":[{"seq":2,"type":"bots.estop.updated","ts":1,"payload":{"estop":true}}]}"""
        estop = true
        sockets.forEach { it.send(event) }
        await { vm.state.value.estopActive }
        assertTrue(vm.state.value.run { !canExecuteAction(actions.single()) })
    }

    @Test
    fun aThemeChangeKeepsTheRunningExecutionAndItsResult() {
        val vm = readyToExecute()
        scenario.onActivity { vm.executeAction(vm.state.value.actions.single()) }
        await { executeCalls.size == 1 }
        scenario.recreate()
        composeRule.waitForIdle()
        assertEquals(setOf("act-1"), vm.state.value.busyActionIds)
        executeGate.countDown()
        await { vm.state.value.busyActionIds.isEmpty() }
        assertEquals(PersonalActionState.SUCCEEDED, vm.state.value.actions.single().effectiveState)
        assertEquals("외부 작업을 실행했습니다.", vm.state.value.actionFeedback["act-1"]?.message)
        assertEquals(1, executeCalls.size)
    }

    @Test
    fun leavingTheAppStillReleasesTheRunningExecution() {
        val vm = readyToExecute()
        scenario.onActivity { vm.executeAction(vm.state.value.actions.single()) }
        await { executeCalls.size == 1 }
        scenario.moveToState(Lifecycle.State.CREATED)
        assertEquals(emptySet<String>(), vm.state.value.busyActionIds)
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun aFailedOrRefusedSettingsReadStopsAllowingPhoneAccountManagement() = runTest {
        Dispatchers.setMain(UnconfinedTestDispatcher(testScheduler))
        try {
            var answer = Result.success(AccountFailoverSnapshot(allowAccountManagement = true))
            var gate: CompletableDeferred<Unit>? = null
            val vm = settingsViewModel(MutableSharedFlow()) {
                gate?.await()
                answer
            }
            vm.loadAccountFailover()
            advanceUntilIdle()
            assertEquals(true, vm.accountFailover.value.allowAccountManagement)

            answer = Result.failure(IllegalStateException("offline"))
            vm.loadAccountFailover()
            advanceUntilIdle()
            assertEquals(false, vm.accountFailover.value.allowAccountManagement)

            answer = Result.success(AccountFailoverSnapshot(allowAccountManagement = true))
            vm.loadAccountFailover()
            advanceUntilIdle()
            assertEquals(true, vm.accountFailover.value.allowAccountManagement)

            gate = CompletableDeferred()
            vm.revokeAccountManagement()
            assertEquals(false, vm.accountFailover.value.allowAccountManagement)
        } finally {
            Dispatchers.resetMain()
        }
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun settingsViewModelCoalescesReconnectResyncAndEstopChangesOnlyWhileConnected() = runTest {
        val testDispatcher = UnconfinedTestDispatcher(testScheduler)
        Dispatchers.setMain(testDispatcher)
        try {
            val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
            val vm = settingsViewModel(events) { Result.success(AccountFailoverSnapshot()) }
            vm.syncRealtime(true)
            advanceUntilIdle()
            assertEquals(1, events.subscriptionCount.value)

            events.tryEmit(DeskRealtimeEvent.Reconnected("resync_required", 1L))
            events.tryEmit(DeskRealtimeEvent.Reconnected("ws_reconnected", 2L))
            events.tryEmit(DeskRealtimeEvent.EstopChanged(true, 3L))
            advanceUntilIdle()

            var resyncCount = 0
            var roomChangesCount = 0
            val estopSeen = mutableListOf<Boolean>()
            val resyncJob = backgroundScope.launch(testDispatcher) { vm.reconnectResyncs.collect { resyncCount += 1 } }
            val roomJob = backgroundScope.launch(testDispatcher) { vm.roomChanges.collect { roomChangesCount += 1 } }
            val estopJob = backgroundScope.launch(testDispatcher) { vm.estopChanges.collect { estopSeen.add(it) } }
            advanceUntilIdle()
            assertEquals(1, resyncCount)
            assertEquals(0, roomChangesCount)
            assertEquals(listOf(true), estopSeen)

            vm.syncRealtime(false)
            advanceUntilIdle()
            assertEquals(0, events.subscriptionCount.value)
            events.tryEmit(DeskRealtimeEvent.Reconnected("ws_reconnected", 4L))
            events.tryEmit(DeskRealtimeEvent.EstopChanged(false, 5L))
            advanceUntilIdle()
            assertEquals(1, resyncCount)
            assertEquals(0, roomChangesCount)
            assertEquals(listOf(true), estopSeen)

            resyncJob.cancel()
            roomJob.cancel()
            estopJob.cancel()
        } finally {
            Dispatchers.resetMain()
        }
    }
}
