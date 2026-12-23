package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.data.repository.EmptyProjectRepositoryImpl
import com.agentflow.mobile.domain.repository.EmptyProjectOutcome
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.unusedWorkspace
import com.agentflow.mobile.viewmodel.EmptyProjectViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import java.nio.file.Files
import java.util.concurrent.TimeUnit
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
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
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
class EmptyProjectServerTest {
    @get:Rule
    val compose = createComposeRule()

    private val json = NetworkModule.provideJson()
    private val admin = OkHttpClient()
    private val installToken = "af2882_android_live_token_0123456789abcdef0123456789"
    private lateinit var root: File
    private lateinit var process: Process
    private lateinit var baseUrl: String

    private val af = """
        #!/bin/sh
        set -eu
        ROOT="__ROOT__"
        case "@1" in
          host) echo 11111111-1111-4111-8111-111111111111 ;;
          state-root) printf '{"resolved":"%s"}\n' "@AGENT_FLOW_STATE_ROOT" ;;
          status)
            rows=""
            [ ! -f "@ROOT/rows" ] || rows=@(cat "@ROOT/rows")
            printf '{"schema":"af-board/1","state_root":"%s","projects":[%s]}\n' "@AGENT_FLOW_STATE_ROOT" "@rows" ;;
          project)
            [ "@2" = add ] || exit 0
            name=@(basename "@3")
            if [ "@name" = refused ]; then echo 'af: refused by test' >&2; exit 2; fi
            echo "@3" >> "@ROOT/added"
            [ ! -f "@ROOT/rows" ] || printf ',' >> "@ROOT/rows"
            printf '{"id":"made-project","path":"%s","board":{"cards":[],"runs":[]}}' "@3" >> "@ROOT/rows"
            printf '{"project":{"id":"made-project","path":"%s"}}\n' "@3" ;;
          *) echo '{"ok":true}' ;;
        esac
    """.trimIndent()

    private inner class Phone(token: String) {
        val host = HostProfile(
            id = "live-2882",
            displayName = "Live Desk",
            baseUrl = baseUrl,
            scope = MobileScope.MOBILE_STANDARD.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val registry = ActiveHostRegistry().apply { update(baseUrl, token, host.id, host.pairedAtEpochMs) }
        private val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        private val snapshots = DeskSnapshotRepositoryImpl(hosts, NetworkModule.provideApiService(retrofit))
        val projects = EmptyProjectRepositoryImpl(
            hosts,
            registry,
            NetworkModule.provideEmptyProjectApi(retrofit),
            NetworkModule.provideBotParityApi(retrofit),
            SessionExpiry(),
            json,
        )

        fun snapshot(): DeskSnapshot = runBlocking { snapshots.fetchSnapshot().getOrThrow() }

        fun create(name: String): EmptyProjectOutcome = runBlocking { projects.create(host, name) }
    }

    private fun call(path: String, body: String, token: String? = installToken): JsonObject {
        val request = Request.Builder().url(baseUrl.trimEnd('/') + path)
            .post(body.toRequestBody("application/json".toMediaType()))
        token?.let { request.header("Authorization", "Bearer $it") }
        admin.newCall(request.build()).execute().use { response ->
            val raw = response.body?.string().orEmpty()
            require(response.isSuccessful) { "$path failed (${response.code}): $raw" }
            return json.parseToJsonElement(raw).jsonObject
        }
    }

    private fun JsonObject.text(key: String) = getValue(key).jsonPrimitive.content

    private fun pair(scope: MobileScope, projectIds: String = "[]"): Phone {
        val issued = call(
            "/api/network/mobile-pair",
            """{"scope":"${scope.wire}","allowLoopback":true,"projectIds":$projectIds}""",
        )
        return Phone(
            call(
                "/api/auth/pair/exchange",
                """{"code":"${issued.text("code")}","deviceName":"empty-project","platform":"android","scope":"${scope.wire}","env":"${issued.text("environmentId")}"}""",
                token = null,
            ).text("sessionToken"),
        )
    }

    private fun await(condition: () -> Boolean) = compose.waitUntil(60_000) {
        compose.waitForIdle()
        condition()
    }

    @Before
    fun startServer() {
        val bin = File(requireNotNull(System.getenv("AF_DESK_SERVER_BIN")) { "Missing required env var: AF_DESK_SERVER_BIN" })
        require(bin.canExecute()) { "Executable af-desk-server not found at $bin" }
        root = Files.createTempDirectory("af-2882-android-server-").toFile()
        listOf("lock", "data", "state", "home", "bin").forEach { File(root, it).mkdirs() }
        val afFile = File(root, "bin/af").apply {
            writeText(af.replace('@', '$').replace("__ROOT__", root.absolutePath) + "\n")
            setExecutable(true)
        }
        File(root, "data/tools.lock.json").writeText("""{"schema":1,"af":{"path":"${afFile.absolutePath}"}}""")
        val migrations = generateSequence(File(System.getProperty("user.dir") ?: ".").canonicalFile) { it.parentFile }
            .map { File(it, "server-rs/crates/af-desk-db/migrations") }
            .first { it.isDirectory }
        process = ProcessBuilder(
            bin.absolutePath,
            "--host", "127.0.0.1",
            "--port", "0",
            "--attach-port", "0",
            "--lock-home", File(root, "lock").absolutePath,
            "--data-dir", File(root, "data").absolutePath,
            "--migrations-dir", migrations.absolutePath,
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
        baseUrl = json.parseToJsonElement(ready).jsonObject.text("url")
        call("/api/setup/complete", "{}")
    }

    @After
    fun stopServer() {
        if (::process.isInitialized) {
            process.destroy()
            if (!process.waitFor(10, TimeUnit.SECONDS)) process.destroyForcibly().waitFor()
        }
        if (::root.isInitialized) root.deleteRecursively()
    }

    @Test
    fun aNameTypedOnTheScreenBecomesAListedProjectAndTheSameNameIsRefused() {
        val phone = pair(MobileScope.MOBILE_STANDARD)
        val model = EmptyProjectViewModel(phone.projects).apply { bind(phone.host) }
        val workspace = WorkspaceViewModel(unusedWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        var snapshot by mutableStateOf(phone.snapshot())
        var selected by mutableStateOf<String?>(null)
        assertFalse(snapshot.projects.any { it.projectId == "made-project" })
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                WorkspaceScreen(
                    host = phone.host,
                    snapshot = snapshot,
                    splitProjects = false,
                    selected = selected,
                    onSelectProject = { selected = it },
                    online = true,
                    scope = phone.host.scope,
                    workspace = workspace,
                    onRefresh = { snapshot = phone.snapshot() },
                    onSearch = {},
                    onRequest = {},
                    onSession = { _, _ -> },
                    onEvidence = {},
                    onModels = { Result.success(emptyList()) },
                    onBack = {},
                    onOpenDrawer = {},
                    onAllWork = {},
                    emptyProject = model,
                )
            }
        }
        fun submit(name: String) {
            compose.onNodeWithText("프로젝트 추가").performClick()
            compose.onNodeWithText("빈 프로젝트").performClick()
            compose.onNodeWithTag("empty-project-name").performTextInput(name)
            compose.onNodeWithTag("empty-project-create").performClick()
        }
        compose.onNodeWithText("필터 및 작업").performClick()

        submit(" 봄 모집 ")
        await { selected != null }

        assertEquals("made-project", selected)
        assertEquals(listOf("봄 모집"), snapshot.projects.filter { it.projectId == selected }.map { it.name })
        assertTrue(File(root, "data/projects/봄 모집/.git").isDirectory)

        compose.runOnIdle { selected = null }
        submit("봄 모집")
        await { compose.onAllNodesWithTag("empty-project-refused").fetchSemanticsNodes().isNotEmpty() }

        compose.onNodeWithText("이미 있어요", substring = true).performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("empty-project-name").assertTextContains("봄 모집")
        assertNull(selected)
        assertEquals(1, File(root, "added").readLines().size)
    }

    @Test
    fun theServerExplainsEveryRefusalAndMakesNothing() {
        val owner = pair(MobileScope.MOBILE_STANDARD)
        assertEquals(EmptyProjectOutcome.Created("made-project"), owner.create("봄 모집"))
        val listed = owner.snapshot().projects.map { it.projectId }
        assertEquals(EmptyProjectOutcome.Refused("af: refused by test"), owner.create("refused"))
        val expected = listOf(
            Triple(owner, "a/b", "이름"),
            Triple(pair(MobileScope.MOBILE_READONLY), "denied", "권한이 없어요"),
            Triple(pair(MobileScope.MOBILE_STANDARD, """["made-project"]"""), "denied", "정해진 프로젝트만"),
        )
        for ((phone, name, words) in expected) {
            val outcome = phone.create(name)
            assertTrue("$name $outcome", outcome is EmptyProjectOutcome.Refused && outcome.reason.contains(words))
        }
        assertFalse(File(root, "data/projects/denied").exists())
        assertEquals(listed, owner.snapshot().projects.map { it.projectId })
    }
}
