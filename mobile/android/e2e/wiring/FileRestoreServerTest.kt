package com.agentflow.mobile.e2e

import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.repository.RestoreBlock
import com.agentflow.mobile.domain.repository.RestorePoint
import com.agentflow.mobile.domain.repository.RestoreResult
import com.agentflow.mobile.ui.screens.SessionFileRestoreAction
import com.agentflow.mobile.viewmodel.FileRestoreViewModel
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class FileRestoreServerTest : WiringServerCase() {
    private val repo get() = File(root, "work")
    private val note get() = File(repo, "note.txt")
    private val made get() = File(repo, "made.txt")
    private lateinit var projectId: String

    private fun git(vararg arguments: String) {
        val process = ProcessBuilder("git", "-C", repo.absolutePath, "-c", "user.name=x", "-c", "user.email=x@example.invalid", *arguments)
            .redirectErrorStream(true)
            .apply { environment().keys.removeAll { it.startsWith("GIT_") } }
            .start()
        val output = process.inputStream.bufferedReader().readText()
        check(process.waitFor() == 0) { output }
    }

    @Before
    fun prepareRepository() {
        File(root, "bin/claude").writeText(
            listOf(
                "#!/bin/sh",
                "IFS= read -r first || first=",
                "case \"\$*\" in *--no-session-persistence*) exit 0 ;; esac",
                "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\",\"session_id\":\"cl-2\"}'",
            ).joinToString("\n", postfix = "\n"),
        )
        git("init", "-q")
        note.writeText("처음")
        git("add", "-A")
        git("commit", "-qm", "base")
        projectId = call("POST", "/api/projects", """{"path":"${repo.absolutePath}","name":"restore"}""")
            .getValue("project").jsonObject.text("id")
    }

    private fun conversation(role: String): String = call(
        "POST",
        "/api/sessions",
        """{"provider":"claude","role":"$role","autonomy":"supervised","cwd":"${repo.absolutePath}","projectId":"$projectId","title":"되돌리기"}""",
    ).text("sessionId")

    private fun savedPoints(session: String) =
        call("GET", "/api/sessions/$session/checkpoints").getValue("checkpoints").jsonArray.size

    private fun turn(session: String, text: String) {
        call("POST", "/api/sessions/$session/messages", """{"text":"$text"}""")
        await { call("GET", "/api/sessions/$session").getValue("session").jsonObject.text("status") == "idle" }
    }

    private fun twoTurns(): String {
        val session = conversation("agent")
        turn(session, "날짜 넣어 줘")
        await { savedPoints(session) == 2 }
        note.writeText("둘째")
        made.writeText("새 파일")
        turn(session, "마감일도 넣어 줘")
        await { savedPoints(session) == 3 }
        return session
    }

    private fun phone(scope: MobileScope, shown: MobileScope = scope) = Device(pairedToken(scope), shown.wire)

    @Test
    fun theFilesGoBackToBeforeTheChosenAnswer() {
        val session = twoTurns()
        val phone = phone(MobileScope.MOBILE_STANDARD)
        val messages = mutableListOf<String>()
        val restores = FileRestoreViewModel(phone.restores)
        compose.setContent {
            AgentFlowTheme {
                SessionFileRestoreAction(restores.of(phone.host, session), System.currentTimeMillis(), { messages += it })
            }
        }
        compose.onNodeWithTag("file-restore-open").performClick()
        await { compose.onAllNodes(hasText("마감일도 넣어 줘")).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("날짜 넣어 줘").assertIsDisplayed()
        compose.onNodeWithText("마감일도 넣어 줘").performClick()
        compose.onNodeWithTag("file-restore-ask").performClick()
        await { compose.onAllNodes(hasTestTag("file-restore-confirm")).fetchSemanticsNodes().isNotEmpty() }
        assertEquals("둘째", note.readText())
        compose.onNodeWithTag("file-restore-confirm").performClick()
        await { messages.isNotEmpty() }
        assertEquals(
            listOf("‘마감일도 넣어 줘’ 앞으로 되돌렸어요. 파일 1개를 되돌리고, 새로 만든 파일 1개를 지웠어요. 대화 내용은 그대로 남아 있어요."),
            messages,
        )
        assertEquals("처음", note.readText())
        assertFalse(made.exists())
    }

    @Test
    fun aViewOnlyPhoneReadsThePointsButTheServerKeepsTheFiles() {
        val session = twoTurns()
        val phone = phone(MobileScope.MOBILE_READONLY, shown = MobileScope.MOBILE_STANDARD)
        val points = runBlocking { phone.restores.timeline(phone.host, session).getOrThrow() }.points
        assertEquals(listOf("마감일도 넣어 줘", "날짜 넣어 줘"), points.map { it.title })
        val refused = runBlocking { phone.restores.restore(phone.host, session, points.first().turnId) } as RestoreResult.Refused
        assertTrue(refused.reason, "권한" in refused.reason)
        assertEquals("둘째", note.readText())
        assertTrue(made.exists())
    }

    @Test
    fun aPmConversationHasNoPointToGoBackTo() {
        val session = conversation("pm")
        turn(session, "상태 알려 줘")
        val phone = phone(MobileScope.MOBILE_STANDARD)
        val timeline = runBlocking { phone.restores.timeline(phone.host, session).getOrThrow() }
        assertEquals(RestoreBlock.NOT_AVAILABLE, timeline.block)
        assertEquals(emptyList<RestorePoint>(), timeline.points)
        assertEquals(0, savedPoints(session))
    }
}
