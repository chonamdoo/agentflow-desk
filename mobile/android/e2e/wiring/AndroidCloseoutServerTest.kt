package com.agentflow.mobile.e2e

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.SessionToolStatus
import com.agentflow.mobile.core.model.UpdatesUiState
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.UpdatesRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.DeliveryAction
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.screens.CodingFlowSection
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SessionRecords
import com.agentflow.mobile.ui.screens.UpdateStatusSection
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.add
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "ko-w320dp-h2400dp-xhdpi")
class AndroidCloseoutServerTest : WiringServerCase() {

    private companion object {
        const val HEAD_SHA = "deadbeef11112222333344445555666677778888"
        const val SIDE_ANSWER = "사이드 답: 모듈 경계를 먼저 나눠요."
        const val DELIVERED = "결제 모듈 경계를 먼저 나누기로 했어요."
    }

    private var updateFeed: String? = null
    private var afBinary: String? = null
    private var screen by mutableStateOf<@Composable () -> Unit>({})
    private var screenKey by mutableIntStateOf(0)

    private inner class Phone(scope: MobileScope) {
        val token = pairedToken(scope)
        val device = Device(token, scope.wire)
        val host = device.host
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        private val retrofit = NetworkModule.provideRetrofit(
            NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)),
            json,
        )
        val updates = UpdatesRepositoryImpl(hosts, NetworkModule.provideApiService(retrofit))
        val workspaceRepository = WorkspaceRepository(
            hosts,
            registry,
            NetworkModule.provideWorkspaceApi(retrofit),
            SessionExpiry(),
        ) { error("notes are not part of this test") }
        val workspace = WorkspaceViewModel(workspaceRepository, DevicePrefs(RuntimeEnvironment.getApplication()))
        val conversation = ProjectSessionViewModel(
            repository = device.sessions,
            hostRepository = InMemoryHostRepository(listOf(host), token),
        )
    }

    override fun startServer() {
        startDesk { root ->
            buildMap {
                put("PATH", "${File(root, "bin").absolutePath}:/usr/bin:/bin")
                afBinary?.let { put("AF_BIN", it) }
                put("AFDESK_TEST_GH_BIN", File(root, "bin/gh").absolutePath)
                updateFeed?.let { put("AFDESK_UPDATE_CHECK_URL", it) }
            }
        }
        executable("codex", "#!/bin/sh\nexit 1\n")
        executable("agy", "#!/bin/sh\nexit 1\n")
        executable(
            "claude",
            """
            #!/bin/sh
            root=${'$'}{0%/bin/*}
            case "${'$'}*" in *--no-session-persistence*) exit 0 ;; esac
            side=
            prev=
            for a in "${'$'}@"; do
              if [ "${'$'}prev" = --mcp-config ] && /usr/bin/grep -q afdesk_side_chat "${'$'}a" 2>/dev/null; then side=${'$'}a; fi
              prev=${'$'}a
            done
            IFS= read -r first || first=
            if [ -n "${'$'}side" ]; then
              /usr/bin/env > "${'$'}root/side.env"
              /bin/cp "${'$'}side" "${'$'}root/side-mcp.json"
              i=0; while [ ! -f "${'$'}root/release" ] && [ ${'$'}i -lt 600 ]; do /bin/sleep 0.1; i=${'$'}((i+1)); done
              printf '%s\n' '{"type":"result","subtype":"success","result":"$SIDE_ANSWER","session_id":"cl-side"}'
              exit 0
            fi
            case "${'$'}first" in
              *SHOW_CARD*) /bin/cat "${'$'}root/card.jsonl" ;;
              *RUN_TOOLS*) /bin/cat "${'$'}root/tools.jsonl" ;;
              *) printf '%s\n' '{"type":"result","subtype":"success","result":"done","session_id":"cl-closeout"}' ;;
            esac
            """.trimIndent() + "\n",
        )
        executable("gh", ghScript())
        writeCard()
        writeTools()
    }

    private fun enableAf() {
        val pinned = requireNotNull(System.getenv("AF_CLOSEOUT_AF_ROOT")) { "Missing AF_CLOSEOUT_AF_ROOT" }
        val state = File(root, "state")
        check(ProcessBuilder("/bin/cp", "-Rp", "$pinned/.", state.absolutePath).start().waitFor() == 0)
        val af = File(state, "install").listFiles().orEmpty().first().resolve("af").absolutePath
        val lock = File(state, "tools.lock.json")
        lock.writeText(lock.readText().replace(Regex("\"path\": \"[^\"]*/af\""), "\"path\": \"$af\""))
        afBinary = af
        restartDesk()
    }

    private fun installKit(work: File) {
        val process = ProcessBuilder(requireNotNull(afBinary), "install").directory(work).redirectErrorStream(true)
        process.environment().apply {
            put("AGENT_FLOW_STATE_ROOT", File(root, "state").absolutePath)
            put("HOME", File(root, "home").absolutePath)
            put("PATH", "${File(root, "bin").absolutePath}:/usr/bin:/bin")
        }
        val running = process.start()
        val output = running.inputStream.bufferedReader().readText()
        check(running.waitFor() == 0) { output }
        git(work, "add", "-A")
        if (git(work, "status", "--porcelain").isNotEmpty()) git(work, "commit", "-q", "-m", "kit")
    }

    private fun executable(name: String, body: String) {
        File(root, "bin/$name").apply {
            writeText(body)
            setExecutable(true)
        }
    }

    private fun ghScript(): String {
        val pr = """"number":7,"title":"결제 모듈 경계 나누기","state":"OPEN","isDraft":false,""" +
            """"url":"https://github.com/acme/demo/pull/7","headRefName":"feat/closeout","baseRefName":"main",""" +
            """"headRefOid":"$HEAD_SHA","statusCheckRollup":[{"name":"ci","status":"COMPLETED","conclusion":"SUCCESS"}],""" +
            """"author":{"login":"octocat"},"reviewDecision":"APPROVED","mergeable":"MERGEABLE",""" +
            """"createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-03T00:00:00Z","mergedAt":null,"closedAt":null"""
        return """
            #!/bin/sh
            root=${'$'}{0%/bin/*}
            echo "${'$'}@" >> "${'$'}root/gh.log"
            case "${'$'}1 ${'$'}2" in
              "api user") printf '%s\n' '{"login":"octocat"}' ;;
              "issue list") printf '%s\n' '[]' ;;
              "pr list") printf '%s\n' '[{$pr}]' ;;
              "pr view") printf '%s\n' '{$pr,"mergeStateStatus":"CLEAN","body":"","additions":1,"deletions":0,"changedFiles":1,"files":[],"reviews":[],"commits":[]}' ;;
              "pr merge") printf '%s\n' 'Merged pull request #7' ;;
              *) echo "unexpected args: ${'$'}@" >&2; exit 1 ;;
            esac
        """.trimIndent() + "\n"
    }

    private fun golden(): String =
        generateSequence(File(System.getProperty("user.dir") ?: ".").canonicalFile) { it.parentFile }
            .map { File(it, "design/fixtures/a2ui_v1_composable_golden.json") }
            .first { it.isFile }
            .readText()

    private fun cardExpress(): String = json.parseToJsonElement(golden()).jsonObject
        .getValue("composableCards").jsonArray
        .map { it.jsonObject }
        .first { it.text("id") == "comp-30-full-kitchen-sink-17-core" }
        .text("express")

    private fun assistant(session: String, block: JsonObject): JsonObject = buildJsonObject {
        put("type", "assistant")
        putJsonObject("message") {
            put("role", "assistant")
            putJsonArray("content") { add(block) }
        }
        put("session_id", session)
    }

    private fun result(session: String, text: String): JsonObject = buildJsonObject {
        put("type", "result")
        put("subtype", "success")
        put("result", text)
        put("session_id", session)
    }

    private fun writeCard() {
        val express = cardExpress()
        val text = buildJsonObject {
            put("type", "text")
            put("text", express)
        }
        File(root, "card.jsonl").writeText("${assistant("cl-card", text)}\n${result("cl-card", express)}\n")
    }

    private fun toolPair(id: String, name: String, input: Map<String, String>, output: String, failed: Boolean = false) =
        listOf(
            assistant(
                "cl-tools",
                buildJsonObject {
                    put("type", "tool_use")
                    put("id", id)
                    put("name", name)
                    putJsonObject("input") { input.forEach { (k, v) -> put(k, v) } }
                },
            ),
            buildJsonObject {
                put("type", "user")
                putJsonObject("message") {
                    put("role", "user")
                    putJsonArray("content") {
                        addJsonObject {
                            put("type", "tool_result")
                            put("tool_use_id", id)
                            put("content", output)
                            put("is_error", failed)
                        }
                    }
                }
                put("session_id", "cl-tools")
            },
        )

    private fun writeTools() {
        val lines = toolPair("toolu_1", "Bash", mapOf("command" to "echo hello-closeout"), "hello-closeout") +
            toolPair("toolu_2", "Bash", mapOf("command" to "cat local.json"), "{\n  \"password\": {\n    \"value\": \"plain-words\"") +
            toolPair("toolu_3", "Bash", mapOf("command" to "false"), "boom-closeout", failed = true) +
            toolPair("toolu_4", "Write", mapOf("file_path" to "notes/plan.md", "content" to "one\ntwo\n"), "ok") +
            result("cl-tools", "도구 실행을 마쳤어요.")
        File(root, "tools.jsonl").writeText(lines.joinToString("\n", postfix = "\n"))
    }

    private fun git(dir: File, vararg args: String): String {
        val process = ProcessBuilder(listOf("git", "-c", "user.name=wiring", "-c", "user.email=wiring@localhost") + args)
            .directory(dir).redirectErrorStream(true).start()
        val output = process.inputStream.bufferedReader().readText()
        check(process.waitFor() == 0) { output }
        return output.trim()
    }

    private class Seed(val work: File, val bare: File, val projectId: String, val sessionId: String)

    private fun seedProject(): Seed {
        val work = File(root, "shop").apply { mkdirs() }
        val bare = File(root, "origin.git").apply { mkdirs() }
        git(bare, "init", "-q", "--bare")
        git(work, "init", "-q", "-b", "main")
        git(work, "config", "user.name", "wiring")
        git(work, "config", "user.email", "wiring@localhost")
        File(work, "README.md").writeText("shop\n")
        git(work, "add", "README.md")
        git(work, "commit", "-q", "-m", "init")
        git(work, "remote", "add", "origin", bare.absolutePath)
        git(work, "push", "-q", "-u", "origin", "main")
        git(work, "checkout", "-q", "-b", "feat/closeout")
        git(work, "remote", "set-url", "origin", "https://github.com/acme/demo.git")
        git(work, "remote", "set-url", "--push", "origin", bare.absolutePath)
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"shop","source":{"type":"local","path":"${work.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${work.absolutePath}","projectId":"$projectId","title":"결제 정리"}""",
        ).text("sessionId")
        return Seed(work, bare, projectId, sessionId)
    }

    private fun busy(sessionId: String) =
        sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId' AND status IN ('running','starting','queued');") != "0"

    private fun sendAndWait(sessionId: String, text: String) {
        val before = sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId';").toInt()
        call("POST", "/api/sessions/$sessionId/messages", """{"input":{"text":"$text"}}""")
        await {
            sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId';").toInt() > before && !busy(sessionId)
        }
    }

    private fun status(method: String, path: String, token: String, body: String?): Int {
        val request = Request.Builder().url(desks.first().baseUrl.trimEnd('/') + path)
            .header("Authorization", "Bearer $token")
            .method(method, body?.toRequestBody("application/json".toMediaType()))
            .build()
        return OkHttpClient().newCall(request).execute().use { it.code }
    }

    private fun mount(dark: Boolean) = compose.setContent {
        AgentFlowTheme(darkTheme = dark) {
            Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) { key(screenKey) { screen() } }
        }
    }

    private fun show(content: @Composable () -> Unit) {
        screen = content
        screenKey++
        compose.waitForIdle()
    }

    private fun conversationScreen(phone: Phone): @Composable () -> Unit = {
        val state by phone.conversation.state.collectAsState()
        val vm = phone.conversation
        CompositionLocalProvider(LocalProviderDirectory provides providersOf(phone)) {
            ProjectSessionScreen(
                state = state,
                scope = phone.host.scope,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                onEditInput = vm::editInput,
                onSendMessage = {},
                onChoiceSelected = vm::submitChoice,
                onLoadModels = { Result.success(emptyList()) },
                onSelectModel = {},
                onRetry = {},
                onBack = {},
                sideChatAvailable = true,
                providerSupportsReadOnly = true,
                onOpenSideChat = vm::openSideChat,
                onCloseSideChat = vm::closeSideChat,
                onEditSideChatDraft = vm::editSideChatDraft,
                onSelectSideChat = vm::selectSideChat,
                onNewSideChatQuestion = vm::startNewSideChatQuestion,
                onSendSideChat = vm::sendSideChatQuestion,
                onInsertSideAnswer = vm::insertSideAnswerIntoParent,
            )
        }
    }

    private val directories = mutableMapOf<Phone, ProviderDirectory>()

    private fun providersOf(phone: Phone) = directories.getOrPut(phone) {
        runBlocking { phone.device.snapshots.fetchSnapshot().getOrThrow() }.providers
    }

    private fun exists(tag: String) = compose.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()

    private fun shows(text: String) = compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()

    private fun open(phone: Phone, sessionId: String) {
        phone.conversation.openSession(sessionId)
        await { phone.conversation.state.value.session != null && phone.conversation.state.value.messages.isNotEmpty() }
    }

    private fun updatesScreen(phone: Phone, refresh: Boolean): @Composable () -> Unit {
        val overview = runBlocking { phone.updates.loadOverview(refresh).getOrThrow() }
        return {
            Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
                UpdateStatusSection(
                    host = phone.host,
                    fallbackServerVersion = null,
                    updatesState = UpdatesUiState(overview = overview, activeScope = phone.host.scope),
                    onRefreshUpdates = {},
                )
            }
        }
    }

    @Test
    fun anUnsetUpdateAddressIsNeutralAndAFailingOneStaysAnError() {
        val phone = Phone(MobileScope.MOBILE_STANDARD)
        val unset = runBlocking { phone.updates.loadOverview(true).getOrThrow() }.serverUpdate
        assertEquals(false, unset?.checkConfigured)
        assertNull(unset?.checkError)
        mount(dark = false)
        show(updatesScreen(phone, refresh = false))
        compose.onNodeWithTag("update-server-unconfigured").assertExists()
        compose.onNodeWithTag("update-refresh-check-btn").assertDoesNotExist()

        updateFeed = "http://127.0.0.1:9/feed.json"
        restartDesk()
        val again = Phone(MobileScope.MOBILE_STANDARD)
        val failing = runBlocking { again.updates.loadOverview(true).getOrThrow() }.serverUpdate
        assertEquals(true, failing?.checkConfigured)
        assertNotNull(failing?.checkError)
        show(updatesScreen(again, refresh = false))
        compose.onNodeWithTag("update-server-unconfigured").assertDoesNotExist()
        compose.onNodeWithTag("update-refresh-check-btn").assertExists()
    }

    @Test
    fun aComposedCardFromTheRealServerIsFilledInAndItsReplyReachesTheSession() {
        val seed = seedProject()
        sendAndWait(seed.sessionId, "SHOW_CARD")
        val phone = Phone(MobileScope.MOBILE_STANDARD)
        open(phone, seed.sessionId)
        mount(dark = false)
        show(conversationScreen(phone))
        await { shows("17종 전체 조합") }
        while (exists("composed_next")) {
            if (exists("composed_option_app")) compose.onNodeWithTag("composed_option_app").performClick()
            compose.onNodeWithTag("composed_next").performScrollTo().performClick()
            compose.waitForIdle()
        }
        if (exists("composed_option_app")) compose.onNodeWithTag("composed_option_app").performClick()
        compose.onNodeWithText("제출하기").performScrollTo().performClick()
        fun sent() = sqlite(
            "SELECT COUNT(*) FROM items WHERE session_id = '${seed.sessionId}' AND kind = 'user_message' AND data LIKE '%17종 전체 조합%' AND data LIKE '%앱%';",
        )
        await { sent() == "1" }
        phone.conversation.closeSession()
    }

    @Test
    fun toolCallsFromTheRealServerAreShownAndHiddenOutputStaysHidden() {
        val seed = seedProject()
        sendAndWait(seed.sessionId, "RUN_TOOLS")
        val phone = Phone(MobileScope.MOBILE_STANDARD)
        val calls = runBlocking { phone.device.sessions.loadSession(seed.sessionId).getOrThrow() }
            .messages.flatMap { it.toolCalls }
        assertEquals(4, calls.size)
        assertEquals(listOf(false, true, false, false), calls.map { it.outputHidden })
        assertEquals(
            listOf(SessionToolStatus.SUCCEEDED, SessionToolStatus.SUCCEEDED, SessionToolStatus.FAILED, SessionToolStatus.SUCCEEDED),
            calls.map { it.status },
        )
        open(phone, seed.sessionId)
        mount(dark = false)
        show(conversationScreen(phone))
        await { exists("session_tool_output_hidden") }
        compose.onNodeWithText("비밀 값이 있을 수 있어 출력을 가렸어요.").assertExists()
        assertFalse(shows("plain-words"))
        assertFalse(shows("REDACTED"))
        phone.conversation.closeSession()
    }

    private fun deliverFromSideChat(phone: Phone, seed: Seed) {
        phone.conversation.openSideChat("모듈 경계를 어떻게 나눌까요?")
        phone.conversation.sendSideChatQuestion()
        val config = File(root, "side-mcp.json")
        await { config.isFile && config.length() > 0 }
        val server = json.parseToJsonElement(config.readText()).jsonObject
            .getValue("mcpServers").jsonObject.getValue("afdesk_side_chat").jsonObject
        val environment = File(root, "side.env").readLines().associate { it.substringBefore('=') to it.substringAfter('=') }
        val authorization = server.getValue("headers").jsonObject.getValue("Authorization").jsonPrimitive.content
            .replace(Regex("\\$\\{([A-Z0-9_]+)\\}")) { environment.getValue(it.groupValues[1]) }
        val body = buildJsonObject {
            put("jsonrpc", "2.0")
            put("id", 1)
            put("method", "tools/call")
            putJsonObject("params") {
                put("name", "deliver_to_parent")
                putJsonObject("arguments") { put("message", DELIVERED) }
            }
        }
        val request = Request.Builder().url(server.text("url"))
            .header("Authorization", authorization)
            .header("Accept", "application/json, text/event-stream")
            .post(body.toString().toRequestBody("application/json".toMediaType()))
            .build()
        val reply = OkHttpClient().newCall(request).execute().use { "${it.code} ${it.body?.string()}" }
        assertTrue(reply, reply.startsWith("200") && "\"isError\":true" !in reply)
        File(root, "release").writeText("")
        await {
            phone.conversation.state.value.sideChat.messages.any { it.displayContent.contains(SIDE_ANSWER) }
        }
        await {
            runBlocking { phone.device.sessions.loadSession(seed.sessionId).getOrThrow() }
                .messages.any { it.sideChatDelivery != null } && !busy(seed.sessionId)
        }
    }

    @Test
    fun aSideChatDeliveryIsLabelledAndAnAnswerGoesIntoTheParentBox() {
        val seed = seedProject()
        sendAndWait(seed.sessionId, "hello")
        val phone = Phone(MobileScope.MOBILE_STANDARD)
        open(phone, seed.sessionId)
        mount(dark = false)
        show(conversationScreen(phone))
        deliverFromSideChat(phone, seed)
        assertTrue(project(phone, seed).sessions.any { it.isSideChat })

        val answer = phone.conversation.state.value.sideChat.messages.last { it.displayContent.contains(SIDE_ANSWER) }
        await { exists("side-chat-insert-${answer.messageId}") }
        compose.onNodeWithTag("side-chat-insert-${answer.messageId}").performClick()
        await { phone.conversation.state.value.inputText.contains(SIDE_ANSWER) }
        assertFalse(phone.conversation.state.value.sideChat.isOpen)

        phone.conversation.openSession(seed.sessionId)
        await { phone.conversation.state.value.messages.any { it.sideChatDelivery != null } }
        val delivered = phone.conversation.state.value.messages.first { it.sideChatDelivery != null }
        assertEquals(DELIVERED, delivered.content)
        await { shows("사이드 챗에서 온 말") }
        assertFalse(shows("[From side chat"))
        phone.conversation.closeSession()
    }

    private fun project(phone: Phone, seed: Seed): RegisteredProject {
        var found: RegisteredProject? = null
        await {
            found = runBlocking { phone.device.snapshots.fetchSnapshot().getOrThrow() }
                .projects.firstOrNull { it.projectId == seed.projectId && it.sessions.isNotEmpty() }
            found != null
        }
        return requireNotNull(found)
    }

    private fun recordsScreen(phone: Phone, project: RegisteredProject): @Composable () -> Unit = {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
            SessionRecords(phone.host, project, phone.workspace)
        }
    }

    private fun flowsScreen(phone: Phone, projects: List<RegisteredProject>): @Composable () -> Unit = {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
            CodingFlowSection(phone.host, phone.workspace, projects)
        }
    }

    @Test
    fun theOwnerCommitsPushesSyncsAndMergesAgainstTheRealServer() {
        val seed = seedProject()
        File(seed.work, "pay.txt").writeText("boundary\n")
        val phone = Phone(MobileScope.MOBILE_STANDARD)
        mount(dark = false)
        show(recordsScreen(phone, project(phone, seed)))

        await { exists("git_commit_message") }
        compose.onNodeWithTag("git_commit_message").performScrollTo().performTextInput("closeout commit")
        compose.onNodeWithTag("git_commit").performScrollTo().performClick()
        await { shows("커밋했어요.") }
        assertEquals("closeout commit", git(seed.work, "log", "-1", "--format=%s"))

        await { exists("git_push") }
        compose.onNodeWithTag("git_push").performScrollTo().performClick()
        await { shows("푸시했어요.") }
        assertEquals(git(seed.work, "rev-parse", "HEAD"), git(seed.bare, "rev-parse", "feat/closeout"))

        compose.onNodeWithTag("git_pr_sync").performScrollTo().performClick()
        await { exists("git_pr_7") }
        compose.onNodeWithText("보기").performScrollTo().performClick()
        await { exists("git_merge") }
        compose.onNodeWithTag("git_merge").performScrollTo().performClick()
        compose.waitForIdle()
        assertFalse("pr merge" in File(root, "gh.log").readText())
        compose.onNodeWithTag("git_merge").performScrollTo().performClick()
        await { shows("병합했어요.") }
        assertTrue(
            File(root, "gh.log").readText(),
            "pr merge 7 --repo acme/demo --squash --match-head-commit $HEAD_SHA" in File(root, "gh.log").readText(),
        )
        await { shows("열린 PR이 없습니다.") }
    }

    @Test
    fun theOwnerCopiesAFlowAndStartsItAgainstTheRealServer() {
        enableAf()
        val seed = seedProject()
        installKit(seed.work)
        val aside = File(root, "aside").apply { mkdirs() }
        git(aside, "init", "-q", "-b", "main")
        git(aside, "-c", "user.name=wiring", "-c", "user.email=wiring@localhost", "commit", "-q", "--allow-empty", "-m", "init")
        listOf(aside, seed.work).forEach { call("POST", "/api/af/project-add", """{"path":"${it.absolutePath}"}""") }
        val phone = Phone(MobileScope.MOBILE_STANDARD)
        val projects = runBlocking { phone.device.snapshots.fetchSnapshot().getOrThrow() }.projects
        val shop = projects.single { it.name == "shop" }
        val other = projects.single { it.name != "shop" }
        val flows = runBlocking { phone.workspace.codingFlows(phone.host, shop.projectId).getOrThrow() }
        val builtin = flows.first { it.readOnly && it.cloneable && it.valid && it.yaml.isNotBlank() }
        mount(dark = false)
        show(flowsScreen(phone, listOf(other, shop)))

        await { shows(shop.name) }
        compose.onNodeWithText(shop.name).performScrollTo().performClick()
        await { shows(builtin.label) }
        compose.onAllNodesWithText(builtin.label).onFirst().performScrollTo().performClick()
        await { exists("coding_flow_edit") }
        compose.onNodeWithTag("coding_flow_edit").performScrollTo().performClick()
        compose.onNodeWithTag("coding_flow_copy_id").performTextReplacement("closeout-flow")
        compose.onNodeWithText("저장").performClick()
        await { shows("작업 흐름을 저장했어요.") || exists("coding_flow_error") }
        assertFalse(exists("coding_flow_error"))
        val saved = runBlocking { phone.workspace.codingFlows(phone.host, shop.projectId).getOrThrow() }
            .first { it.id == "closeout-flow" }
        assertFalse(saved.readOnly)
        git(seed.work, "add", "-A")
        if (git(seed.work, "status", "--porcelain").isNotEmpty()) git(seed.work, "commit", "-q", "-m", "flow")

        await { shows(saved.label) }
        compose.onAllNodes(hasText(builtin.label)).onFirst().performScrollTo().performClick()
        await { shows("이 흐름으로 시작") }
        compose.onNodeWithText("이 흐름으로 시작").performClick()
        compose.onNode(hasTestTag("coding_flow_title") and hasSetTextAction()).performTextInput("결제 경계")
        compose.onNode(hasTestTag("coding_flow_task") and hasSetTextAction()).performTextInput("모듈 경계를 나눠 주세요")
        compose.onNodeWithText("작업 시작").performClick()
        await { shows("작업을 시작했어요.") || exists("coding_flow_error") }
        assertFalse(exists("coding_flow_error"))
        assertTrue(File(root, "state/worktrees").walkTopDown().maxDepth(2).any { it.name.startsWith("int-") })
    }

    @Test
    fun aReadOnlyPhoneSeesNoWriteControlsAndTheServerRefusesEveryWrite() {
        val seed = seedProject()
        sendAndWait(seed.sessionId, "SHOW_CARD")
        File(seed.work, "pay.txt").writeText("boundary\n")
        val head = git(seed.work, "rev-parse", "HEAD")
        val phone = Phone(MobileScope.MOBILE_READONLY)
        open(phone, seed.sessionId)
        mount(dark = false)
        show(conversationScreen(phone))
        await { shows("17종 전체 조합") }
        while (exists("composed_next")) {
            compose.onNodeWithTag("composed_next").performScrollTo().performClick()
            compose.waitForIdle()
        }
        compose.onNodeWithText("제출하기").assertIsNotEnabled()
        phone.conversation.closeSession()

        show(recordsScreen(phone, project(phone, seed)))
        await { shows("읽기 전용 연결") }
        listOf("git_commit", "git_push", "git_pr_sync", "git_merge").forEach { assertFalse(it, exists(it)) }
        show(flowsScreen(phone, listOf(project(phone, seed))))
        await { shows("이 연결에서는 작업 흐름을 시작하거나 편집할 수 없어요.") }

        val blocked = runBlocking {
            phone.workspace.deliver(phone.host, DeliveryAction.Commit(seed.sessionId, "no"))
        }
        assertTrue(blocked.isFailure)
        val id = seed.projectId
        val writes = listOf(
            Triple("POST", "/api/sessions/${seed.sessionId}/git/commit", """{"message":"no"}"""),
            Triple("POST", "/api/sessions/${seed.sessionId}/git/push", "{}"),
            Triple("POST", "/api/projects/$id/github/sync", "{}"),
            Triple("POST", "/api/prs/$id:7/merge", """{"method":"squash","sha":"$HEAD_SHA"}"""),
            Triple("PUT", "/api/af/compositions/closeout-flow", """{"project":"$id","yaml":"x"}"""),
            Triple("POST", "/api/af/start", """{"project":"$id","title":"no","task":"no"}"""),
            Triple("POST", "/api/sessions/${seed.sessionId}/messages", """{"input":{"text":"no"}}"""),
        )
        writes.forEach { (method, path, body) ->
            assertEquals("$method $path", 403, status(method, path, phone.token, body))
        }
        assertEquals(head, git(seed.work, "rev-parse", "HEAD"))
        assertFalse(File(root, "gh.log").let { it.exists() && "pr merge" in it.readText() })
    }
}
