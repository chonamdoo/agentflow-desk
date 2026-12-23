package com.agentflow.mobile.e2e

import android.net.Uri
import android.speech.tts.TextToSpeech
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.isOff
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.designsystem.components.WorkingCopy
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatAttachmentDraft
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
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
import com.agentflow.mobile.data.repository.QuickInstructionRepositoryImpl
import com.agentflow.mobile.data.repository.RoomOutbox
import com.agentflow.mobile.data.repository.RoomRepositoryImpl
import com.agentflow.mobile.data.repository.SessionParityRepositoryImpl
import com.agentflow.mobile.data.repository.SideChatRepositoryImpl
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
import com.agentflow.mobile.prefs.LastChat
import com.agentflow.mobile.ui.screens.AnswerToneSettings
import com.agentflow.mobile.ui.screens.CompactionSettings
import com.agentflow.mobile.ui.screens.NotificationsScreen
import com.agentflow.mobile.ui.screens.PersonalAssistantScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.UsageLimitSettings
import com.agentflow.mobile.ui.screens.RegisteredHostsCard
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import com.agentflow.mobile.viewmodel.PersonalAssistantViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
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
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowTextToSpeech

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
        val quick = QuickInstructionRepositoryImpl(hosts, api, registry)
        val parity = SessionParityRepositoryImpl(hosts, registry, NetworkModule.provideBotParityApi(retrofit), expiry, json)
        val side = SideChatRepositoryImpl(hosts, registry, NetworkModule.provideBotParityApi(retrofit), expiry, json)
        val personal = PersonalAssistRepositoryImpl(hosts, registry, expiry, NetworkModule.providePersonalAssistApi(retrofit))
        val workspace = WorkspaceViewModel(
            WorkspaceRepository(hosts, registry, NetworkModule.provideWorkspaceApi(retrofit), expiry) { error("Unexpected note") },
            DevicePrefs(RuntimeEnvironment.getApplication()),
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

    private fun answerWith(text: String) = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "IFS= read -r first || first=",
            "case \"\$* \$first\" in *--no-session-persistence*) exit 0 ;; esac",
            "/bin/sleep 2",
            "printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"id\":\"msg-1\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"$text\"}]}}'",
            "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"$text\",\"session_id\":\"cl-1\"}'",
        ).joinToString("\n", postfix = "\n"),
    )

    private fun savedItems(sessionId: String, kind: String): List<JsonObject> =
        call("GET", "/api/sessions/$sessionId").getValue("items").jsonArray
            .map { it.jsonObject.getValue("item").jsonObject }.filter { it.text("kind") == kind }

    private fun newProject(name: String): String {
        val path = File(root, "work/$name").apply { mkdirs() }
        return call("POST", "/api/projects", """{"name":"$name","path":"${path.absolutePath}"}""")
            .let { it["project"]?.jsonObject ?: it }.text("id")
    }

    private fun newConversation(projectId: String, title: String, role: String = "agent"): String = call(
        "POST",
        "/api/sessions",
        """{"provider":"claude","role":"$role","projectId":"$projectId","title":"$title"}""",
    ).text("sessionId")

    private fun awaitText(text: String) = await {
        compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    private fun onPhone(last: LastChat, journey: (ActivityScenario<MainActivity>, HostProfile) -> Unit) {
        Security.addProvider(SoftwareAndroidKeyStore)
        val context = RuntimeEnvironment.getApplication()
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val host = Device(token, MobileScope.MOBILE_STANDARD.wire).host
        val store = EncryptedHostProfileStore(context, KeystoreTokenCipher(), json)
        runBlocking {
            store.saveProfiles(listOf(host))
            store.saveToken(host.id, token)
        }
        DevicePrefs(context).setLastChat(host.id, last)
        try {
            ActivityScenario.launch(MainActivity::class.java).use { journey(it, host) }
        } finally {
            runBlocking {
                store.saveProfiles(emptyList())
                store.saveToken(host.id, null)
            }
        }
    }

    private fun editDatabase(sql: String) {
        val sqlite = ProcessBuilder("sqlite3", "-bail", File(root, "data/agentflow.db").absolutePath).redirectErrorStream(true).start()
        sqlite.outputStream.bufferedWriter().use { it.write(".timeout 10000\n$sql") }
        val output = sqlite.inputStream.bufferedReader().readText()
        check(sqlite.waitFor() == 0) { output }
    }

    private fun seedPersonalConnection() = editDatabase(
        """
            INSERT INTO personal_assist_install_owner(singleton, account_id) VALUES (1, 'owner-2559') ON CONFLICT(singleton) DO NOTHING;
            INSERT INTO personal_connections(id, owner, binding, connector, account, status)
              SELECT 'pc-2559', account_id, binding_id, 'slack-2559', 'team-2559', 'active' FROM personal_assist_install_owner;
            INSERT INTO personal_connection_display(connection_id) VALUES ('pc-2559');
            INSERT INTO bot_conversations(conversation_id, bot_id, title, created_at, updated_at) VALUES ('conv-2559', 'bot-a', '개인 대화', 1, 1);
        """.trimIndent(),
    )

    @Test
    fun theRealServerSavesThePhonesCompactionSettingAndRefusesAReadonlyPhone() {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val refused = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        var device by mutableStateOf(refused)
        compose.setContent {
            AgentFlowTheme {
                key(device) {
                    CompactionSettings(device.host, device.workspace, writable = true)
                }
            }
        }
        fun saved() = call("GET", "/api/settings")["compaction"]?.jsonObject
        fun choose(level: String) {
            await { compose.onAllNodesWithText("모델에 맡겨요.", substring = true).fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("compaction-auto").performClick()
            compose.onNodeWithText(level).performScrollTo().performClick()
            compose.onNodeWithText("저장").performClick()
        }
        val before = saved()
        choose("75%")
        await { compose.onAllNodesWithText("승인·검토 권한으로 다시 연결해 주세요.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(before, saved())

        compose.runOnIdle { device = owner }
        compose.waitForIdle()
        choose("75%")
        await { compose.onAllNodesWithText("75%가 차면", substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertEquals("75", saved()!!.text("autoCompactThresholdPercent"))
        val idleOffered = compose.onAllNodesWithTag("compaction-idle-switch").fetchSemanticsNodes().isNotEmpty()
        assertEquals("idleCompactEnabled" in saved()!!, idleOffered)
        if (idleOffered) {
            compose.onNodeWithTag("compaction-idle-switch").performClick()
            await { compose.onAllNodesWithTag("compaction-idle-percent").fetchSemanticsNodes().isNotEmpty() }
            assertEquals("true", saved()!!.text("idleCompactEnabled"))
        }
    }

    @Test
    fun theRealServerSavesThePhonesAnswerToneAndRefusesAReadonlyPhone() {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val refused = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        var device by mutableStateOf(refused)
        compose.setContent {
            AgentFlowTheme {
                key(device) {
                    AnswerToneSettings(device.host, device.workspace, writable = true)
                }
            }
        }
        fun saved() = call("GET", "/api/settings")["responseStyle"]?.jsonObject
        fun shown(text: String) = compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
        fun writeTone(text: String) {
            await { compose.onAllNodesWithTag("answer-tone").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("answer-tone").performClick()
            compose.onNodeWithTag("answer-tone-custom").performScrollTo().performClick()
            compose.onNodeWithTag("answer-tone-text").performScrollTo().performTextReplacement(text)
            compose.onNodeWithText("저장").performClick()
        }
        val before = saved()
        writeTone("핵심부터 짧게")
        await { shown("승인·검토 권한으로 다시 연결해 주세요.") }
        assertEquals(before, saved())

        compose.runOnIdle { device = owner }
        compose.waitForIdle()
        writeTone("핵심부터 짧게")
        await { shown("내가 적은 말투로 답해요.") && !shown("원하는 말투") }
        assertEquals("custom", saved()!!.text("preset"))
        assertEquals("핵심부터 짧게", saved()!!.text("customText"))
    }

    @Test
    fun theRealServerSavesThePhonesLimitSettingAndRefusesAReadonlyPhone() {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val refused = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        var device by mutableStateOf(refused)
        compose.setContent {
            AgentFlowTheme {
                key(device) {
                    UsageLimitSettings(device.host, device.workspace, writable = true, canPickAccount = false)
                }
            }
        }
        fun saved() = call("GET", "/api/settings")["sessions"]!!.jsonObject.text("autoRetry")
        fun flip() {
            await { compose.onAllNodesWithTag("usage-limit-resume-switch").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("usage-limit-resume-switch").performClick()
        }
        assertEquals("true", saved())
        flip()
        await { compose.onAllNodesWithText("승인·검토 권한으로 다시 연결해 주세요.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertEquals("true", saved())

        compose.runOnIdle { device = owner }
        compose.waitForIdle()
        flip()
        await { compose.onAllNodes(hasTestTag("usage-limit-resume-switch") and isOff()).fetchSemanticsNodes().isNotEmpty() }
        assertEquals("false", saved())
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
    fun theAppOpensTheLastRealConversationAndTheTitleSwitchesProjects() {
        val reading = newProject("reading-club")
        val atlas = newProject("atlas-api")
        newProject("empty-room")
        val saved = newConversation(reading, "모임 준비")
        newConversation(reading, "나중에 만든 대화")
        val other = newConversation(atlas, "회귀 점검")
        val prefs = DevicePrefs(RuntimeEnvironment.getApplication())

        fun awaitHeader(project: String, subtitle: String) = await {
            compose.onAllNodes(hasText(project) and hasText(subtitle) and hasTestTag("home-project-target-picker"))
                .fetchSemanticsNodes().isNotEmpty()
        }
        fun switchTo(project: String, detail: String) {
            compose.onNodeWithTag("home-project-target-picker").performClick()
            compose.waitForIdle()
            compose.onNode(hasText(project) and hasText(detail)).performClick()
        }
        onPhone(LastChat(reading, saved)) { _, host ->
            awaitHeader("reading-club", "모임 준비")
            compose.onNode(isSelectable() and hasText("대화")).assertIsSelected()
            switchTo("atlas-api", "대화 1개")
            awaitHeader("atlas-api", "회귀 점검")
            await { prefs.lastChat(host.id) == LastChat(atlas, other) }
            switchTo("empty-room", "대화 0개")
            awaitHeader("empty-room", "새 대화")
            switchTo("전체 프로젝트", "총괄에게 요청")
            awaitHeader("전체 프로젝트", "총괄에게 요청")
        }
    }

    @Test
    fun aRealArchivedConversationIsReadThenRestoredFromTheScreenAndRefusedForReadonly() {
        val project = newProject("reading-club")
        val kept = newConversation(project, "모임 준비", role = "pm")
        val stored = newConversation(project, "지난 모집", role = "pm")
        fun status() = call("GET", "/api/sessions/$stored").getValue("session").jsonObject.text("status")
        call("POST", "/api/sessions/$stored/archive", "{}")
        assertEquals("archived", status())

        val refused = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        val refusal = runBlocking { refused.workspace.apply(refused.host, WorkspaceEdit.Archive(stored, restore = true)) }
        assertEquals("이 기기에는 권한이 없습니다.", refusal.exceptionOrNull()?.message)
        assertEquals("archived", status())

        fun shown(tag: String) = compose.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()
        onPhone(LastChat(project, kept)) { app, _ ->
            awaitText("모임 준비")
            compose.onNode(isSelectable() and hasText("프로젝트")).performClick()
            await { shown("project-$project") }
            compose.onNodeWithTag("project-$project").performClick()
            compose.onNodeWithTag("project-manage-toggle").performScrollTo().performClick()
            compose.onNodeWithText("보관함").performScrollTo().performClick()
            await { shown("archived-open-$stored") }
            compose.onNodeWithTag("archived-open-$stored").performScrollTo().performClick()
            awaitText("보관한 대화라 읽기만 할 수 있어요. 이어서 쓰려면 보관을 해제하세요.")
            compose.onAllNodesWithTag("composer-input").assertCountEquals(0)
            app.onActivity { it.onBackPressedDispatcher.onBackPressed() }
            await { shown("archived-restore-$stored") }
            compose.onNodeWithTag("archived-restore-$stored").performScrollTo().performClick()
            awaitText("지난 모집 대화를 되돌렸어요. 대화 목록에서 열 수 있어요.")
            await { !shown("archived-open-$stored") }
        }
        assertEquals("idle", status())
    }

    @Test
    fun theFirstMessageOfARealProjectKeepsItsAttachment() {
        val project = newProject("first-file")
        val file = ChatAttachmentDraft("a", "memo.txt", "text/plain", "bm90ZQ==", 4L)
        val phone = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val sessionId = runBlocking { phone.quick.startProjectChat(project, "첨부 봐 줘", listOf(file), null).getOrThrow() }
        val saved = call("GET", "/api/sessions/$sessionId")
        val session = saved.getValue("session").jsonObject
        assertEquals("pm", session.text("role"))
        assertEquals(project, session.text("projectId"))
        val said = saved.getValue("items").jsonArray.map { it.jsonObject.getValue("item").jsonObject }
            .single { it.text("kind") == "user_message" }.toString()
        assertTrue(said, said.contains("첨부 봐 줘") && said.contains("memo.txt"))
        assertEquals(
            sessionId,
            runBlocking { phone.quick.startProjectChat(project, "한 번 더", listOf(file), null).getOrThrow() },
        )
        val viewer = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_READONLY.wire)
        assertTrue(runBlocking { viewer.quick.startProjectChat(project, "보기만", listOf(file), null) }.isFailure)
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
    fun aRealAnswerIsReadAloudOnceItFinishes() {
        answerWith("회의를 정리했어요.")
        val project = newProject("reading-club")
        val prefs = DevicePrefs(RuntimeEnvironment.getApplication())
        prefs.setReadAloud(true)
        fun spoken(): String? {
            val engine = shadowOf(ShadowTextToSpeech.getLastTextToSpeechInstance())
            engine.onInitListener.onInit(TextToSpeech.SUCCESS)
            return engine.lastSpokenText
        }
        onPhone(LastChat(project, newConversation(project, "모임 준비"))) { _, _ ->
            awaitText("모임 준비")
            await { compose.onAllNodesWithTag("composer-input").fetchSemanticsNodes().isNotEmpty() }
            assertNull(spoken())
            compose.onNodeWithTag("composer-input").performTextInput("정리해 줘")
            compose.onNodeWithTag("composer-primary-action").performClick()
            await { spoken() == "회의를 정리했어요." }
        }
        prefs.setReadAloud(false)
    }

    @Test
    fun aRealSideQuestionIsAnsweredWithoutTouchingTheConversationAndRefusedForReadonly() {
        answerWith("마감일부터 계산해요.")
        val project = newProject("reading-club")
        val main = newConversation(project, "모임 준비")
        val refused = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        assertTrue(runBlocking { refused.side.start(refused.host, main, "언제부터 계산해?") }.isFailure)

        val inSheet = hasAnyAncestor(hasTestTag("side-chat-sheet"))
        onPhone(LastChat(project, main)) { _, _ ->
            awaitText("모임 준비")
            await { compose.onAllNodesWithTag("composer-plus-button").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("composer-plus-button").performClick()
            compose.waitForIdle()
            compose.onNodeWithTag("composer-side-chat-option").performClick()
            compose.waitForIdle()
            compose.onNode(hasSetTextAction() and inSheet).performTextInput("언제부터 계산해?")
            compose.onNode(hasTestTag("composer-primary-action") and inSheet).performClick()
            awaitText("마감일부터 계산해요.")
        }
        assertEquals(0, savedItems(main, "user_message").size + savedItems(main, "assistant_message").size)
    }

    @Test
    fun aRealAnswerIsQuotedIntoTheNextQuestion() {
        answerWith("모집 기간을 넣었어요.")
        val project = newProject("reading-club")
        val session = newConversation(project, "모임 준비")
        call("POST", "/api/sessions/$session/messages", """{"text":"모집 글을 써 줘"}""")
        await { savedItems(session, "assistant_message").isNotEmpty() }
        onPhone(LastChat(project, session)) { _, _ ->
            awaitText("모집 기간을 넣었어요.")
            await { compose.onAllNodesWithContentDescription("더 보기").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithContentDescription("더 보기").performClick()
            compose.onNodeWithText("이 답변으로 이어 묻기").performClick()
            compose.waitForIdle()
            compose.onNodeWithTag("composer-input").assertTextContains("> 모집 기간을 넣었어요.", substring = true)
            compose.onNodeWithTag("composer-input").performTextInput("언제까지야?")
            compose.onNodeWithTag("composer-primary-action").performClick()
            await { savedItems(session, "user_message").size == 2 }
        }
        val asked = savedItems(session, "user_message").last().toString()
        assertTrue(asked, "> 모집 기간을 넣었어요." in asked && "언제까지야?" in asked)
    }

    @Test
    fun aConversationRemovedFromTheRealServerKeepsTheDraftAndSaysWhy() {
        val project = newProject("reading-club")
        val session = newConversation(project, "모임 준비")
        onPhone(LastChat(project, session)) { app, _ ->
            awaitText("모임 준비")
            await { compose.onAllNodesWithTag("composer-input").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("composer-input").performTextReplacement("쓰던 글")
            editDatabase("DELETE FROM sessions WHERE id = '$session';")
            app.moveToState(Lifecycle.State.CREATED)
            app.moveToState(Lifecycle.State.RESUMED)
            awaitText("이 휴대폰에서 볼 수 없거나 없어진 대화예요.")
            compose.onNodeWithTag("composer-input").assertTextContains("쓰던 글")
            compose.onNodeWithText("모임 준비", substring = true).assertIsDisplayed()
        }
    }

    @Test
    fun aRealConversationWaitingForAnAnswerIsListedFirstAndOpens() {
        val project = newProject("reading-club")
        val quiet = newConversation(project, "모임 준비")
        val asking = newConversation(project, "회귀 점검")
        call("POST", "/api/sessions/$asking/messages", """{"text":"배포해 줘"}""")
        await { call("GET", "/api/snapshot")["inbox"].toString().contains(asking) }
        onPhone(LastChat(project, quiet)) { _, _ ->
            awaitText("모임 준비")
            compose.onNode(isSelectable() and hasText("프로젝트")).performClick()
            val row = hasTestTag("conversation-row-$asking") and hasAnyAncestor(hasTestTag("conversation-group-needs_you"))
            await { compose.onAllNodes(row).fetchSemanticsNodes().isNotEmpty() }
            compose.onAllNodesWithTag("conversation-row-$quiet").assertCountEquals(0)
            compose.onNode(row).performClick()
            awaitText("어디에 배포할까요?")
        }
    }

    @Test
    fun aRealServerWithoutWorkTasksShowsNoneAndArchivesFromTheScreen() {
        val project = newProject("reading-club")
        val session = newConversation(project, "모임 준비", role = "pm")
        onPhone(LastChat(project, session)) { _, _ ->
            awaitText("모임 준비")
            await { compose.onAllNodesWithTag("composer-input").fetchSemanticsNodes().isNotEmpty() }
            listOf("work-tasks-strip", "work-tasks-failed").forEach { compose.onAllNodesWithTag(it).assertCountEquals(0) }
            compose.onNode(isSelectable() and hasText("프로젝트")).performClick()
            await { compose.onAllNodesWithTag("project-$project").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("project-$project").performClick()
            compose.onNodeWithText("이슈 · PR").performClick()
            compose.onNodeWithText("보관").performScrollTo().performClick()
            compose.onNode(hasText("보관") and hasAnyAncestor(isDialog())).performClick()
            await { call("GET", "/api/sessions/$session").getValue("session").jsonObject.text("status") == "archived" }
        }
    }

    @Test
    fun aRealSideQuestionAskedBackIsAnsweredFromThePhone() {
        val project = newProject("reading-club")
        val main = newConversation(project, "모임 준비")
        val inSheet = hasAnyAncestor(hasTestTag("side-chat-sheet"))
        onPhone(LastChat(project, main)) { _, _ ->
            awaitText("모임 준비")
            await { compose.onAllNodesWithTag("composer-plus-button").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("composer-plus-button").performClick()
            compose.waitForIdle()
            compose.onNodeWithTag("composer-side-chat-option").performClick()
            compose.waitForIdle()
            compose.onNode(hasSetTextAction() and inSheet).performTextInput("어디에 배포해?")
            compose.onNode(hasTestTag("composer-primary-action") and inSheet).performClick()
            await { compose.onAllNodesWithTag("session-question-option-req-1-q0_o1").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("session-question-option-req-1-q0_o1").performScrollTo().performClick()
            compose.onNodeWithTag("session-question-submit-req-1").performScrollTo().performClick()
            waitForFile("replies.log")
        }
        val delivered = File(root, "replies.log").readLines().single()
        assertTrue(delivered, "\"어디에 배포할까요?\":\"운영\"" in delivered)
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
