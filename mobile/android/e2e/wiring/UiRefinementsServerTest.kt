package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.HostResourcesChangedEvent
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.repository.HostResourcesStore
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.usecase.LoadHomeDashboardUseCase
import com.agentflow.mobile.domain.usecase.OrderApprovalsNarrowFirstUseCase
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.components.HostPressureKind
import com.agentflow.mobile.ui.components.HostResourcesSheet
import com.agentflow.mobile.ui.screens.BoardScreen
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.UsageScreen
import com.agentflow.mobile.ui.screens.visiblePendingConfirmCount
import com.agentflow.mobile.viewmodel.HomeViewModel
import com.agentflow.mobile.viewmodel.HostResourcesViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.time.Instant
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class UiRefinementsServerTest : WiringServerCase() {
    private fun owner() = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)

    @Test
    fun runningTurnUsesServerStartAndQueueSheetCancelsAnEarlierMessage() {
        val sessionId = createSession("대기열 여정")
        call("POST", "/api/sessions/$sessionId/messages", """{"text":"ROOM_WAIT 점검해 줘"}""")
        waitForFile("room.started")
        listOf("첫 대기 말", "둘째 대기 말").forEach {
            call("POST", "/api/sessions/$sessionId/queue", """{"input":{"text":"$it"}}""")
        }
        val device = owner()
        val storedStart = sqlite("SELECT started_at FROM turns WHERE session_id = '$sessionId' AND status = 'running';")
        val conversation = ProjectSessionViewModel(device.sessions)
        compose.setContent {
            val state by conversation.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = state,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    queueActions = conversation.queueActions,
                )
            }
        }
        compose.runOnIdle { conversation.openSession(sessionId) }
        await { conversation.state.value.queuedMessages.size == 2 }
        assertEquals(DeskMappers.parseInstantMs(storedStart), conversation.state.value.turnStartedAtEpochMs)

        val first = conversation.state.value.queuedMessages.first()
        assertEquals("첫 대기 말", first.text)
        compose.onNodeWithTag("nara-queue-open").performClick()
        compose.onNodeWithTag("nara-queue-sheet-cancel-${first.messageId}").performClick()
        await { conversation.state.value.queuedMessages.map { it.text } == listOf("둘째 대기 말") }
        val stored = runBlocking { device.sessions.loadSession(sessionId).getOrThrow() }
        assertEquals(listOf("둘째 대기 말"), stored.queuedMessages.map { it.text })
        compose.runOnIdle { conversation.closeSession() }
    }

    @Test
    fun turnCardOpensSubagentSheetFromRealServerItems() {
        val sessionId = createSession("하위 작업 여정")
        call("POST", "/api/sessions/$sessionId/messages", """{"text":"ROOM_WAIT 하위 작업 확인"}""")
        waitForFile("room.started")
        val threadId = sqlite("SELECT thread_id FROM turns WHERE session_id = '$sessionId' AND status = 'running';")
        val turnId = sqlite("SELECT id FROM turns WHERE session_id = '$sessionId' AND status = 'running';")
        val now = Instant.now().toString()
        sqlite(
            "INSERT INTO items(session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at) VALUES " +
                "('$sessionId','sub-run','$threadId','$turnId',100,'subagent','in_progress','{\"id\":\"sub-run\",\"kind\":\"subagent\",\"status\":\"in_progress\",\"childThreadId\":\"child-1\",\"description\":\"실행 중 하위 작업\"}','$now','$now')," +
                "('$sessionId','sub-done','$threadId','$turnId',101,'subagent','completed','{\"id\":\"sub-done\",\"kind\":\"subagent\",\"status\":\"completed\",\"childThreadId\":\"child-2\",\"description\":\"끝난 하위 작업\"}','$now','$now');",
        )
        val device = owner()
        val conversation = ProjectSessionViewModel(device.sessions)
        compose.setContent {
            val state by conversation.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = state,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        compose.runOnIdle { conversation.openSession(sessionId) }
        await { conversation.state.value.subagents.items.size == 2 }
        compose.onNodeWithText("하위 작업 2", substring = true).assertIsDisplayed()
        compose.onNodeWithTag("nara-card-deck-single").performClick()
        compose.onNodeWithTag("session-subagents-sheet").assertIsDisplayed()
        compose.onNode(hasText("실행 중 하위 작업") and hasAnyAncestor(hasTestTag("session-subagents-sheet"))).assertExists()
        compose.onNode(hasText("끝난 하위 작업") and hasAnyAncestor(hasTestTag("session-subagents-sheet"))).assertExists()
        compose.runOnIdle { conversation.closeSession() }
    }

    @Test
    fun usageScreenShowsRemainingResetAndMeasuredTimeFromServerWindows() {
        val now = Instant.now()
        val resetsAt = now.plusSeconds((2 * 24 + 11) * 3_600L + 300L)
        val measuredAt = now.minusSeconds(190L)
        sqlite(
            "INSERT INTO rate_limit_windows(account_id,provider,auth_generation,window_id,status,used_percent,used_percent_at,resets_at,observed_at,observation_source) " +
                "VALUES ('default:claude','claude',0,'seven_day','ok',65,'$measuredAt','$resetsAt','$now','official_cli');",
        )
        val usage = runBlocking { owner().usage.load().getOrThrow() }
        val window = usage.windows.single()
        assertEquals(35, window.remainingPercent)
        assertEquals(measuredAt.toEpochMilli(), window.measuredAtEpochMs)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                UsageScreen(state = Loadable.Loaded(usage), nowMs = now.toEpochMilli(), onRetry = {}, onBack = {})
            }
        }
        compose.onNode(hasScrollAction()).performScrollToNode(hasText("35% 남음"))
        compose.onNodeWithText("2일 11시간 뒤 초기화").assertIsDisplayed()
        compose.onNodeWithText("3분 전 확인").assertIsDisplayed()
    }

    private fun dashboard(device: Device) = HomeViewModel(
        loadHomeDashboard = LoadHomeDashboardUseCase(device.snapshots, OrderApprovalsNarrowFirstUseCase()),
        hostRepository = InMemoryHostRepository(listOf(device.host)),
        sessionExpiry = SessionExpiry(),
        onSnapshotAlerts = {},
        onClearAlerts = {},
        onSyncPush = {},
        pollIntervalMs = 600_000L,
    )

    @Test
    fun stoppedServerShowsOneHeaderLineAndReconnectRecovers() {
        val home = dashboard(owner())
        compose.setContent {
            val state by home.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                BriefingScreen(
                    home = state,
                    state = BriefingUiState(),
                    unreadCount = 0,
                    pendingConfirmCount = 0,
                    estopActive = false,
                    nowMs = System.currentTimeMillis(),
                    onEdit = {},
                    onSend = {},
                    onRetry = home::reconnect,
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenPairing = {},
                    onOpenApprovals = {},
                )
            }
        }
        await { home.state.value.snapshot != null }
        compose.onAllNodesWithTag("host-connection-line").assertCountEquals(0)

        desks.first().process.destroy()
        assertTrue(desks.first().process.waitFor(10, TimeUnit.SECONDS))
        home.refresh()
        await { home.state.value.failedLoads == 1 }
        compose.onNodeWithText("Live Desk에 다시 연결하는 중").assertIsDisplayed()
        home.refresh()
        await { home.state.value.failedLoads == 2 }
        compose.onAllNodesWithTag("host-connection-line").assertCountEquals(1)
        compose.onNodeWithText("연결이 끊겼어요").assertIsDisplayed()

        restartDesk()
        compose.onNodeWithText("다시 연결").performClick()
        await { !home.state.value.isHostOffline }
        compose.onAllNodesWithTag("host-connection-line").assertCountEquals(0)
        home.setForeground(false)
        compose.waitForIdle()
    }

    @Test
    fun boardReconnectShowsOnlyApprovalsStillPendingOnTheServer() {
        val botId = call(
            "POST",
            "/api/bots",
            """{"slug":"board-review","displayName":"검토 봇","role":"ops"}""",
        ).getValue("bot").jsonObject.text("botId")
        fun request(target: String): String {
            val runId = call("POST", "/api/bots/$botId/runs", """{"domain":"custom"}""").text("runId")
            return call(
                "POST",
                "/api/bots/$botId/approvals",
                """{"runId":"$runId","actionId":"docs.review","tool":"docs.review","target":"$target"}""",
            ).text("approvalId")
        }
        val pending = request("keep.md")
        val resolved = request("done.md")
        val home = dashboard(owner())
        var opened: String? = null
        compose.setContent {
            val state by home.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                BoardScreen(
                    state = state,
                    unreadCount = 0,
                    estopActive = false,
                    nowMs = System.currentTimeMillis(),
                    onSelectFilter = home::selectFilter,
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenCard = { opened = it.approvalId },
                    onRetry = if (state.isHostOffline) home::reconnect else home::refresh,
                    onOpenPairing = {},
                )
            }
        }
        await { home.state.value.snapshot != null }
        val cached = requireNotNull(home.state.value.snapshot)
        assertEquals(setOf(pending, resolved), cached.approvals.map { it.approvalId }.toSet())
        assertEquals(2, home.state.value.visiblePendingConfirmCount())
        compose.onNodeWithText("docs.review → keep.md").assertIsDisplayed()
        compose.onNodeWithText("docs.review → done.md").assertIsDisplayed()

        desks.first().process.destroy()
        assertTrue(desks.first().process.waitFor(10, TimeUnit.SECONDS))
        fun assertOffline() {
            assertEquals(cached.boardCards, home.state.value.snapshot?.boardCards)
            assertEquals(0, home.state.value.visiblePendingConfirmCount())
            compose.onAllNodesWithTag("host-connection-line").assertCountEquals(1)
            compose.onNodeWithText("최신 상태를 받지 못했습니다").assertDoesNotExist()
            compose.onNodeWithText("다시 시도").assertDoesNotExist()
            compose.onNodeWithText("docs.review → keep.md").assertDoesNotExist()
            compose.onNodeWithText("docs.review → done.md").assertDoesNotExist()
            compose.onNodeWithText("확인할 항목이 없습니다").assertDoesNotExist()
        }
        home.refresh()
        await { home.state.value.failedLoads == 1 }
        assertOffline()
        compose.onNodeWithText("Live Desk에 다시 연결하는 중").assertIsDisplayed()
        compose.onNodeWithText("다시 연결").assertDoesNotExist()
        home.refresh()
        await { home.state.value.failedLoads == 2 }
        assertOffline()
        compose.onNodeWithText("연결이 끊겼어요").assertIsDisplayed()
        compose.onNodeWithText("다시 연결").performClick()
        await { home.state.value.failedLoads == 3 }
        assertOffline()

        restartDesk()
        val denied = call("POST", "/api/bots/$botId/approvals/$resolved/deny", "{}")
        assertEquals("denied", denied.text("status"))
        assertOffline()
        compose.onNodeWithText("다시 연결").performClick()
        await { !home.state.value.isHostOffline && !home.state.value.isLoading }
        val feed = home.state.value.snapshot?.approvalFeedState as ApprovalFeedState.Loaded
        assertEquals(listOf(pending), feed.items.map { it.approvalId })
        assertEquals(1, home.state.value.visiblePendingConfirmCount())
        compose.onAllNodesWithTag("host-connection-line").assertCountEquals(0)
        compose.onNodeWithText("docs.review → done.md").assertDoesNotExist()
        compose.onNodeWithText("docs.review → keep.md").assertIsDisplayed().performClick()
        assertEquals(pending, opened)
        home.setForeground(false)
        compose.waitForIdle()
    }

    @Test
    fun overloadHideSurvivesANewViewModelAndEndsWhenPressureKindChanges() {
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val device = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val registry = ActiveHostRegistry().apply {
            update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs)
        }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val store = HostResourcesStore(
            InMemoryHostRepository(listOf(device.host), token),
            NetworkModule.provideApiService(NetworkModule.provideRetrofit(http, json)),
            DeskRealtimeClient(http),
            registry,
        )
        val measured = runBlocking { store.refresh().getOrThrow() }.hostResources
        assertNotNull(measured)
        var sampledAt = Instant.now().plusSeconds(3_600L)
        fun report(kind: String) = store.applyEvent(
            device.host,
            HostResourcesChangedEvent(
                hostResources = measured!!.copy(pressureKind = kind, overloaded = kind == "cpu", diskLow = false, sampledAt = sampledAt.also { sampledAt = it.plusSeconds(1L) }.toString()),
                servers = null,
                timestampEpochMs = System.currentTimeMillis(),
            ),
        )
        val prefs = DevicePrefs(RuntimeEnvironment.getApplication())
        val first = HostResourcesViewModel(store, prefs)
        val sheetController = NaraSheetController()
        compose.setContent {
            val ui by first.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = sheetController) {
                    HostResourcesSheet(
                        state = ui,
                        currentProjectId = null,
                        onDismiss = first::closeSheet,
                        onHidePressure = first::hidePressure,
                        onShowPressure = first::showPressure,
                    )
                }
            }
        }
        await { first.state.value.resources != null }
        report("cpu")
        await { first.state.value.showPressureCard() }
        compose.runOnIdle { first.openSheet() }
        compose.onNodeWithTag("host-pressure-hide-UNTIL_CALM").assertIsDisplayed().performClick()
        await { !first.state.value.showPressureCard() }

        val reopened = HostResourcesViewModel(store, DevicePrefs(RuntimeEnvironment.getApplication()))
        await { reopened.state.value.isPressureHidden }
        report("disk")
        await { reopened.state.value.activePressureKind == HostPressureKind.DISK }
        compose.runOnIdle { first.openSheet() }
        compose.onAllNodesWithTag("host-pressure-hide").assertCountEquals(0)
        report("cpu")
        await { reopened.state.value.activePressureKind == HostPressureKind.CPU && !reopened.state.value.isPressureHidden }
        assertTrue(reopened.state.value.showPressureCard())
    }
}
