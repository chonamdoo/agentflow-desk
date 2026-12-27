package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.ui.screens.NaraHeldQueueCopy
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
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
}
