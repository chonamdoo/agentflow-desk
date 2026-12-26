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
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class SessionQueuedCancelledServerTest : WiringServerCase() {
    @Test
    fun realServerSessionDetailMapsQueuedAndCancelledTurnsAndRendersScreen() {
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

        val threadId = sqlite("SELECT id FROM threads WHERE session_id = '$sessionId' LIMIT 1;").trim()
        sqlite(
            """
            INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('$sessionId', 'turn-q', '$threadId', 'queued', '2026-12-26T00:00:01Z');
            INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('$sessionId', 'turn-a', '$threadId', 'completed', '2026-12-26T00:00:02Z');
            INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('$sessionId', 'turn-c', '$threadId', 'cancelled', '2026-12-26T00:00:03Z');
            INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('$sessionId', 'item-q', '$threadId', 'turn-q', 1, 'user_message', 'completed', '{"id":"item-q","kind":"user_message","input":{"text":"대기 중 질문"}}', '2026-12-26T00:00:01Z', '2026-12-26T00:00:01Z');
            INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('$sessionId', 'item-a', '$threadId', 'turn-a', 2, 'assistant_message', 'completed', '{"id":"item-a","kind":"assistant_message","text":"완료 답변"}', '2026-12-26T00:00:02Z', '2026-12-26T00:00:02Z');
            INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('$sessionId', 'item-c', '$threadId', 'turn-c', 3, 'user_message', 'completed', '{"id":"item-c","kind":"user_message","input":{"text":"취소된 질문"}}', '2026-12-26T00:00:03Z', '2026-12-26T00:00:03Z');
            """.trimIndent(),
        )

        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val device = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val detail = runBlocking { device.sessions.loadSession(sessionId).getOrThrow() }
        assertEquals(listOf("item-a", "item-c", "item-q"), detail.messages.map { it.messageId })
        assertEquals(SessionMessageTurnState.SENT, detail.messages[0].turnState)
        assertEquals(SessionMessageTurnState.CANCELLED, detail.messages[1].turnState)
        assertEquals(SessionMessageTurnState.QUEUED, detail.messages[2].turnState)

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
        compose.onNodeWithText("아직 보내지 않았어요").assertIsDisplayed()
        compose.onNodeWithText("입력창에 넣기").assertIsDisplayed()
    }
}
