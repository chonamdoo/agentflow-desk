package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.api.WorkspaceApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.NaraHeldQueueCopy
import com.agentflow.mobile.ui.screens.NaraStoppedWorkCopy
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h960dp-xhdpi")
class HeldQueueServerTest : WiringServerCase() {

    private fun installHoldTurnCli() = File(root, "bin/claude").apply {
        writeText(
            listOf(
                "#!/bin/sh",
                "root=\${0%/bin/*}",
                "case \"\$*\" in *--no-session-persistence*) exit 0 ;; esac",
                "IFS= read -r first || first=",
                "printf '%s %s\\n' \"\$*\" \"\$first\" >> \"\$root/hits.log\"",
                "case \"\$* \$first\" in",
                "  *HOLD_TURN*) i=0; while [ ! -f \"\$root/release\" ] && [ \$i -lt 600 ]; do /bin/sleep 0.1; i=\$((i+1)); done ;;",
                "esac",
                "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\",\"session_id\":\"cl-held\"}'",
            ).joinToString("\n", postfix = "\n"),
        )
        setExecutable(true)
    }

    private fun refused(token: String, method: String, path: String): String {
        val request = Request.Builder().url(desks.first().baseUrl.trimEnd('/') + path)
            .header("Authorization", "Bearer $token")
            .method(method, if (method == "DELETE") null else "{}".toRequestBody("application/json".toMediaType()))
            .build()
        return OkHttpClient().newCall(request).execute().use { "${it.code} ${it.body?.string().orEmpty()}" }
    }

    private fun queued(sessionId: String) =
        call("GET", "/api/sessions/$sessionId/queue").getValue("messages").jsonArray.map { it.jsonObject }

    @Test
    fun aDisconnectedPhonesQueuedMessageIsHeldAndCannotBeSentFromAnotherPhone() {
        installHoldTurnCli()
        val workDir = File(root, "held-queue").apply { mkdirs() }
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"held-queue","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Held Queue Live"}""",
        ).text("sessionId")

        try {
            call("POST", "/api/sessions/$sessionId/messages", """{"input":{"text":"HOLD_TURN"}}""")
            await {
                sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId' AND status IN ('running','starting');") != "0"
            }

            val first = exchange(MobileScope.MOBILE_STANDARD)
            val firstPhone = Device(first.text("sessionToken"), MobileScope.MOBILE_STANDARD.wire)
            runBlocking { firstPhone.sessions.sendMessage(sessionId, "첫 휴대폰이 남긴 말").getOrThrow() }
            await { queued(sessionId).size == 1 }
            call("DELETE", "/api/network/devices/${first.text("sessionId")}")

            val token = pairedToken(MobileScope.MOBILE_STANDARD)
            val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
            runBlocking { phone.sessions.sendMessage(sessionId, "그 뒤에 남긴 말").getOrThrow() }
            await { queued(sessionId).size == 2 }

            val loaded = runBlocking { phone.sessions.loadSession(sessionId).getOrThrow() }
            assertEquals(listOf(true, false), loaded.queuedMessages.map { it.held })
            val (held, behind) = loaded.queuedMessages.map { it.messageId }

            val viewModel = ProjectSessionViewModel(
                repository = phone.sessions,
                hostRepository = InMemoryHostRepository(listOf(phone.host)),
            )
            viewModel.openSession(sessionId)
            try {
                await { viewModel.state.value.queuedMessages.size == 2 }
                val shown = viewModel.state.value
                compose.setContent {
                    AgentFlowTheme(darkTheme = false) {
                        ProjectSessionScreen(
                            state = shown,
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
                compose.onNodeWithTag("nara-queue-send-now").assertIsNotEnabled()
                compose.onNodeWithTag("nara-queue-cancel").assertIsEnabled()
                compose.onNodeWithTag("nara-queue-open").performClick()
                compose.onNodeWithTag("nara-queue-sheet-held-$held").assertExists()
                compose.onNodeWithTag("nara-queue-sheet-send-now-$held").assertIsNotEnabled()
                compose.onNodeWithTag("nara-queue-sheet-cancel-$held").assertIsNotEnabled()
                compose.onNodeWithTag("nara-queue-sheet-send-now-$behind").assertIsNotEnabled()
                compose.onNodeWithTag("nara-queue-sheet-cancel-$behind").assertIsEnabled()

                viewModel.sendQueuedNow(held)
                assertEquals(NaraHeldQueueCopy.HELD_GUIDE, viewModel.state.value.queueNoticeMessage)
                viewModel.sendQueuedNow(behind)
                assertEquals(NaraHeldQueueCopy.BEHIND_GUIDE, viewModel.state.value.queueNoticeMessage)

                assertTrue(runBlocking { phone.sessions.sendQueuedMessageNow(sessionId, held) }.isFailure)
                assertTrue(runBlocking { phone.sessions.cancelQueuedMessage(sessionId, held) }.isFailure)
                listOf(
                    "POST" to "/api/sessions/$sessionId/queue/$held/send-now",
                    "DELETE" to "/api/sessions/$sessionId/queue/$held",
                    "POST" to "/api/sessions/$sessionId/queue/$behind/send-now",
                ).forEach { (method, path) ->
                    val answer = refused(token, method, path)
                    assertTrue("$method $path: $answer", answer.startsWith("403 ") && "owner_required" in answer)
                }

                File(root, "release").writeText("")
                await {
                    sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId' AND status IN ('running','starting');") == "0"
                }
                assertEquals(listOf(held, behind), queued(sessionId).map { it.text("id") })

                runBlocking { phone.sessions.cancelQueuedMessage(sessionId, behind).getOrThrow() }
                assertEquals(listOf(held), queued(sessionId).map { it.text("id") })
            } finally {
                viewModel.closeSession()
            }
        } finally {
            File(root, "release").writeText("")
        }
    }

    @Test
    fun unarchivedSessionKeepsLeftoverQueuedMessagesIdleAndShowsNotice() {
        installHoldTurnCli()
        val hitsFile = File(root, "hits.log")
        val workDir = File(root, "unarchive-queue").apply { mkdirs() }
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"unarchive-queue","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"보관 해제 대기열"}""",
        ).text("sessionId")

        try {
            call("POST", "/api/sessions/$sessionId/messages", """{"input":{"text":"HOLD_TURN"}}""")
            await {
                sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId' AND status IN ('running','starting');") != "0"
            }

            call("POST", "/api/sessions/$sessionId/messages", """{"input":{"text":"AFX-KEPT"}}""")
            call("POST", "/api/sessions/$sessionId/messages", """{"input":{"text":"AFX-CHOSEN"}}""")
            await { queued(sessionId).size == 2 }
            val (keptId, chosenId) = queued(sessionId).map { it.text("id") }

            call("POST", "/api/sessions/$sessionId/archive", "{}")
            File(root, "release").writeText("")
            await {
                sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId' AND status IN ('running','starting');") == "0"
            }
            assertEquals(listOf(keptId, chosenId), queued(sessionId).map { it.text("id") })

            val token = pairedToken(MobileScope.MOBILE_STANDARD)
            val host = HostProfile(
                id = "live-2817",
                displayName = "Live Desk",
                baseUrl = desks.first().baseUrl,
                scope = MobileScope.MOBILE_STANDARD.wire,
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                isActive = true,
                pairedAtEpochMs = System.currentTimeMillis(),
            )
            val hosts = InMemoryHostRepository(listOf(host), token)
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
            val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val retrofit = NetworkModule.provideRetrofit(http, json)
            val repo = WorkspaceRepository(
                profiles = hosts,
                registry = registry,
                api = retrofit.create(WorkspaceApi::class.java),
                sessionExpiry = SessionExpiry(),
                notes = object : dagger.Lazy<com.agentflow.mobile.data.repository.WorkspaceNotes> {
                    override fun get(): com.agentflow.mobile.data.repository.WorkspaceNotes = error("unused")
                },
            )
            val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
            val snapshot = runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }
            val workspaceVm = WorkspaceViewModel(repo, DevicePrefs(RuntimeEnvironment.getApplication()))
            var sessionScreenState by mutableStateOf<ProjectSessionUiState?>(null)

            compose.setContent {
                AgentFlowTheme(darkTheme = false) {
                    val activeState = sessionScreenState
                    if (activeState == null) {
                        WorkspaceScreen(
                            host = host,
                            snapshot = snapshot,
                            splitProjects = false,
                            selected = projectId,
                            onSelectProject = {},
                            online = true,
                            scope = host.scope,
                            workspace = workspaceVm,
                            onRefresh = {},
                            onSearch = {},
                            onRequest = {},
                            onSession = { _, _ -> },
                            onEvidence = {},
                            onModels = { Result.success(emptyList()) },
                            onBack = {},
                            onOpenDrawer = {},
                            onAllWork = {},
                            lastReadEpochMs = 0L,
                        )
                    } else {
                        ProjectSessionScreen(
                            state = activeState,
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
            }

            compose.onNodeWithTag("project-manage-toggle").performClick()
            compose.onNodeWithText("보관함").performClick()
            await { compose.onAllNodesWithTag("archive-unarchive-$sessionId").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("archive-unarchive-$sessionId").performScrollTo().performClick()
            await { compose.onAllNodesWithTag("archive-unarchive-notice").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithText("보관 해제 대기열 대화의 보관을 해제했어요. 기다리는 말 2개는 자동으로 보내지 않아요. 대화에서 하나씩 보내거나 취소할 수 있어요.").assertIsDisplayed()

            val restored = runBlocking { phone.sessions.loadSession(sessionId).getOrThrow() }
            assertFalse(restored.session.isArchived)
            assertFalse(restored.session.isActiveTurn)
            assertEquals(listOf(keptId, chosenId), restored.queuedMessages.map { it.messageId })
            assertEquals(listOf(false, false), restored.queuedMessages.map { it.held })

            val hitsAfterUnarchive = if (hitsFile.exists()) hitsFile.readText() else ""
            assertFalse(hitsAfterUnarchive.contains("AFX-KEPT"))
            assertFalse(hitsAfterUnarchive.contains("AFX-CHOSEN"))

            call("POST", "/api/sessions/$sessionId/messages", """{"input":{"text":"NEW_AFTER_UNARCHIVE"}}""")
            await {
                hitsFile.exists() &&
                    hitsFile.readText().contains("NEW_AFTER_UNARCHIVE") &&
                    sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId' AND status IN ('running','starting');") == "0"
            }
            assertEquals(listOf(keptId, chosenId), queued(sessionId).map { it.text("id") })
            assertFalse(hitsFile.readText().contains("AFX-KEPT"))
            assertFalse(hitsFile.readText().contains("AFX-CHOSEN"))

            val viewModel = ProjectSessionViewModel(
                repository = phone.sessions,
                hostRepository = InMemoryHostRepository(listOf(phone.host)),
            )
            viewModel.openSession(sessionId)
            try {
                await { viewModel.state.value.queuedMessages.size == 2 }
                val shown = viewModel.state.value
                compose.runOnIdle { sessionScreenState = shown }
                compose.onNodeWithText("대기 중").assertIsDisplayed()
                compose.onNodeWithText(NaraHeldQueueCopy.IDLE_QUEUE_GUIDE).assertIsDisplayed()
                compose.onNodeWithText(NaraStoppedWorkCopy.SEND_NOW_WARNING).assertDoesNotExist()
                compose.onNodeWithTag("nara-queue-send-now").assertIsEnabled()
                compose.onNodeWithTag("nara-queue-cancel").assertIsEnabled()

                viewModel.sendQueuedNow(chosenId)
                await { viewModel.state.value.queueNoticeMessage == "지금 보냈어요." }
                await {
                    hitsFile.readText().contains("AFX-CHOSEN") &&
                        sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId' AND status IN ('running','starting');") == "0"
                }
                assertEquals(listOf(keptId), queued(sessionId).map { it.text("id") })
                assertFalse(hitsFile.readText().contains("AFX-KEPT"))

                viewModel.cancelQueuedMessage(keptId)
                await { queued(sessionId).isEmpty() }
            } finally {
                viewModel.closeSession()
            }
        } finally {
            File(root, "release").writeText("")
        }
    }
}
