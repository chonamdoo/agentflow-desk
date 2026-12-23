package com.agentflow.mobile.e2e

import android.net.Uri
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.designsystem.components.WorkingCopy
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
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
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.api.ProjectOverviewNetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.core.network.vpn.AndroidVpnTransportMonitor
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.data.repository.HostConnectionRepositoryImpl
import com.agentflow.mobile.data.repository.PersonalAssistRepositoryImpl
import com.agentflow.mobile.data.repository.ProjectOverviewRepositoryImpl
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
import com.agentflow.mobile.data.repository.RoomOutbox
import com.agentflow.mobile.data.repository.RoomRepositoryImpl
import com.agentflow.mobile.data.repository.SessionParityRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.PersonalAssistResult
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.usecase.ConnectRemoteHostUseCase
import com.agentflow.mobile.personal.CalendarBusyReadResult
import com.agentflow.mobile.personal.DeviceCalendarBusyProvider
import com.agentflow.mobile.personal.DeviceSelectedContactReader
import com.agentflow.mobile.personal.SelectedContactReadResult
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.NotificationsScreen
import com.agentflow.mobile.ui.screens.PersonalAssistantScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.RegisteredHostsCard
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import com.agentflow.mobile.viewmodel.PersonalAssistantViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectOverviewViewModel
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import com.agentflow.mobile.viewmodel.SessionParityViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import java.nio.file.Files
import java.security.Security
import java.util.concurrent.TimeUnit
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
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
class AndroidWiringServerTest {
    @get:Rule
    val compose = createComposeRule()

    private val json = NetworkModule.provideJson()
    private val admin = OkHttpClient()
    private val installToken = "af2559_android_live_token_0123456789abcdef0123456789"
    private val desks = mutableListOf<LiveDesk>()
    private val root get() = desks.first().root
    private val baseUrl get() = desks.first().baseUrl

    private class LiveDesk(val root: File, val process: Process, val baseUrl: String)

    private inner class Device(token: String, profileScope: String) {
        val host = HostProfile(
            id = "live-2559",
            displayName = "Live Desk",
            baseUrl = baseUrl,
            scope = profileScope,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        val hosts = InMemoryHostRepository(listOf(host), token)
        private val expiry = SessionExpiry()
        private val registry = ActiveHostRegistry().apply { update(baseUrl, token, host.id, host.pairedAtEpochMs) }
        private val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        private val retrofit = NetworkModule.provideRetrofit(http, json)
        private val api = NetworkModule.provideApiService(retrofit)
        val snapshots = DeskSnapshotRepositoryImpl(hosts, api)
        val sessions = ProjectSessionRepositoryImpl(hosts, api)
        val parity = SessionParityRepositoryImpl(hosts, registry, NetworkModule.provideBotParityApi(retrofit), expiry, json)
        val personal = PersonalAssistRepositoryImpl(hosts, registry, expiry, NetworkModule.providePersonalAssistApi(retrofit))
        val workspace = WorkspaceRepository(hosts, registry, NetworkModule.provideWorkspaceApi(retrofit), expiry, { error("unused") })
        val overview = ProjectOverviewRepositoryImpl(
            hosts,
            registry,
            ProjectOverviewNetworkModule.provideProjectOverviewApi(retrofit),
            expiry,
            json,
        )
        val rooms = RoomRepositoryImpl(
            hosts,
            api,
            DeskRealtimeRepositoryImpl(hosts, DeskRealtimeClient(http), registry, expiry),
            registry,
            RoomOutbox(RuntimeEnvironment.getApplication(), json),
            expiry,
        )
    }

    private fun migrationsDir(): File =
        generateSequence(File(System.getProperty("user.dir") ?: ".").canonicalFile) { it.parentFile }
            .map { File(it, "server-rs/crates/af-desk-db/migrations") }
            .first { it.isDirectory }

    private fun call(
        method: String,
        path: String,
        body: String? = null,
        token: String? = installToken,
        desk: LiveDesk = desks.first(),
    ): JsonObject {
        val request = Request.Builder().url(desk.baseUrl.trimEnd('/') + path)
            .method(method, body?.toRequestBody("application/json".toMediaType()))
        token?.let { request.header("Authorization", "Bearer $it") }
        admin.newCall(request.build()).execute().use { response ->
            val raw = response.body?.string().orEmpty()
            require(response.isSuccessful) { "$method $path failed (${response.code}): $raw" }
            return json.parseToJsonElement(raw).jsonObject
        }
    }

    private fun JsonObject.text(key: String) = getValue(key).jsonPrimitive.content

    private fun pairedToken(scope: MobileScope): String {
        val issued = call("POST", "/api/network/mobile-pair", """{"scope":"${scope.wire}","allowLoopback":true}""")
        return call(
            "POST",
            "/api/auth/pair/exchange",
            """{"code":"${issued.text("code")}","deviceName":"wiring","platform":"android","scope":"${scope.wire}","env":"${issued.text("environmentId")}"}""",
            token = null,
        ).text("sessionToken")
    }

    private fun await(condition: () -> Boolean) = compose.waitUntil(30_000) {
        compose.waitForIdle()
        condition()
    }

    private fun waitForFile(name: String) {
        val file = File(root, name)
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(20)
        while (!file.exists()) {
            check(System.nanoTime() < deadline) { "$name was never written" }
            Thread.sleep(50)
        }
    }

    @Before
    fun startServer() {
        startDesk()
    }

    private fun startDesk(): LiveDesk {
        val bin = File(requireNotNull(System.getenv("AF_DESK_SERVER_BIN")) { "Missing required env var: AF_DESK_SERVER_BIN" })
        require(bin.canExecute()) { "Executable af-desk-server not found at $bin" }
        val root = Files.createTempDirectory("af-2559-android-server-").toFile()
        listOf("lock", "data", "state", "home", "bin", "work").forEach { File(root, it).mkdirs() }
        File(root, "bin/claude").apply {
            writeText(
                listOf(
                    "#!/bin/sh",
                    "root=\${0%/bin/*}",
                    "IFS= read -r first || first=",
                    "case \"\$* \$first\" in",
                    "  *ROOM_WAIT*) : > \"\$root/room.started\"; exec /bin/sleep 60 ;;",
                    "  *--no-session-persistence*) exit 0 ;;",
                    "esac",
                    "printf '%s\\n' '{\"type\":\"control_request\",\"request_id\":\"req-1\",\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"AskUserQuestion\",\"input\":{\"questions\":[{\"header\":\"배포\",\"question\":\"어디에 배포할까요?\",\"options\":[{\"label\":\"개발\",\"description\":\"시험용\"},{\"label\":\"운영\",\"description\":\"실제 사용자\"}],\"multiSelect\":false,\"allowFreeText\":false}]}}}'",
                    "IFS= read -r reply",
                    "printf '%s\\n' \"\$reply\" >> \"\$root/replies.log\"",
                    "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\",\"session_id\":\"cl-1\"}'",
                ).joinToString("\n", postfix = "\n"),
            )
            setExecutable(true)
        }
        val process = ProcessBuilder(
            bin.absolutePath,
            "--host", "127.0.0.1",
            "--port", "0",
            "--attach-port", "0",
            "--lock-home", File(root, "lock").absolutePath,
            "--data-dir", File(root, "data").absolutePath,
            "--migrations-dir", migrationsDir().absolutePath,
        ).apply {
            redirectError(File(root, "server.stderr.log"))
            environment().keys.removeAll(setOf("AF_BIN", "AGY_HOME", "CLAUDE_CONFIG_DIR", "AFDESK_TEST_PROVIDER_BIN"))
            environment() += mapOf(
                "AFDESK_TOKEN" to installToken,
                "AFDESK_HOME" to root.absolutePath,
                "AFDESK_LOCK_HOME" to File(root, "lock").absolutePath,
                "AGENT_FLOW_STATE_ROOT" to File(root, "state").absolutePath,
                "HOME" to File(root, "home").absolutePath,
                "AFDESK_TEST" to "1",
                "AFDESK_ISOLATED_BIN_DIR" to File(root, "bin").absolutePath,
                "AFDESK_TEST_GH_BIN" to File(root, "bin/gh").absolutePath,
            )
        }.start()
        val ready = process.inputStream.bufferedReader().readLine()
            ?: error("af-desk-server exited early: ${File(root, "server.stderr.log").readText()}")
        return LiveDesk(root, process, json.parseToJsonElement(ready).jsonObject.text("url")).also { desks += it }
    }

    @After
    fun stopServer() {
        Security.removeProvider(SoftwareAndroidKeyStore.name)
        desks.forEach { desk ->
            desk.process.destroy()
            if (!desk.process.waitFor(10, TimeUnit.SECONDS)) desk.process.destroyForcibly().waitFor()
            desk.root.deleteRecursively()
        }
    }

    private fun createSession(title: String, desk: LiveDesk = desks.first()): String = call(
        "POST",
        "/api/sessions",
        """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${File(desk.root, "work").absolutePath}","title":"$title"}""",
        desk = desk,
    ).text("sessionId")

    private fun seedPersonalConnection() {
        val sql = """
            .timeout 10000
            INSERT INTO personal_assist_install_owner(singleton, account_id) VALUES (1, 'owner-2559') ON CONFLICT(singleton) DO NOTHING;
            INSERT INTO personal_connections(id, owner, binding, connector, account, status)
              SELECT 'pc-2559', account_id, binding_id, 'slack-2559', 'team-2559', 'active' FROM personal_assist_install_owner;
            INSERT INTO personal_connection_display(connection_id) VALUES ('pc-2559');
            INSERT INTO bot_conversations(conversation_id, bot_id, title, created_at, updated_at) VALUES ('conv-2559', 'bot-a', '개인 대화', 1, 1);
        """.trimIndent()
        val sqlite = ProcessBuilder("sqlite3", "-bail", File(root, "data/agentflow.db").absolutePath).redirectErrorStream(true).start()
        sqlite.outputStream.bufferedWriter().use { it.write(sql) }
        val output = sqlite.inputStream.bufferedReader().readText()
        check(sqlite.waitFor() == 0) { output }
    }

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

    private fun git(folder: File, vararg args: String) {
        val process = ProcessBuilder(listOf("git", "-C", folder.absolutePath) + args).redirectErrorStream(true).start()
        val output = process.inputStream.bufferedReader().readText()
        check(process.waitFor() == 0) { output }
    }

    private fun writeFakeGithub() {
        fun row(number: Int, kind: String, state: String, draft: Boolean = false) =
            """{"number":$number,"title":"항목 $number","state":"$state","isDraft":$draft,"url":"https://github.com/acme/widget/$kind/$number","updatedAt":"2026-12-23T00:00:00Z"}"""
        val issues = listOf(row(1, "issues", "OPEN"), row(2, "issues", "OPEN"), row(3, "issues", "CLOSED"))
        val pulls = listOf(row(4, "pull", "OPEN"), row(5, "pull", "OPEN", draft = true), row(6, "pull", "MERGED"))
        File(root, "bin/gh").apply {
            writeText(
                listOf(
                    "#!/bin/sh",
                    "case \"\$1 \$2\" in",
                    "  'api user') printf '%s\\n' '{\"login\":\"wiring\"}' ;;",
                    "  'issue list') printf '%s\\n' '${issues.joinToString(",", "[", "]")}' ;;",
                    "  'pr list') printf '%s\\n' '${pulls.joinToString(",", "[", "]")}' ;;",
                    "  *) exit 1 ;;",
                    "esac",
                ).joinToString("\n", postfix = "\n"),
            )
            setExecutable(true)
        }
    }

    @Test
    fun theProjectOverviewShowsWhatTheRealServerStored() {
        writeFakeGithub()
        val folder = File(root, "work/widget").apply { mkdirs() }
        git(folder, "init", "-q")
        git(folder, "remote", "add", "origin", "https://github.com/acme/widget.git")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"위젯","source":{"type":"local","path":"${folder.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        call(
            "POST",
            "/api/bots",
            """{"botId":"bot-a","slug":"bot-a","displayName":"점검 봇","role":"reviewer","agentHarness":"claude","model":"claude-test-model"}""",
        )
        call("PATCH", "/api/bots/bot-a", """{"projectId":"$projectId"}""")
        val phone = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_READONLY.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        val snapshot = runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }
        assertTrue(snapshot.projects.single { it.projectId == projectId }.githubConnected)
        val workspace = WorkspaceViewModel(phone.workspace, DevicePrefs(RuntimeEnvironment.getApplication()))
        val overview = ProjectOverviewViewModel(phone.overview)
        compose.setContent {
            AgentFlowTheme {
                WorkspaceScreen(
                    host = phone.host, snapshot = snapshot, splitProjects = false,
                    selected = projectId, onSelectProject = {},
                    online = true, scope = phone.host.scope, workspace = workspace,
                    onRefresh = {}, onSearch = {}, onRequest = {}, onSession = { _, _ -> }, onEvidence = {},
                    onModels = { Result.success(emptyList()) }, onBack = {}, onOpenDrawer = {}, onAllWork = {},
                    overview = overview,
                )
            }
        }
        fun card(tag: String, text: String) = hasText(text) and hasAnyAncestor(hasTestTag(tag))
        fun shows(tag: String, text: String) =
            compose.onAllNodes(card(tag, text), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()

        await { shows("overview-issues", "가져온 적 없음") && shows("overview-pulls", "가져온 적 없음") }

        call("POST", "/api/projects/$projectId/github/sync", "{}")
        compose.onNodeWithTag("overview-reload").performScrollTo().performClick()
        await { shows("overview-issues", "2개") && shows("overview-pulls", "2개") }

        compose.onNodeWithText("담당 봇").performClick()
        await { compose.onAllNodesWithText("점검 봇").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("담당 봇 1개").assertIsDisplayed()

        val refused = runBlocking {
            staleReadonly.workspace.edit(staleReadonly.host, WorkspaceEdit.Name(projectId, "바꾼 이름"))
        }
        assertEquals("이 기기에는 권한이 없습니다.", refused.exceptionOrNull()?.message)
        assertEquals("위젯", runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }.projects.single { it.projectId == projectId }.name)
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
        await { vm.state.value.profiles.isEmpty() && vm.state.value.activeProfile == null }
        assertEquals(null, runBlocking { store.readToken(firstHost.id) })
        assertEquals(null, title(firstSession))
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
