package com.agentflow.mobile

import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PersonalActionState
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import com.agentflow.mobile.viewmodel.PersonalAssistantViewModel
import java.security.Security
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking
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
        await { composeRule.onAllNodesWithText("아직 프로젝트가 없어요").fetchSemanticsNodes().isNotEmpty() }
        composeRule.onNodeWithContentDescription("빠른 메뉴 열기").performClick()
        await { composeRule.onAllNodesWithText("내 봇과 그룹").fetchSemanticsNodes().isNotEmpty() }
        composeRule.onAllNodesWithText("내 봇과 그룹").onFirst().performClick()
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
}
