package com.agentflow.mobile.e2e

import androidx.compose.ui.test.junit4.v2.createComposeRule
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.repository.BotBrowserRepositoryImpl
import com.agentflow.mobile.data.repository.BotOperationsRepositoryImpl
import com.agentflow.mobile.data.repository.BotParityRepositoryImpl
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.data.repository.EvidenceRepositoryImpl
import com.agentflow.mobile.data.repository.PersonalAssistRepositoryImpl
import com.agentflow.mobile.data.repository.PmWorkTasksRepositoryImpl
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
import com.agentflow.mobile.data.repository.RoomOutbox
import com.agentflow.mobile.data.repository.RoomRepositoryImpl
import com.agentflow.mobile.data.repository.SessionDetailCache
import com.agentflow.mobile.data.repository.SessionOverviewRepositoryImpl
import com.agentflow.mobile.data.repository.SessionParityRepositoryImpl
import com.agentflow.mobile.data.repository.SwarmBatchRepositoryImpl
import com.agentflow.mobile.data.repository.UpdatesRepositoryImpl
import com.agentflow.mobile.data.repository.UsageRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceNotes
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.io.File
import java.net.URI
import java.nio.file.Files
import java.security.Security
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.After
import org.junit.Before
import org.junit.Rule
import org.robolectric.RuntimeEnvironment

abstract class WiringServerCase {
    @get:Rule
    val compose = createComposeRule()

    protected val json = NetworkModule.provideJson()
    private val admin = OkHttpClient.Builder().readTimeout(40, TimeUnit.SECONDS).build()
    private val installToken = "af2559_android_live_token_0123456789abcdef0123456789"
    protected val desks = mutableListOf<LiveDesk>()
    protected val root get() = desks.first().root
    private val baseUrl get() = desks.first().baseUrl

    protected class LiveDesk(
        val root: File,
        val process: Process,
        val baseUrl: String,
        val extraEnv: (File) -> Map<String, String> = { emptyMap() },
    )

    protected inner class Device(token: String, profileScope: String) {
        val host = HostProfile(
            id = "live-2559",
            displayName = "Live Desk",
            baseUrl = baseUrl,
            scope = profileScope,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        val hosts: com.agentflow.mobile.domain.repository.HostConnectionRepository = InMemoryHostRepository(listOf(host), token)
        val expiry = SessionExpiry()
        private val registry = ActiveHostRegistry().apply { update(baseUrl, token, host.id, host.pairedAtEpochMs) }
        val answered = CopyOnWriteArrayList<String>()
        private val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)).newBuilder()
            .addNetworkInterceptor { chain ->
                chain.proceed(chain.request()).also { answered += "${it.code} ${it.request.url.encodedPath}" }
            }
            .build()
        private val retrofit = NetworkModule.provideRetrofit(http, json)
        private val api = NetworkModule.provideApiService(retrofit)
        val snapshots = DeskSnapshotRepositoryImpl(hosts, api)
        val sessions = ProjectSessionRepositoryImpl(
            hosts,
            api,
            NetworkModule.provideWorktreeConflictApi(retrofit),
            SessionDetailCache(registry),
        )
        val evidence = EvidenceRepositoryImpl(hosts, api)
        val realtime = DeskRealtimeRepositoryImpl(hosts, DeskRealtimeClient(http), registry, expiry)
        val bots = BotParityRepositoryImpl(hosts, registry, NetworkModule.provideBotParityApi(retrofit), expiry, json)
        val botOps = BotOperationsRepositoryImpl(hosts, api)
        val updates = UpdatesRepositoryImpl(hosts, api)
        val workspace = WorkspaceRepository(
            hosts,
            registry,
            NetworkModule.provideWorkspaceApi(retrofit),
            expiry,
            object : dagger.Lazy<WorkspaceNotes> {
                override fun get(): WorkspaceNotes = error("unused")
            },
        )
        val browser = BotBrowserRepositoryImpl(hosts, api)
        val parity = SessionParityRepositoryImpl(hosts, registry, NetworkModule.provideBotParityApi(retrofit), expiry, json)
        val usage = UsageRepositoryImpl(hosts, api, registry)
        val personal = PersonalAssistRepositoryImpl(hosts, registry, expiry, NetworkModule.providePersonalAssistApi(retrofit))
        val pmWorkTasks = PmWorkTasksRepositoryImpl(
            hosts,
            NetworkModule.providePmWorkTasksApi(retrofit),
            NetworkModule.provideBotParityApi(retrofit),
            registry,
            expiry,
        )
        val swarmBatches = SwarmBatchRepositoryImpl(
            hosts,
            NetworkModule.provideSwarmBatchApi(retrofit),
            registry,
            expiry,
        )
        val overview = SessionOverviewRepositoryImpl(
            hosts,
            api,
            WorkspaceRepository(
                hosts,
                registry,
                NetworkModule.provideWorkspaceApi(retrofit),
                expiry,
                object : dagger.Lazy<WorkspaceNotes> {
                    override fun get(): WorkspaceNotes = error("unused")
                },
            ),
            registry,
            expiry,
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

    protected fun call(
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

    protected fun JsonObject.text(key: String) = getValue(key).jsonPrimitive.content

    protected fun exchange(scope: MobileScope): JsonObject {
        val issued = call("POST", "/api/network/mobile-pair", """{"scope":"${scope.wire}","allowLoopback":true}""")
        return call(
            "POST",
            "/api/auth/pair/exchange",
            """{"code":"${issued.text("code")}","deviceName":"wiring","platform":"android","scope":"${scope.wire}","env":"${issued.text("environmentId")}"}""",
            token = null,
        )
    }

    protected fun pairedToken(scope: MobileScope): String = exchange(scope).text("sessionToken")

    protected fun await(condition: () -> Boolean) = compose.waitUntil(30_000) {
        compose.waitForIdle()
        condition()
    }

    protected fun waitForFile(name: String) {
        val file = File(root, name)
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(20)
        while (!file.exists()) {
            check(System.nanoTime() < deadline) { "$name was never written" }
            Thread.sleep(50)
        }
    }

    @Before
    open fun startServer() {
        startDesk()
    }

    protected fun startDesk(extraEnv: (File) -> Map<String, String> = { emptyMap() }): LiveDesk {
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
        return launch(root, 0, extraEnv).also { desks += it }
    }

    protected fun restartDesk() {
        val desk = desks.first()
        stop(desk.process)
        desks[0] = launch(desk.root, URI(desk.baseUrl).port, desk.extraEnv)
    }

    private fun launch(root: File, port: Int, extraEnv: (File) -> Map<String, String> = { emptyMap() }): LiveDesk {
        val bin = File(requireNotNull(System.getenv("AF_DESK_SERVER_BIN")) { "Missing required env var: AF_DESK_SERVER_BIN" })
        require(bin.canExecute()) { "Executable af-desk-server not found at $bin" }
        val process = ProcessBuilder(
            bin.absolutePath,
            "--host", "127.0.0.1",
            "--port", "$port",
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
            environment() += extraEnv(root)
        }.start()
        val ready = process.inputStream.bufferedReader().readLine()
            ?: error("af-desk-server exited early: ${File(root, "server.stderr.log").readText()}")
        return LiveDesk(root, process, json.parseToJsonElement(ready).jsonObject.text("url"), extraEnv)
    }

    private fun stop(process: Process) {
        process.destroy()
        if (!process.waitFor(10, TimeUnit.SECONDS)) process.destroyForcibly().waitFor()
    }

    @After
    fun stopServer() {
        Security.removeProvider(SoftwareAndroidKeyStore.name)
        desks.forEach { desk ->
            stop(desk.process)
            desk.root.deleteRecursively()
        }
    }

    protected fun createSession(title: String, desk: LiveDesk = desks.first()): String = call(
        "POST",
        "/api/sessions",
        """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${File(desk.root, "work").absolutePath}","title":"$title"}""",
        desk = desk,
    ).text("sessionId")

    protected fun sqlite(sql: String): String {
        val process = ProcessBuilder("sqlite3", "-bail", File(root, "data/agentflow.db").absolutePath).redirectErrorStream(true).start()
        process.outputStream.bufferedWriter().use { it.write(".timeout 10000\n$sql\n") }
        val output = process.inputStream.bufferedReader().readText()
        check(process.waitFor() == 0) { output }
        return output.trim()
    }
}
