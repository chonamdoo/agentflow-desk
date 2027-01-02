package com.agentflow.mobile.e2e

import android.net.Uri
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalCursorBlinkEnabled
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.designsystem.components.WorkingCopy
import com.agentflow.mobile.core.designsystem.components.nara.TurnJumpRailDefaults
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.DeviceCalendarOption
import com.agentflow.mobile.core.model.DevicePermissionStatus
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationEntryRoute
import com.agentflow.mobile.core.model.NotificationEntryRouteResolver
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.PersonalActionState
import com.agentflow.mobile.core.model.PersonalActionSummaryModel
import com.agentflow.mobile.core.model.PersonalContactField
import com.agentflow.mobile.core.model.PersonalWebHandoffState
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.SessionOverviewFormatter
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.SessionScheduleActionRequestDto
import com.agentflow.mobile.core.network.dto.SessionScheduleConfirmDraftRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.core.network.vpn.AndroidVpnTransportMonitor
import com.agentflow.mobile.data.mapper.SessionOverviewMapper
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.HostConnectionRepositoryImpl
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.NotificationReadStore
import com.agentflow.mobile.domain.repository.PersonalAssistResult
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.usecase.ConnectRemoteHostUseCase
import com.agentflow.mobile.personal.CalendarBusyReadResult
import com.agentflow.mobile.personal.DeviceCalendarBusyProvider
import com.agentflow.mobile.personal.DeviceSelectedContactReader
import com.agentflow.mobile.personal.SelectedContactReadResult
import com.agentflow.mobile.ui.screens.NotificationsScreen
import com.agentflow.mobile.ui.screens.PersonalAssistantScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.RegisteredHostsCard
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import com.agentflow.mobile.viewmodel.NotificationsViewModel
import com.agentflow.mobile.viewmodel.PersonalAssistantViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import com.agentflow.mobile.viewmodel.SessionParityViewModel
import java.io.File
import java.security.Security
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class AndroidWiringServerTest : WiringServerCase() {
    private fun seedPersonalConnection() = sqlite(
        """
            INSERT INTO personal_assist_install_owner(singleton, account_id) VALUES (1, 'owner-2559') ON CONFLICT(singleton) DO NOTHING;
            INSERT INTO personal_connections(id, owner, binding, connector, account, status)
              SELECT 'pc-2559', account_id, binding_id, 'slack-2559', 'team-2559', 'active' FROM personal_assist_install_owner;
            INSERT INTO personal_connection_display(connection_id) VALUES ('pc-2559');
            INSERT INTO bot_conversations(conversation_id, bot_id, title, created_at, updated_at) VALUES ('conv-2559', 'bot-a', '개인 대화', 1, 1);
        """.trimIndent(),
    )

    @Test
    fun aRealSessionQuestionIsRefusedForReadonlyThenAnsweredOnceFromTheScreen() {
        val sessionId = createSession("배포")
        call("POST", "/api/sessions/$sessionId/messages", """{"text":"배포해 줘"}""")
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        fun load(): ProjectSessionDetail = runBlocking { owner.sessions.loadSession(sessionId).getOrThrow() }

        var detail by mutableStateOf(load())
        await {
            detail = load()
            detail.messages.any { it.userQuestion != null }
        }
        assertTrue(detail.messages.single { it.userQuestion != null }.userQuestion!!.isPending)

        val refusedVm = SessionParityViewModel(staleReadonly.parity).apply { bind(staleReadonly.host, sessionId) }
        val ownerVm = SessionParityViewModel(owner.parity).apply { bind(owner.host, sessionId) }
        var vm by mutableStateOf(refusedVm)
        compose.setContent {
            val parity by vm.state.collectAsState()
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(sessionId = sessionId, session = detail.session, messages = detail.messages),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    isOffline = false,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    parityState = parity,
                    onAnswerQuestion = { requestId, values -> vm.answerQuestion(requestId, values) {} },
                )
            }
        }
        compose.onNodeWithTag("session-question-option-req-1-q0_o1").performScrollTo().performClick()
        compose.onNodeWithTag("session-question-submit-req-1").performScrollTo().performClick()
        await { refusedVm.state.value.questionErrors["req-1"] != null }
        val refusal = refusedVm.state.value.questionErrors.getValue("req-1")
        compose.onNodeWithText(refusal, substring = true).performScrollTo().assertIsDisplayed()
        assertTrue(load().messages.single { it.userQuestion != null }.userQuestion!!.isPending)
        assertTrue(!File(root, "replies.log").exists())

        compose.runOnIdle { vm = ownerVm }
        compose.onNodeWithTag("session-question-submit-req-1").performScrollTo().performClick()
        await { "req-1" in ownerVm.state.value.answeredRequestIds }
        waitForFile("replies.log")
        val delivered = File(root, "replies.log").readLines().single()
        assertTrue(delivered, "\"어디에 배포할까요?\":\"운영\"" in delivered)

        await {
            detail = load()
            detail.messages.single { it.userQuestion != null }.userQuestion!!.isPending.not()
        }
        compose.waitForIdle()
        compose.onAllNodesWithTag("session-question-submit-req-1").assertCountEquals(0)
        compose.onNode(hasText("운영", substring = true)).performScrollTo().assertIsDisplayed()
    }

    @Test
    fun onlyTheRespondingBotOfARealRoomCanBeStoppedFromTheScreen() {
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"claude","account":"default","model":"claude-test-model"}]}}""",
        )
        listOf("bot-a" to "점검 봇", "bot-b" to "정리 봇").forEach { (id, name) ->
            call(
                "POST",
                "/api/bots",
                """{"botId":"$id","slug":"$id","displayName":"$name","role":"reviewer","agentHarness":"claude","model":"claude-test-model"}""",
            )
        }
        call("POST", "/api/bots/rooms", """{"roomId":"room-1","name":"점검 방","mode":"standup","memberBotIds":["bot-a","bot-b"]}""")
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        val vm = RoomThreadViewModel(owner.rooms)
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                RoomThreadScreen(
                    state = state,
                    installedBots = persistentListOf(),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = System.currentTimeMillis(),
                    onEditInput = {},
                    onInsertMention = {},
                    onSendMessage = {},
                    onRetryDelivery = {},
                    onDiscardDelivery = {},
                    onUpdateRoom = { _, _, _ -> },
                    onStopRoom = { vm.stopRoom() },
                    onStopBot = { vm.stopRoom(botId = it) },
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        compose.runOnIdle { vm.openRoom("room-1") }
        await { vm.state.value.room != null }
        call("POST", "/api/bots/rooms/room-1/messages", """{"content":"ROOM_WAIT 점검해 줘"}""")
        waitForFile("room.started")
        await { vm.state.value.activeProgress?.botId == "bot-a" }

        val readonlyRefusal = runBlocking { staleReadonly.rooms.stopRoom("room-1", null, "bot-a") }
        val wrongBotRefusal = runBlocking { owner.rooms.stopRoom("room-1", null, "bot-b") }
        assertTrue(readonlyRefusal.isFailure)
        assertEquals("현재 응답 중인 봇이 아니어서 멈출 수 없습니다.", wrongBotRefusal.exceptionOrNull()?.message)
        assertTrue(!runBlocking { owner.rooms.getRoom("room-1").getOrThrow() }.isHalted)

        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(WorkingCopy.ACTION_STOP))
        compose.onNodeWithText(WorkingCopy.ACTION_STOP).performClick()
        compose.onNodeWithText("이 봇 멈추기").performClick()
        await { vm.state.value.room?.isHalted == true }
        assertTrue(runBlocking { owner.rooms.getRoom("room-1").getOrThrow() }.isHalted)
        compose.waitForIdle()
        compose.onAllNodesWithText("이 봇 멈추기").assertCountEquals(0)
    }

    @Test
    fun aRealServerWithoutThePersonalActionSwitchRefusesTheResultCheck() {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val refused = runBlocking { owner.personal.reconcilePersonalAction("pa-missing") }
        assertEquals("personal_assist.action", (refused as PersonalAssistResult.CapabilityUnavailable).capability)
    }

    @Test
    fun aRealPersonalActionRunsOnceFromTheScreenAndItsUnknownResultCanBeChecked() {
        call(
            "POST",
            "/api/bots",
            """{"botId":"bot-a","slug":"bot-a","displayName":"비서 봇","role":"ops","agentHarness":"claude","model":"claude-test-model"}""",
        )
        call(
            "POST",
            "/api/connectors",
            """{"id":"slack-2559","kind":"slack","label":"팀 메신저","transportMode":"webhook","state":"connected","config":{"apiBaseUrl":"https://connector.invalid/api"},"secrets":{"botToken":"synthetic-2559"}}""",
        )
        seedPersonalConnection()
        val scope = """"connectionId":"pc-2559","botId":"bot-a","conversationId":"conv-2559","actionKind":"channel.send""""
        call("PUT", "/api/personal-connections/action-permission", """{$scope,"allow":true}""")
        val actionId = call(
            "POST",
            "/api/personal-connections/actions/propose",
            """{$scope,"deviceScope":"owner_devices","payload":{"channelId":"C_OPS","text":"점검을 마쳤습니다"}}""",
        ).getValue("action").jsonObject.text("actionId")
        call("POST", "/api/personal-connections/actions/$actionId/request-approval", "{}")

        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        val vm = PersonalAssistantViewModel(owner.personal, NoCalendar, NoContacts)
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                PersonalAssistantScreen(
                    state = state,
                    onRefresh = vm::refreshAll,
                    onCalendarPermissionResult = {},
                    onToggleCalendar = {},
                    onPrepareCalendarPreview = {},
                    onPrepareContactPreview = { _, _ -> },
                    onConfirmShareConsent = {},
                    onCancelConsentPreview = {},
                    onDenyDeviceQuery = {},
                    onRequestBiometricForAction = {},
                    onRejectAction = {},
                    onExecuteAction = vm::executeAction,
                    onReconcileAction = vm::reconcileAction,
                    onWebHandoffSessionInputChange = {},
                    onRefreshWebHandoffStatus = {},
                    onBack = {},
                )
            }
        }
        fun stored(): PersonalActionSummaryModel =
            (runBlocking { owner.personal.getPersonalAction(actionId) } as PersonalAssistResult.Success).value
        fun tap(tag: String) {
            compose.onNodeWithTag("personal_assistant_screen").performScrollToNode(hasTestTag(tag))
            compose.onNodeWithTag(tag).performClick()
        }

        compose.runOnIdle { vm.refreshAll() }
        await { vm.state.value.actions.any { it.actionId == actionId } }
        compose.waitForIdle()
        assertTrue(vm.state.value.capabilities.verified)
        assertFalse(vm.state.value.capabilities.webHandoff)
        compose.onAllNodesWithTag("personal_web_handoff_card").assertCountEquals(0)
        compose.onAllNodesWithText("웹 로그인 인계 상태").assertCountEquals(0)
        compose.onAllNodesWithText("소유자 컴퓨터 화면에서 계속").assertCountEquals(0)
        compose.runOnIdle { vm.refreshWebHandoffStatus("ws-e2e-check") }
        compose.waitForIdle()
        assertEquals(PersonalWebHandoffState.UNAVAILABLE, vm.state.value.webHandoffStatus.state)
        compose.runOnIdle { vm.approveActionAfterBiometric(vm.state.value.actions.single()) }
        await { vm.state.value.actions.single().effectiveState == PersonalActionState.APPROVED_AWAITING_EXECUTE }
        val approved = stored()
        val refused = runBlocking { staleReadonly.personal.executePersonalAction(approved) }
        assertTrue(refused.toString(), refused is PersonalAssistResult.Forbidden || refused is PersonalAssistResult.OwnerHostRequired)
        assertEquals(PersonalActionState.APPROVED_AWAITING_EXECUTE, stored().effectiveState)

        tap("personal_execute_action_$actionId")
        await { vm.state.value.actions.single().effectiveState == PersonalActionState.OUTCOME_UNCERTAIN }
        assertEquals(PersonalActionState.OUTCOME_UNCERTAIN, stored().effectiveState)
        compose.onAllNodesWithTag("personal_execute_action_$actionId").assertCountEquals(0)

        await { actionId !in vm.state.value.busyActionIds }
        tap("personal_reconcile_action_$actionId")
        await { vm.state.value.error == "아직 외부 결과를 확정하지 못했습니다. 잠시 후 다시 확인해 주세요." }
        assertEquals(PersonalActionState.OUTCOME_UNCERTAIN, stored().effectiveState)
        val attempts = call("GET", "/api/personal-connections/actions/$actionId/audit").toString()
        assertEquals(attempts, 1, Regex("\"dispatch_attempted\"").findAll(attempts).count())
    }

    @Test
    fun aRealNotificationOpensItsSessionFromTheScreen() {
        val sessionId = createSession("배포")
        call("POST", "/api/sessions/$sessionId/messages", """{"text":"배포해 줘"}""")
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        fun load(): DeskSnapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }
        var snapshot by mutableStateOf(load())
        await {
            snapshot = load()
            snapshot.notifications.any { it.sessionId == sessionId }
        }
        val entry = snapshot.notifications.first { it.sessionId == sessionId }
        val opened = mutableListOf<NotificationEntryRoute>()
        compose.setContent {
            AgentFlowTheme {
                NotificationsScreen(
                    entries = snapshot.notifications,
                    connected = true,
                    filter = NotificationFilter.ALL,
                    lastReadEpochMs = 0L,
                    nowMs = System.currentTimeMillis(),
                    onSelectFilter = {},
                    onMarkAllRead = {},
                    routeFor = { NotificationEntryRouteResolver.resolve(it, snapshot) },
                    onOpenRoute = { opened += it },
                    onBack = {},
                )
            }
        }
        compose.onNode(hasText(entry.title, substring = true) and hasClickAction()).performScrollTo().performClick()
        val route = compose.runOnIdle { opened.single() } as NotificationEntryRoute.ProjectSession
        assertEquals(sessionId, route.sessionId)
        assertEquals("배포", runBlocking { owner.sessions.loadSession(route.sessionId).getOrThrow() }.session.title)
    }

    @Test
    fun switchingAndRemovingRealComputersMovesRequestsAndForgetsTheToken() {
        Security.addProvider(SoftwareAndroidKeyStore)
        val context = RuntimeEnvironment.getApplication()
        val first = desks.first()
        val second = startDesk()
        val firstSession = createSession("첫째 컴퓨터 작업", first)
        val secondSession = createSession("둘째 컴퓨터 작업", second)
        val registry = ActiveHostRegistry()
        val api = NetworkModule.provideApiService(
            NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json),
        )
        val store = EncryptedHostProfileStore(context, KeystoreTokenCipher(), json)
        val hosts = HostConnectionRepositoryImpl(
            store,
            registry,
            NetworkModule.provideUnauthenticatedApiService(NetworkModule.provideUnauthenticatedOkHttpClient(), json),
            AndroidVpnTransportMonitor(context),
            api,
            object : BiometricKeyProvider {
                override fun publicKeyBase64(): String? = null
            },
            json,
            SessionExpiry(),
        )
        val sessions = ProjectSessionRepositoryImpl(hosts, api)
        fun title(sessionId: String) = runBlocking { sessions.loadSession(sessionId) }.getOrNull()?.session?.title
        fun pair(desk: LiveDesk): HostProfile {
            val issued = call("POST", "/api/network/mobile-pair", """{"scope":"${MobileScope.MOBILE_STANDARD.wire}","allowLoopback":true}""", desk = desk)
            val payload = PairingPayload(
                primaryBaseUrl = desk.baseUrl,
                tailscaleHost = null,
                lanHost = null,
                pairingCodeOrToken = issued.text("code"),
                environmentId = issued.text("environmentId"),
                scope = MobileScope.MOBILE_STANDARD.wire,
                serverVersion = null,
                agUiTemplate = "/api/ag-ui/bots/{botId}/stream",
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                isExchangeCode = true,
            )
            return runBlocking { hosts.pairFromPayload(payload, "wiring").getOrThrow() }
        }
        val firstHost = pair(first)
        val secondHost = pair(second)
        assertEquals("둘째 컴퓨터 작업", title(secondSession))
        assertEquals(null, title(firstSession))

        val vm = ConnectionViewModel(hosts, ConnectRemoteHostUseCase(hosts))
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                RegisteredHostsCard(
                    hosts = state.profiles,
                    activeHostId = state.activeProfile?.id,
                    busy = state.isBusy,
                    onSwitchHost = vm::switchHost,
                    onRemoveHost = vm::removeHost,
                )
            }
        }
        await { vm.state.value.profiles.size == 2 && !vm.state.value.isBusy }
        compose.onNodeWithTag("settings-host-switch-${firstHost.id}").performClick()
        await { vm.state.value.activeProfile?.id == firstHost.id && !vm.state.value.isBusy }
        assertEquals("첫째 컴퓨터 작업", title(firstSession))
        assertEquals(null, title(secondSession))

        compose.onNodeWithTag("settings-host-remove-${secondHost.id}").performClick()
        compose.onNodeWithText("지우기").performClick()
        await { vm.state.value.profiles.map { it.id } == listOf(firstHost.id) && !vm.state.value.isBusy }
        assertEquals(null, runBlocking { store.readToken(secondHost.id) })
        assertEquals("첫째 컴퓨터 작업", title(firstSession))

        compose.onNodeWithTag("settings-host-remove-${firstHost.id}").performClick()
        compose.onNodeWithText("지우기").performClick()
        await { vm.state.value.profiles.isEmpty() && vm.state.value.activeProfile == null && !vm.state.value.isBusy }
        assertEquals(null, runBlocking { store.readToken(firstHost.id) })
        assertEquals(null, title(firstSession))
    }

    @Test
    fun remoteSessionChangesAndArchiveUpdateWithoutRefreshAndInboxResolvePersistsOnServer() {
        val sessionId = createSession("처음 제목")
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"claude","account":"default","model":"claude-remote-model"}]}}""",
        )
        sqlite(
            "INSERT INTO inbox_items(id,kind,status,title,created_at,updated_at,notify) VALUES " +
                "('ib-3375','info','open','원격 확인 알림','2026-12-25T00:00:00Z','2026-12-25T00:00:00Z','inbox')," +
                "('ib-3375-q','question','open','질문 알림','2026-12-25T00:01:00Z','2026-12-25T00:01:00Z','needs_you')," +
                "('ib-3375-a','approval','open','승인 알림','2026-12-25T00:02:00Z','2026-12-25T00:02:00Z','needs_you')," +
                "('ib-3375-c','conflict','open','충돌 알림','2026-12-25T00:03:00Z','2026-12-25T00:03:00Z','needs_you');",
        )
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val owner = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val registry = ActiveHostRegistry().apply {
            update(owner.host.baseUrl, token, owner.host.id, owner.host.pairedAtEpochMs)
        }
        val baseRealtime = DeskRealtimeRepositoryImpl(
            InMemoryHostRepository(listOf(owner.host), token),
            DeskRealtimeClient(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))),
            registry,
            SessionExpiry(),
        )
        val wsConnected = AtomicBoolean(false)
        val realtime = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = baseRealtime.observeEvents()
            override fun observeSessionEvents(): Flow<DeskRealtimeEvent> =
                baseRealtime.observeSessionEvents().onEach { event ->
                    if (event is DeskRealtimeEvent.Reconnected) wsConnected.set(true)
                }
        }
        val conversation = ProjectSessionViewModel(
            repository = owner.sessions,
            realtimeRepository = realtime,
            activePollIntervalMs = 600_000L,
            idlePollIntervalMs = 600_000L,
        )
        val readStore = object : NotificationReadStore {
            private val cursor = MutableStateFlow(0L)
            override val lastReadEpochMs: StateFlow<Long> = cursor
            override fun markAllRead(nowEpochMs: Long) {
                cursor.value = nowEpochMs
            }
        }
        val notificationsVm = NotificationsViewModel(readStore, owner.snapshots)
        val snapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }
        assertTrue(snapshot.notifications.any { it.id == "ib-3375" && it.isOpen })
        var showInbox by mutableStateOf(false)
        var inboxResolved by mutableStateOf(false)

        try {
            compose.setContent {
                AgentFlowTheme {
                    CompositionLocalProvider(LocalCursorBlinkEnabled provides false) {
                        if (showInbox) {
                            val notifState by notificationsVm.state.collectAsState()
                            val lastRead by notificationsVm.lastReadEpochMs.collectAsState()
                            NotificationsScreen(
                                entries = snapshot.notifications,
                                connected = true,
                                filter = notifState.filter,
                                lastReadEpochMs = lastRead,
                                nowMs = System.currentTimeMillis(),
                                onSelectFilter = notificationsVm::selectFilter,
                                onMarkAllRead = notificationsVm::markAllRead,
                                routeFor = { null },
                                onOpenRoute = {},
                                onBack = {},
                                writable = true,
                                busyIds = notifState.busyIds,
                                actionError = notifState.actionError,
                                onResolve = { id, status ->
                                    notificationsVm.resolveItem(id, status) { inboxResolved = true }
                                },
                            )
                        } else {
                            val sessionState by conversation.state.collectAsState()
                            ProjectSessionScreen(
                                state = sessionState,
                                scope = owner.host.scope,
                                estopActive = false,
                                hostMode = HostMode.NORMAL,
                                onEditInput = conversation::editInput,
                                onSendMessage = conversation::sendMessage,
                                onLoadModels = { Result.success(emptyList()) },
                                onSelectModel = conversation::selectModel,
                                onRetry = {},
                                onBack = {},
                            )
                        }
                    }
                }
            }

            compose.runOnIdle { conversation.openSession(sessionId) }
            await {
                wsConnected.get() &&
                    conversation.state.value.session?.title == "처음 제목" &&
                    !conversation.state.value.isLoading
            }
            compose.runOnIdle {
                conversation.selectModel(
                    ChatModelOption(
                        accountId = "default",
                        provider = "claude",
                        model = "claude-local-pick",
                        label = "local",
                    ),
                )
                conversation.editInput("보낼 초안")
            }

            call("PATCH", "/api/sessions/$sessionId", """{"title":"원격에서 바꾼 제목","model":"claude-remote-model"}""")
            await {
                conversation.state.value.session?.title == "원격에서 바꾼 제목" &&
                    conversation.state.value.session?.model == "claude-remote-model" &&
                    conversation.state.value.selectedModel == null
            }
            compose.onAllNodesWithText("원격에서 바꾼 제목")[0].assertIsDisplayed()
            compose.onAllNodesWithText("claude-remote-model")[0].assertIsDisplayed()
            assertEquals("보낼 초안", conversation.state.value.inputText)
            assertFalse(TurnJumpRailDefaults.SHOW_ON_MOBILE)
            compose.onAllNodesWithTag("nara-turn-jump-rail").assertCountEquals(0)
            compose.onAllNodesWithTag("project-session-pin-toggle").assertCountEquals(0)

            val overviewApi = NetworkModule.provideApiService(
                NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json),
            )
            val binding = requireNotNull(registry.snapshot()).binding
            val emptySchedulesResp = runBlocking { overviewApi.getSessionSchedules(binding, sessionId) }
            assertTrue(emptySchedulesResp.isSuccessful)
            val initialSchedules = SessionOverviewMapper.mapSchedules(emptySchedulesResp.body())
            assertTrue(initialSchedules.drafts.isEmpty() && initialSchedules.schedules.isEmpty())
            assertEquals("없음", SessionOverviewFormatter.formatSchedulesSummary(initialSchedules))

            call(
                "POST",
                "/api/sessions/$sessionId/schedule-drafts",
                """{"requestId":"and-e2e-draft-1","title":"검색 점검","promptMd":"검색 상태를 점검해 줘","scheduleText":"매일 오전 9시","timezone":"Asia/Seoul"}""",
            )
            val draftSchedulesResp = runBlocking { overviewApi.getSessionSchedules(binding, sessionId) }
            assertTrue(draftSchedulesResp.isSuccessful)
            val afterDraft = SessionOverviewMapper.mapSchedules(draftSchedulesResp.body())
            assertEquals(1, afterDraft.drafts.size)
            val createdDraft = afterDraft.drafts.single()
            assertEquals("검색 점검", createdDraft.title)
            assertTrue(createdDraft.isReady)
            assertEquals("초안 1", SessionOverviewFormatter.formatSchedulesSummary(afterDraft))

            val confirmResp = runBlocking {
                overviewApi.confirmSessionScheduleDraft(
                    host = binding,
                    sessionId = sessionId,
                    draftId = createdDraft.id,
                    request = SessionScheduleConfirmDraftRequestDto(
                        requestId = "and-e2e-confirm-1",
                        expectedRevision = createdDraft.revision,
                        confirmedNextRunsMs = createdDraft.nextRunsMs,
                        confirmedAutonomy = createdDraft.autonomy.ifBlank { "auto" },
                    ),
                )
            }
            assertTrue(confirmResp.isSuccessful)
            val confirmedSchedulesResp = runBlocking { overviewApi.getSessionSchedules(binding, sessionId) }
            assertTrue(confirmedSchedulesResp.isSuccessful)
            val afterConfirm = SessionOverviewMapper.mapSchedules(confirmedSchedulesResp.body())
            assertTrue(afterConfirm.drafts.isEmpty())
            assertEquals(1, afterConfirm.schedules.size)
            val activeSchedule = afterConfirm.schedules.single()
            assertTrue(activeSchedule.isActive)
            assertEquals("1개 활성", SessionOverviewFormatter.formatSchedulesSummary(afterConfirm))

            val pauseResp = runBlocking {
                overviewApi.pauseSessionSchedule(
                    host = binding,
                    sessionId = sessionId,
                    scheduleId = activeSchedule.id,
                    request = SessionScheduleActionRequestDto(
                        requestId = "and-e2e-pause-1",
                        expectedRevision = activeSchedule.revision,
                    ),
                )
            }
            assertTrue(pauseResp.isSuccessful)
            val pausedSchedulesResp = runBlocking { overviewApi.getSessionSchedules(binding, sessionId) }
            assertTrue(pausedSchedulesResp.isSuccessful)
            val afterPause = SessionOverviewMapper.mapSchedules(pausedSchedulesResp.body())
            assertTrue(afterPause.schedules.single().isPaused)
            assertEquals("1개 일시정지", SessionOverviewFormatter.formatSchedulesSummary(afterPause))

            call("POST", "/api/sessions/$sessionId/archive", "{}")
            await { conversation.state.value.session?.isArchived == true }
            compose.onNodeWithText("보관된 대화입니다").performScrollTo().assertIsDisplayed()
            val archivedSnapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }
            assertTrue(archivedSnapshot.knownSessionIds?.contains(sessionId) == true)
            assertTrue(archivedSnapshot.projects.flatMap { it.sessions }.none { it.sessionId == sessionId })

            compose.onNodeWithContentDescription("보내기").assertDoesNotExist()
            compose.runOnIdle { conversation.sendMessage() }
            compose.waitForIdle()
            assertFalse(conversation.state.value.isSending)
            assertEquals("0", sqlite("SELECT COUNT(*) FROM turns WHERE session_id='$sessionId';"))
            assertEquals("보낼 초안", conversation.state.value.inputText)
            val archivedSend = runBlocking { owner.sessions.sendMessage(sessionId, "보낼 초안") }
            assertTrue(archivedSend.isFailure)

            compose.runOnIdle {
                conversation.closeSession(sessionId)
                showInbox = true
            }
            compose.onNodeWithText("질문 알림").performScrollTo().assertIsDisplayed()
            compose.onAllNodesWithTag("inbox-resolve-ib-3375-q").assertCountEquals(0)
            compose.onAllNodesWithTag("inbox-dismiss-ib-3375-q").assertCountEquals(0)
            compose.onAllNodesWithTag("inbox-resolve-ib-3375-a").assertCountEquals(0)
            compose.onAllNodesWithTag("inbox-resolve-ib-3375-c").assertCountEquals(0)
            compose.onNodeWithText("원격 확인 알림").performScrollTo().assertIsDisplayed()
            compose.onNodeWithTag("inbox-resolve-ib-3375").performScrollTo().performClick()
            await { inboxResolved && notificationsVm.state.value.busyIds.isEmpty() }
            assertEquals("resolved", call("GET", "/api/inbox/ib-3375").text("status"))
            assertEquals(null, notificationsVm.state.value.actionError)
        } finally {
            conversation.closeSession(sessionId)
        }
    }

    @Test
    fun sideChatCreatesReadOnlyChildWithoutParentTurnAndBlocksNested() {
        val workDir = File(root, "side-chat-work").apply { mkdirs() }
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"side-chat-proj","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val parentId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Parent Session"}""",
        ).text("sessionId")
        val device = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val child = runBlocking {
            device.sessions.createSideChat(parentId, "잠깐 질문").getOrThrow()
        }
        assertEquals(parentId, child.parentSessionId)
        assertEquals("side_chat", child.forkKind)
        assertTrue(child.isSideChat)
        assertEquals("0", sqlite("SELECT COUNT(*) FROM turns WHERE session_id='$parentId';"))
        assertEquals("1", sqlite("SELECT COUNT(*) FROM turns WHERE session_id='${child.sessionId}';"))

        val nested = runBlocking { device.sessions.createSideChat(child.sessionId, "중첩 질문") }
        assertTrue(nested.isFailure)
        assertEquals(
            "따로 물어본 대화 안에서는 다시 따로 물어볼 수 없어요.",
            nested.exceptionOrNull()?.message,
        )
    }
}

private object NoCalendar : DeviceCalendarBusyProvider {
    override fun hasCalendarPermission() = false
    override fun listCalendars(): List<DeviceCalendarOption> = emptyList()
    override fun readBusyIntervals(
        calendarIds: Set<Long>,
        windowStartIso: String,
        windowEndIso: String,
        previouslyGranted: Boolean,
    ): CalendarBusyReadResult = CalendarBusyReadResult.Unavailable(DevicePermissionStatus.DENIED)
}

private object NoContacts : DeviceSelectedContactReader {
    override fun readSelectedContact(contactUri: Uri?, allowedFields: List<PersonalContactField>): SelectedContactReadResult =
        SelectedContactReadResult.Unavailable(DevicePermissionStatus.DENIED)
}
