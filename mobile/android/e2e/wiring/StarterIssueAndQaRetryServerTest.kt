package com.agentflow.mobile.e2e

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.starter.StarterIssuesApiService
import com.agentflow.mobile.data.repository.HostModeRepositoryImpl
import com.agentflow.mobile.data.repository.InMemoryQaResumeStore
import com.agentflow.mobile.data.repository.QaRepositoryImpl
import com.agentflow.mobile.data.repository.StarterIssuesRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.ProjectEditor
import com.agentflow.mobile.ui.screens.ProjectForm
import com.agentflow.mobile.ui.screens.QaDetailScreen
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import com.agentflow.mobile.viewmodel.QaAndHostViewModel
import dagger.Lazy
import java.io.File
import java.time.Instant
import java.util.Base64
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class StarterIssueAndQaRetryServerTest : WiringServerCase() {
    private val installToken = "af2559_android_live_token_0123456789abcdef0123456789"

    private inner class WiredClients(token: String, scope: MobileScope) {
        val host = HostProfile(
            id = "live-start-qa",
            displayName = "Live Desk",
            baseUrl = desks.first().baseUrl,
            scope = scope.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val expiry = SessionExpiry()
        private val registry = ActiveHostRegistry().apply {
            update(host.baseUrl, token, host.id, host.pairedAtEpochMs)
        }
        private val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        private val retrofit = NetworkModule.provideRetrofit(http, json)
        private val api = NetworkModule.provideApiService(retrofit)
        val starter = StarterIssuesRepositoryImpl(
            hostRepository = hosts,
            api = retrofit.create(StarterIssuesApiService::class.java),
            registry = registry,
            sessionExpiry = expiry,
        )
        val workspace = WorkspaceRepository(
            profiles = hosts,
            registry = registry,
            api = NetworkModule.provideWorkspaceApi(retrofit),
            sessionExpiry = expiry,
            notes = Lazy { error("unused") },
        )
        val qaViewModel = QaAndHostViewModel(
            hostRepository = hosts,
            hostModeRepository = HostModeRepositoryImpl(hosts, api),
            qaRepository = QaRepositoryImpl(hosts, api),
            resumeStore = InMemoryQaResumeStore(),
        )
    }

    @Test
    fun startSheetCreatesIssueLinkedSessionAgainstLiveServer() {
        val workDir = File(root, "work")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"AgentFlow","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val nowIso = Instant.now().toString()
        sqlite(
            """
            UPDATE projects
              SET kind = 'github',
                  github = '{"owner":"acme","repo":"desk"}'
              WHERE id = '$projectId';
            INSERT OR REPLACE INTO github_sync_state (project_id, last_sync_at, last_error, updated_at)
              VALUES ('$projectId', '$nowIso', NULL, '$nowIso');
            INSERT OR REPLACE INTO github_issues (project_id, number, title, state, url, labels, author, body, comments, created_at, updated_at, closed_at, state_reason, synced_at)
              VALUES ('$projectId', 142, '재시도 오류 문구 정리', 'open', 'https://github.com/acme/desk/issues/142', '[]', 'tester', 'body', 0, '$nowIso', '$nowIso', NULL, NULL, '$nowIso');
            """.trimIndent(),
        )
        call(
            "POST",
            "/api/sessions",
            """{"projectId":"$projectId","provider":"claude","role":"agent","cwd":"${workDir.absolutePath}","title":"이전 연결 대화","workKey":"issue:acme/desk#142","issue":{"repo":"acme/desk","number":142,"title":"재시도 오류 문구 정리","state":"open","url":"https://github.com/acme/desk/issues/142"}}""",
        )

        val clients = WiredClients(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD)
        val project = RegisteredProject(
            projectId = projectId,
            name = "AgentFlow",
            path = workDir.absolutePath,
        )
        var createdSessionId: String? = null
        var submitError: String? = null

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost {
                    Box(
                        modifier = Modifier
                            .fillMaxSize()
                            .background(AgentFlowTokens.colors.bg),
                    ) {
                        ProjectEditor(
                            form = ProjectForm.START,
                            project = project,
                            session = null,
                            writable = true,
                            busy = false,
                            error = submitError,
                            onModels = { Result.success(emptyList()) },
                            loadVision = { Result.success("") },
                            onClose = {},
                            onLoadStarterIssues = { pid -> clients.starter.listStarterIssues(pid) },
                            onRevalidateStarterIssue = { pid, num, repo ->
                                clients.starter.revalidateStarterIssue(pid, num, repo, forSend = true)
                            },
                            submit = { edit ->
                                runBlocking { clients.workspace.edit(clients.host, edit) }
                                    .onSuccess { createdSessionId = it }
                                    .onFailure { submitError = it.message }
                            },
                        )
                    }
                }
            }
        }

        await {
            compose.onAllNodesWithTag("start-issue-option-142").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("start-issue-option-142").performClick()
        compose.onNodeWithTag("start-issue-selected").assertIsDisplayed()
        compose.onNodeWithText("대화 열기").performClick()
        await { createdSessionId != null || submitError != null }
        assertEquals(null, submitError)
        val newSessionId = requireNotNull(createdSessionId)
        val persisted = sqlite("SELECT work_key || '|' || COALESCE(issue, '') FROM sessions WHERE id = '$newSessionId';")
        assertTrue(persisted, persisted.startsWith("issue:acme/desk#142|"))
        assertTrue(persisted, persisted.contains("\"number\":142"))
        assertTrue(persisted, persisted.contains("acme/desk"))
    }

    @Test
    fun qaArtifactCardRetriesFailedDownloadAgainstLiveServerAndDisplaysVerifiedImage() {
        val workDir = File(root, "work")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"AgentFlow","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val createdReq = call(
            "POST",
            "/api/qa/requests",
            """{"projectId":"$projectId","afRun":"run-qa-retry-1","cardKey":"card:#3376","commitSha":"0123456789abcdef0123456789abcdef01234567","suiteId":"af-mobile-smoke","suiteVersion":"v4","requiredPlatforms":["android"]}""",
        )
        val reqObj = createdReq["request"]?.jsonObject ?: createdReq
        val requestId = reqObj.text("requestId")
        val payloadSha = reqObj.text("payloadSha256")
        call(
            "POST",
            "/api/qa/requests/$requestId/approve",
            """{"expectedPayloadSha256":"$payloadSha"}""",
        )

        val pngBytes = java.io.ByteArrayOutputStream().use { out ->
            val bmp = android.graphics.Bitmap.createBitmap(2, 2, android.graphics.Bitmap.Config.ARGB_8888)
            bmp.eraseColor(android.graphics.Color.WHITE)
            bmp.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, out)
            out.toByteArray()
        }
        val rawHttp = OkHttpClient.Builder().readTimeout(20, TimeUnit.SECONDS).build()
        val uploadReq = Request.Builder()
            .url("${desks.first().baseUrl.trimEnd('/')}/api/qa-node/jobs/$requestId/android/1/artifacts/screen.png")
            .header("Authorization", "Bearer $installToken")
            .put(pngBytes.toRequestBody("image/png".toMediaType()))
            .build()
        val relPath = rawHttp.newCall(uploadReq).execute().use { response ->
            val raw = response.body?.string().orEmpty()
            require(response.isSuccessful) { "upload failed (${response.code}): $raw" }
            json.parseToJsonElement(raw).jsonObject.getValue("relativePath").jsonPrimitive.content
        }
        val storedFile = File(root, "data/qa-artifacts/$relPath")
        val backupFile = File(root, "screen.png.bak")
        assertTrue(storedFile.renameTo(backupFile))

        val clients = WiredClients(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD)
        val vm = clients.qaViewModel
        val imageKey = QaAndHostViewModel.artifactImageKey(requestId, QaPlatform.ANDROID, 1, "screen.png")

        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                QaDetailScreen(
                    state = state,
                    onSelectAttempt = vm::selectAttempt,
                    onApprove = vm::approve,
                    onCancel = vm::cancel,
                    onRerun = vm::rerun,
                    onLoadArtifact = vm::loadArtifactImage,
                    onRetry = {
                        vm.openDetail("run-qa-retry-1", requestId, attempt = 1, platform = QaPlatform.ANDROID)
                    },
                    onBack = {},
                    onDiscard = { vm.discard(it.requestId) },
                )
            }
        }
        compose.runOnIdle {
            vm.openDetail("run-qa-retry-1", requestId, attempt = 1, platform = QaPlatform.ANDROID)
        }
        await {
            vm.state.value.artifactImages[imageKey] is EvidenceViewModel.ImageState.Failed &&
                compose.onAllNodesWithTag("qa-artifact-retry-screen.png").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("캡처를 표시하지 못했습니다").assertIsDisplayed()

        assertTrue(backupFile.renameTo(storedFile))
        compose.onNodeWithTag("qa-artifact-retry-screen.png").performClick()
        await {
            vm.state.value.artifactImages[imageKey] is EvidenceViewModel.ImageState.Loaded &&
                compose.onAllNodesWithText("무결성 확인됨").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("무결성 확인됨").assertIsDisplayed()
    }
}
