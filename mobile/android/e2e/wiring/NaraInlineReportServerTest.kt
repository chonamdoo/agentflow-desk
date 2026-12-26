package com.agentflow.mobile.e2e

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NaraInlineReportRole
import com.agentflow.mobile.ui.screens.SessionMessageRow
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class NaraInlineReportServerTest : WiringServerCase() {

    private fun fixtureFile(name: String): File {
        var dir: File? = File(System.getProperty("user.dir") ?: ".").canonicalFile
        while (dir != null) {
            val candidate = File(dir, "design/fixtures/inline-reports/v1/$name")
            if (candidate.isFile) return candidate
            dir = dir.parentFile
        }
        error("inline-reports fixture not found: $name")
    }

    private fun sqlLiteral(raw: String): String = "'${raw.replace("'", "''")}'"

    @Test
    fun realServerReturnsPersistedInlineReportV1AndUnknownV2Fallback() {
        val workDir = File(root, "work-inline-report").apply { mkdirs() }
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"nara-inline-report-live","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Inline report live"}""",
        ).text("sessionId")

        val completeWire = Json.parseToJsonElement(fixtureFile("01-complete-report.json").readText())
            .jsonObject.getValue("wire").jsonObject
        val v2Wire = Json.parseToJsonElement(fixtureFile("09-unknown-version.json").readText())
            .jsonObject.getValue("cases").jsonArray.first().jsonObject.getValue("wire").jsonObject
        val completeText = completeWire.getValue("text").jsonPrimitive.content

        val threadId = "th-report-live"
        val turnId = "tu-report-live"
        val ts = "2026-12-26T10:00:00Z"
        sqlite(
            "INSERT INTO threads (session_id, id, created_at) VALUES (${sqlLiteral(sessionId)}, ${sqlLiteral(threadId)}, ${sqlLiteral(ts)}); " +
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (${sqlLiteral(sessionId)}, ${sqlLiteral(turnId)}, ${sqlLiteral(threadId)}, 'completed', ${sqlLiteral(ts)}, 'user'); " +
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES " +
                "(${sqlLiteral(sessionId)}, 'item-rep-001', ${sqlLiteral(threadId)}, ${sqlLiteral(turnId)}, 0, 'assistant_message', 'completed', ${sqlLiteral(completeWire.toString())}, ${sqlLiteral(ts)}, ${sqlLiteral(ts)}), " +
                "(${sqlLiteral(sessionId)}, 'item-rep-009-v2', ${sqlLiteral(threadId)}, ${sqlLiteral(turnId)}, 1, 'assistant_message', 'completed', ${sqlLiteral(v2Wire.toString())}, ${sqlLiteral(ts)}, ${sqlLiteral(ts)});",
        )

        val device = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val detail = runBlocking { device.sessions.loadSession(sessionId).getOrThrow() }
        assertEquals(2, detail.messages.size)

        val reportMessage = detail.messages[0]
        assertEquals(4, reportMessage.genuiBlocks.size)
        val roles = reportMessage.genuiBlocks.map { block ->
            val allowed = block as GenUiGateResult.Allowed
            assertEquals("report.v1", allowed.presentation)
            requireNotNull(allowed.inlineReport).role
        }
        assertEquals(
            listOf(
                NaraInlineReportRole.KPI,
                NaraInlineReportRole.COMPARISON,
                NaraInlineReportRole.PROGRESS,
                NaraInlineReportRole.TABLE,
            ),
            roles,
        )

        val fallbackMessage = detail.messages[1]
        val fallbackBlock = fallbackMessage.genuiBlocks.single() as GenUiGateResult.Allowed
        assertEquals("report.v2", fallbackBlock.presentation)
        assertNull(fallbackBlock.inlineReport)
        assertTrue(fallbackBlock.payload.tableHeaders.isNotEmpty())

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(message = reportMessage, onChoiceSubmit = null)
                }
            }
        }
        val groupBounds = compose.onNodeWithTag("nara-inline-report-group").getUnclippedBoundsInRoot()
        val proseBounds = compose.onNodeWithText(completeText).getUnclippedBoundsInRoot()
        assertTrue("report must render above prose from real server", groupBounds.top < proseBounds.top)
        assertTrue("report must fit inside 360dp width", groupBounds.right <= 361.dp)
        compose.onNodeWithTag("nara-inline-report-kpi").assertIsDisplayed()
        compose.onNodeWithTag("nara-inline-report-comparison").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("nara-inline-report-progress").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("nara-inline-report-table").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("READY_TO_MERGE", substring = true).assertCountEquals(0)
    }
}
