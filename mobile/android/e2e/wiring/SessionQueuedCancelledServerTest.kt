package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.SessionMessageTurnState
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
class SessionQueuedCancelledServerTest : WiringServerCase() {

    private fun installHoldTurnCli() = File(root, "bin/claude").apply {
        parentFile?.mkdirs()
        writeText(
            listOf(
                "#!/bin/sh",
                "root=\${0%/bin/*}",
                "case \"\$*\" in *--no-session-persistence*) exit 0 ;; esac",
                "IFS= read -r first || first=",
                "case \"\$* \$first\" in",
                "  *HOLD_TURN*) i=0; while [ ! -f \"\$root/release\" ] && [ \$i -lt 300 ]; do /bin/sleep 0.1; i=\$((i+1)); done ;;",
                "esac",
                "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\",\"session_id\":\"cl-1\"}'",
            ).joinToString("\n"),
        )
        setExecutable(true)
    }

    @Test
    fun realServerSendQueueInterruptMapsCancelledTurnAndRendersScreen() {
        installHoldTurnCli()
        val workDir = File(root, "queued-turns").apply { mkdirs() }
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"queued-turns","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Queued Turns Live"}""",
        ).text("sessionId")

        try {
            call("POST", "/api/sessions/$sessionId/messages", """{"input":{"text":"HOLD_TURN"}}""")
            await {
                sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId' AND status IN ('running','starting');") != "0"
            }
            call("POST", "/api/sessions/$sessionId/messages", """{"input":{"text":"대기 중 질문"}}""")
            await {
                sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId' AND status = 'queued';") != "0"
            }
            val token = pairedToken(MobileScope.MOBILE_STANDARD)
            val device = Device(token, MobileScope.MOBILE_STANDARD.wire)
            val beforeInterrupt = runBlocking { device.sessions.loadSession(sessionId).getOrThrow() }
            assertTrue(
                "expected QUEUED user message before interrupt, got: ${beforeInterrupt.messages.map { it.messageId to it.turnState }}",
                beforeInterrupt.messages.any { it.turnState == SessionMessageTurnState.QUEUED },
            )
            call("POST", "/api/sessions/$sessionId/interrupt", "{}")

            await {
                val loaded = runBlocking { device.sessions.loadSession(sessionId).getOrThrow() }
                loaded.messages.any { it.turnState == SessionMessageTurnState.CANCELLED }
            }
            val detail = runBlocking { device.sessions.loadSession(sessionId).getOrThrow() }
            assertTrue(
                "expected at least one CANCELLED user message from real interrupt",
                detail.messages.any { it.turnState == SessionMessageTurnState.CANCELLED },
            )

            compose.setContent {
                AgentFlowTheme(darkTheme = false) {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            sessionId = detail.session.sessionId,
                            projectName = "queued-turns",
                            session = detail.session,
                            messages = detail.messages,
                        ),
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
            compose.onNodeWithText("보내지 않은 말이에요.").assertIsDisplayed()
            compose.onNodeWithText("입력창에 넣기").assertIsDisplayed()
        } finally {
            File(root, "release").writeText("")
        }
    }
}
