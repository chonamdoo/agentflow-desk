package com.agentflow.mobile.e2e

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.WorkflowRunStatus
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.BotOperationsRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.FlowBrowser
import com.agentflow.mobile.ui.screens.WorkflowRunCard
import com.agentflow.mobile.ui.screens.workflowRunProgressLabel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1000dp-xhdpi")
class WorkflowDelegationServerTest {
    @get:Rule
    val compose = createComposeRule()

    private val json = NetworkModule.provideJson()

    private class LiveHostRepo(initial: HostProfile, private val token: String) : HostConnectionRepository {
        override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(initial))
        override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(initial)
        override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(
            VpnTransportState(
                vpnInterfaceActive = true,
                hasValidatedInternet = true,
                activeTransportLabel = "LAN",
            ),
        )
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> = error("unused")
        override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult = error("unused")
        override suspend fun activeBearerToken(): String? = token
        override suspend fun signOutActiveDevice(): Result<Unit> = error("unused")
        override suspend fun previewHost(baseUrl: String): HostPreview = error("unused")
    }

    private fun migrationsDir(): File {
        var cursor: File? = File(System.getProperty("user.dir") ?: ".").canonicalFile
        while (cursor != null) {
            File(cursor, "server-rs/crates/af-desk-db/migrations").takeIf { it.isDirectory }?.let { return it }
            cursor = cursor.parentFile
        }
        error("server-rs/crates/af-desk-db/migrations not found above ${System.getProperty("user.dir")}")
    }

    private fun call(
        client: OkHttpClient,
        baseUrl: String,
        token: String,
        method: String,
        path: String,
        body: String? = null,
    ): Pair<Int, JsonObject> {
        val reqBuilder = Request.Builder()
            .url(baseUrl.trimEnd('/') + path)
            .header("Authorization", "Bearer $token")
        if (body != null) {
            reqBuilder.method(method, body.toRequestBody("application/json".toMediaType()))
        } else {
            reqBuilder.method(method, null)
        }
        client.newCall(reqBuilder.build()).execute().use { resp ->
            val raw = resp.body?.string().orEmpty().ifBlank { "{}" }
            return resp.code to json.parseToJsonElement(raw).jsonObject
        }
    }

    private fun createFakeAfCli(dir: File, worktreePath: String): File {
        val script = File(dir, "af-fake.sh")
        val content = listOf(
            "#!/bin/sh",
            "set -eu",
            "cmd=\"\${1:-}\"",
            "case \"\$cmd\" in",
            "  host)",
            "    printf '%s\\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'",
            "    exit 0",
            "    ;;",
            "  state-root)",
            "    exit 1",
            "    ;;",
            "  start)",
            "    printf '%s\\n' '{\"run\":\"af_run_live_2339\",\"branch\":\"main\",\"worktree\":\"$worktreePath\"}'",
            "    exit 0",
            "    ;;",
            "  status)",
            "    printf '%s\\n' '{\"project\":{\"id\":\"demo\"},\"runs\":[{\"run\":\"af_run_live_2339\",\"desired\":\"live\"}]}'",
            "    exit 0",
            "    ;;",
            "  *)",
            "    printf '%s\\n' '{\"ok\":true}'",
            "    exit 0",
            "    ;;",
            "esac",
        ).joinToString("\n") + "\n"
        script.writeText(content)
        script.setExecutable(true)
        return script
    }

    private fun initTempGitRepo(dir: File): File {
        val repo = File(dir, "repo").apply { mkdirs() }
        File(repo, "README.md").writeText("demo\n")
        fun git(vararg args: String) {
            val proc = ProcessBuilder(listOf("git") + args)
                .directory(repo)
                .redirectErrorStream(true)
                .start()
            val out = proc.inputStream.bufferedReader().readText()
            require(proc.waitFor() == 0) { "git ${args.joinToString(" ")} failed: $out" }
        }
        git("init")
        git("config", "user.email", "test@example.com")
        git("config", "user.name", "Test User")
        git("add", "README.md")
        git("commit", "-m", "init")
        return repo
    }

    @Test
    fun realServerDelegateAfApprovalTransitionsFromWaitingHandoffToRunningDelegationAndRendersUi() {
        val binPath = requireNotNull(System.getenv("AF_DESK_SERVER_BIN")?.trim()?.takeIf { it.isNotEmpty() }) {
            "Missing required env var: AF_DESK_SERVER_BIN"
        }
        val bin = File(binPath)
        require(bin.isFile && bin.canExecute()) { "Executable af-desk-server not found at $binPath" }

        val root = Files.createTempDirectory("af-2339-android-server-").toFile()
        val lock = File(root, "lock").apply { mkdirs() }
        val data = File(root, "data").apply { mkdirs() }
        val stderrFile = File(root, "server.stderr.log")
        val repo = initTempGitRepo(root)
        val fakeAf = createFakeAfCli(root, repo.absolutePath)
        val installToken = "af2339_android_live_token_0123456789abcdef0123456789"

        val process = ProcessBuilder(
            bin.absolutePath,
            "--host", "127.0.0.1",
            "--port", "0",
            "--attach-port", "0",
            "--lock-home", lock.absolutePath,
            "--data-dir", data.absolutePath,
            "--migrations-dir", migrationsDir().absolutePath,
        ).apply {
            redirectError(stderrFile)
            environment()["AFDESK_TOKEN"] = installToken
            environment()["AFDESK_HOME"] = root.absolutePath
            environment()["AFDESK_LOCK_HOME"] = lock.absolutePath
            environment()["AF_BIN"] = fakeAf.absolutePath
        }.start()

        val admin = OkHttpClient()
        try {
            val readyLine = process.inputStream.bufferedReader().readLine()
                ?: error("af-desk-server exited early: ${stderrFile.takeIf { it.isFile }?.readText().orEmpty()}")
            val ready = json.parseToJsonElement(readyLine).jsonObject
            val baseUrl = ready["url"]?.jsonPrimitive?.content ?: error("missing url: $ready")

            val (projStatus, projBody) = call(
                admin, baseUrl, installToken, "POST", "/api/projects",
                """{"name":"delegation-demo","source":{"type":"local","path":"${repo.absolutePath}"}}""",
            )
            require(projStatus in 200..201) { "create project failed ($projStatus): $projBody" }
            val projectId = projBody["project"]?.jsonObject?.get("id")?.jsonPrimitive?.content
                ?: error("missing project id: $projBody")

            val (botStatus, botBody) = call(
                admin, baseUrl, installToken, "POST", "/api/bots",
                """{"slug":"coder-2339","displayName":"코딩 봇","kind":"specialist","role":"coder","autonomyLevel":2}""",
            )
            require(botStatus == 201) { "create bot failed ($botStatus): $botBody" }
            val botId = botBody["bot"]?.jsonObject?.get("botId")?.jsonPrimitive?.content
                ?: error("missing botId: $botBody")

            val (wfStatus, wfBody) = call(
                admin, baseUrl, installToken, "POST", "/api/bots/$botId/workflows",
                """{"name":"실서버 위임 흐름","trigger":{"type":"manual"},"steps":[{"kind":"delegate_af","stepName":"code_step","repoId":"$projectId","taskSummary":"Verify Android delegation progress","outputKey":"af_out"}]}""",
            )
            require(wfStatus == 201) { "create workflow failed ($wfStatus): $wfBody" }
            val workflowId = wfBody["workflow"]?.jsonObject?.get("workflowId")?.jsonPrimitive?.content
                ?: error("missing workflowId: $wfBody")

            val (runStatus, runBody) = call(
                admin, baseUrl, installToken, "POST", "/api/bots/$botId/workflows/$workflowId/run",
                """{"dryRun":false}""",
            )
            require(runStatus in 200..201) { "start workflow run failed ($runStatus): $runBody" }

            val host = HostProfile(
                id = "live-2339",
                displayName = "Live Desk",
                baseUrl = baseUrl,
                scope = MobileScope.MOBILE_STANDARD.wire,
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                isActive = true,
                pairedAtEpochMs = System.currentTimeMillis(),
            )
            val hostRepo = LiveHostRepo(host, installToken)
            val registry = ActiveHostRegistry().apply {
                update(baseUrl, installToken, host.id, host.pairedAtEpochMs)
            }
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val retrofit = NetworkModule.provideRetrofit(okHttp, json)
            val workspaceApi = NetworkModule.provideWorkspaceApi(retrofit)
            val apiService = NetworkModule.provideApiService(retrofit)
            val workspaceRepo = WorkspaceRepository(hostRepo, registry, workspaceApi, SessionExpiry()) {
                error("unused")
            }
            val botOps = BotOperationsRepositoryImpl(hostRepo, apiService)

            val initialRuns = runBlocking { workspaceRepo.flowRuns(host).getOrThrow() }
            assertEquals(1, initialRuns.size)
            val waitingRun = initialRuns.single()
            assertEquals(WorkflowRunStatus.WAITING_HANDOFF, waitingRun.status)
            assertEquals("승인 대기", workflowRunProgressLabel(waitingRun))

            val detailBefore = runBlocking { botOps.loadBotDetail(botId).getOrThrow() }
            val handoffId = detailBefore.workflows.single().pendingHandoff?.handoffId
            assertNotNull("Expected pending handoff for WAITING_HANDOFF run", handoffId)

            val approvedRun = runBlocking {
                botOps.completeWorkflowHandoff(waitingRun.workflowRunId, handoffId!!, approved = true).getOrThrow()
            }
            assertEquals(WorkflowRunStatus.RUNNING, approvedRun.status)
            assertEquals(0, approvedRun.completedSteps)
            assertNotNull("Expected delegation progress after delegate_af approval", approvedRun.delegation)
            val approvedLabel = workflowRunProgressLabel(approvedRun)
            assertTrue(
                "Expected active delegation label, got '$approvedLabel'",
                approvedLabel == "코딩 위임 제출 준비" || approvedLabel == "코딩 실행 중",
            )

            val runsAfter = runBlocking { workspaceRepo.flowRuns(host).getOrThrow() }
            assertEquals(1, runsAfter.size)
            val liveRun = runsAfter.single()
            assertEquals(WorkflowRunStatus.RUNNING, liveRun.status)
            assertNotNull(liveRun.delegation)
            val liveLabel = workflowRunProgressLabel(liveRun)
            assertTrue(
                "Expected live delegation label, got '$liveLabel'",
                liveLabel == "코딩 위임 제출 준비" || liveLabel == "코딩 실행 중",
            )

            val viewModel = WorkspaceViewModel(workspaceRepo, DevicePrefs(RuntimeEnvironment.getApplication()))
            val bots = listOf(
                BotSummary(
                    botId = botId,
                    slug = "coder-2339",
                    displayName = "코딩 봇",
                    role = "coder",
                    cardState = CardState.WORKING,
                    characterState = BotCharacterState.IDLE,
                    hueSlot = AgentHueSlot.SLOT_1,
                    policyEpoch = 1,
                ),
            )

            compose.setContent {
                AgentFlowTheme {
                    Surface(modifier = Modifier.fillMaxSize()) {
                        Column {
                            WorkflowRunCard(
                                run = liveRun,
                                canResolve = false,
                                isBusy = false,
                                scope = MobileScope.MOBILE_STANDARD.wire,
                                estopActive = false,
                                onApprove = {},
                                onReject = {},
                            )
                            FlowBrowser(
                                host = host,
                                workspace = viewModel,
                                projects = emptyList(),
                                bots = bots,
                                close = {},
                                openBots = {},
                                schedules = {},
                                newTask = {},
                                modifier = Modifier.fillMaxSize(),
                            )
                        }
                    }
                }
            }

            compose.onNodeWithText("실행 기록").performClick()
            compose.waitForIdle()
            compose.waitUntil(10_000L) {
                compose.onAllNodes(hasText("완료한 단계 0 / 1")).fetchSemanticsNodes().isNotEmpty()
            }
            compose.onNode(hasText("서버 응답을 확인할 수 없습니다", substring = true)).assertDoesNotExist()
            compose.onNodeWithText("목록 조회 실패").assertDoesNotExist()
            compose.onNodeWithText("아직 실행 기록이 없습니다").assertDoesNotExist()
            compose.onNodeWithText(liveLabel).assertExists()
            compose.onNode(
                hasText("코딩 봇 · 코딩 위임 제출 준비") or hasText("코딩 봇 · 코딩 실행 중"),
            ).assertExists()
        } finally {
            process.destroyForcibly()
            process.waitFor()
            admin.dispatcher.executorService.shutdown()
            admin.connectionPool.evictAll()
            root.deleteRecursively()
        }
    }
}
