package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextClearance
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class BriefingHomeGuideRealServerE2eTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val json = Json { ignoreUnknownKeys = true }

    private data class ServerLedgerState(
        val projectCount: Int,
        val activeSessionCount: Int,
        val archivedSessionCount: Int,
        val sessionMessageCounts: Map<String, Int>,
    )

    private fun httpGet(url: String, token: String): Pair<Int, String> {
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 10_000
            readTimeout = 10_000
            if (token.isNotBlank()) {
                setRequestProperty("Authorization", "Bearer $token")
            }
        }
        val code = conn.responseCode
        val stream = if (code in 200..299) conn.inputStream else conn.errorStream
        val body = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
        conn.disconnect()
        return code to body
    }

    private fun readServerLedgerState(baseUrl: String, token: String): ServerLedgerState {
        val (snapCode, snapBody) = httpGet("$baseUrl/api/snapshot", token)
        assertEquals("GET $baseUrl/api/snapshot failed", 200, snapCode)
        val snapObj = json.parseToJsonElement(snapBody).jsonObject
        val projects = snapObj["projects"] as? JsonArray ?: JsonArray(emptyList())
        val sessions = snapObj["sessions"] as? JsonArray ?: JsonArray(emptyList())
        val roleSessions = snapObj["roleSessions"] as? JsonObject

        val sessionIds = linkedSetOf<String>()
        var activeCount = 0
        for (el in sessions) {
            val obj = el.jsonObject
            val sid = obj["id"]?.jsonPrimitive?.contentOrNull.orEmpty()
            if (sid.isNotBlank()) {
                sessionIds.add(sid)
            }
            if (obj["archivedAt"]?.jsonPrimitive?.contentOrNull.isNullOrBlank()) {
                activeCount += 1
            }
        }
        val orchId = roleSessions?.get("orchestrator")?.jsonPrimitive?.contentOrNull.orEmpty()
        if (orchId.isNotBlank()) {
            sessionIds.add(orchId)
        }

        var archivedCount = 0
        for (p in projects) {
            val pid = p.jsonObject["id"]?.jsonPrimitive?.contentOrNull.orEmpty()
            if (pid.isNotBlank()) {
                val (archCode, archBody) = httpGet("$baseUrl/api/projects/$pid/sessions/archived", token)
                assertEquals("GET /api/projects/$pid/sessions/archived failed", 200, archCode)
                val archSessions = json.parseToJsonElement(archBody).jsonObject["sessions"]?.jsonArray ?: JsonArray(emptyList())
                archivedCount += archSessions.size
                for (a in archSessions) {
                    val aid = a.jsonObject["id"]?.jsonPrimitive?.contentOrNull.orEmpty()
                    if (aid.isNotBlank()) {
                        sessionIds.add(aid)
                    }
                }
            }
        }

        val messageCounts = linkedMapOf<String, Int>()
        for (sid in sessionIds) {
            val (detCode, detBody) = httpGet("$baseUrl/api/sessions/$sid", token)
            assertEquals("GET /api/sessions/$sid failed", 200, detCode)
            val items = json.parseToJsonElement(detBody).jsonObject["items"]?.jsonArray ?: JsonArray(emptyList())
            messageCounts[sid] = items.size
        }

        return ServerLedgerState(
            projectCount = projects.size,
            activeSessionCount = activeCount,
            archivedSessionCount = archivedCount,
            sessionMessageCounts = messageCounts,
        )
    }

    @Test
    fun briefingHomeGuideDrivesRealMainActivityAgainstLiveServerWithoutMutatingSessionsOrMessages() {
        val args = InstrumentationRegistry.getArguments()
        val serverUrl = args.getString("afdesk_server_url")?.trim().orEmpty().trimEnd('/')
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val token = args.getString("afdesk_token")?.trim().orEmpty()
        require(serverUrl.isNotEmpty() && pairUri.isNotEmpty()) {
            "Missing required instrumentation arguments 'afdesk_server_url' and 'afdesk_pair_uri'"
        }

        val (healthCode, healthBody) = httpGet("$serverUrl/api/health", token)
        assertEquals("Expected HTTP 200 from live af-desk-server /api/health", 200, healthCode)
        val serverVersion = json.parseToJsonElement(healthBody).jsonObject["version"]?.jsonPrimitive?.contentOrNull.orEmpty()
        assertTrue("Expected non-blank server version from /api/health", serverVersion.isNotBlank())

        val seeded = readServerLedgerState(serverUrl, token)
        assertTrue("Expected at least 2 seeded projects on live server, got ${seeded.projectCount}", seeded.projectCount >= 2)
        assertTrue("Expected at least 2 active sessions on live server, got ${seeded.activeSessionCount}", seeded.activeSessionCount >= 2)
        assertTrue("Expected at least 1 archived session on live server, got ${seeded.archivedSessionCount}", seeded.archivedSessionCount >= 1)
        Log.i(
            "BriefingHomeGuideE2E",
            "SEEDED serverUrl=$serverUrl version=$serverVersion projects=${seeded.projectCount} activeSessions=${seeded.activeSessionCount} archivedSessions=${seeded.archivedSessionCount} messageCounts=${seeded.sessionMessageCounts}",
        )

        val example1 = "주요 폴더와 처음 읽을 파일을 알려 줘"
        val example2 = "최근 변경에서 주의할 부분을 짚어 줘"
        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)
        lateinit var beforeExamples: ServerLedgerState

        ActivityScenario.launch<MainActivity>(launchIntent).use {
            val pairingLabels = listOf(
                "코드가 같습니다",
                "주소가 같습니다",
                "호스트 확인하고 연결",
                "이 권한으로 연결",
                "생체 인증 없이 완료",
                "완료",
                "홈으로",
                "닫기",
            )
            val deadlineMs = System.currentTimeMillis() + 45_000L
            while (System.currentTimeMillis() < deadlineMs) {
                if (hasAnyNodeWithText("무엇을 맡길까요?")) {
                    break
                }
                var clicked = false
                for (label in pairingLabels) {
                    if (hasAnyNodeWithText(label)) {
                        Log.i("BriefingHomeGuideE2E", "PAIRING_CLICK label=$label")
                        val node = composeRule.onAllNodesWithText(label).onFirst()
                        runCatching { node.performScrollTo() }
                        node.performClick()
                        composeRule.waitForIdle()
                        clicked = true
                        break
                    }
                }
                if (!clicked) {
                    Thread.sleep(300L)
                }
            }

            waitForText("무엇을 맡길까요?", timeoutMs = 20_000L)
            waitForText("다른 프로젝트 최신 대화", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText("보관된 대화").assertCountEquals(0)

            composeRule.onNodeWithTag("home-project-target-picker").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            waitForText("agentflow-desk", timeoutMs = 10_000L)
            composeRule.onAllNodesWithText("agentflow-desk").onFirst().performClick()
            composeRule.waitForIdle()

            waitForText("로그인 오류 확인", timeoutMs = 10_000L)
            composeRule.onAllNodesWithText("보관된 대화").assertCountEquals(0)
            composeRule.onAllNodesWithText("다른 프로젝트 최신 대화").assertCountEquals(0)

            val allConversationsBounds = composeRule.onNodeWithText("전체 대화")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            assertTrue("All conversations width >= 44dp", (allConversationsBounds.right - allConversationsBounds.left).value >= 44f)
            assertTrue("All conversations height >= 44dp", (allConversationsBounds.bottom - allConversationsBounds.top).value >= 44f)

            val recentBounds = composeRule.onNodeWithText("로그인 오류 확인")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            assertTrue("Recent card width >= 44dp", (recentBounds.right - recentBounds.left).value >= 44f)
            assertTrue("Recent card height >= 44dp", (recentBounds.bottom - recentBounds.top).value >= 44f)

            val ex1Bounds = composeRule.onNodeWithText(example1).assertIsDisplayed().getUnclippedBoundsInRoot()
            val ex2Bounds = composeRule.onNodeWithText(example2).assertIsDisplayed().getUnclippedBoundsInRoot()
            val hintBounds = composeRule.onNodeWithText("누르면 입력창에서 수정할 수 있어요.")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            val pickerBounds = composeRule.onNodeWithTag("home-project-target-picker")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            assertTrue("Examples must not overlap horizontally", ex1Bounds.right.value <= ex2Bounds.left.value)
            assertTrue("Example 1 width >= 44dp", (ex1Bounds.right - ex1Bounds.left).value >= 44f)
            assertTrue("Example 1 height >= 44dp", (ex1Bounds.bottom - ex1Bounds.top).value >= 44f)
            assertTrue("Example 2 width >= 44dp", (ex2Bounds.right - ex2Bounds.left).value >= 44f)
            assertTrue("Example 2 height >= 44dp", (ex2Bounds.bottom - ex2Bounds.top).value >= 44f)
            Log.i(
                "BriefingHomeGuideE2E",
                "VIEWPORT_BOUNDS hintBottom=${hintBounds.bottom.value} pickerTop=${pickerBounds.top.value}",
            )
            assertTrue(
                "Helper hint must remain unclipped above picker bar (hintBottom=${hintBounds.bottom.value}, pickerTop=${pickerBounds.top.value})",
                hintBounds.bottom.value <= pickerBounds.top.value,
            )

            beforeExamples = readServerLedgerState(serverUrl, token)
            Log.i(
                "BriefingHomeGuideE2E",
                "BEFORE_EXAMPLES serverUrl=$serverUrl projects=${beforeExamples.projectCount} activeSessions=${beforeExamples.activeSessionCount} archivedSessions=${beforeExamples.archivedSessionCount} messageCounts=${beforeExamples.sessionMessageCounts}",
            )

            composeRule.onNodeWithText(example1).performClick()
            composeRule.waitForIdle()
            composeRule.onNode(hasSetTextAction()).assertTextEquals(example1).assertIsFocused()
            composeRule.onAllNodesWithText(example2).assertCountEquals(0)

            composeRule.onNode(hasSetTextAction()).performTextClearance()
            composeRule.waitForIdle()
            waitForText(example2, timeoutMs = 10_000L)

            composeRule.onNodeWithText(example2).performClick()
            composeRule.waitForIdle()
            composeRule.onNode(hasSetTextAction()).assertTextEquals(example2).assertIsFocused()
            composeRule.onAllNodesWithText(example1).assertCountEquals(0)

            val afterExamples = readServerLedgerState(serverUrl, token)
            Log.i(
                "BriefingHomeGuideE2E",
                "AFTER_EXAMPLES serverUrl=$serverUrl projects=${afterExamples.projectCount} activeSessions=${afterExamples.activeSessionCount} archivedSessions=${afterExamples.archivedSessionCount} messageCounts=${afterExamples.sessionMessageCounts}",
            )
            assertEquals("Server project count must remain unchanged", beforeExamples.projectCount, afterExamples.projectCount)
            assertEquals("Server active session count must remain unchanged", beforeExamples.activeSessionCount, afterExamples.activeSessionCount)
            assertEquals("Server archived session count must remain unchanged", beforeExamples.archivedSessionCount, afterExamples.archivedSessionCount)
            assertEquals("Server session message counts must remain unchanged", beforeExamples.sessionMessageCounts, afterExamples.sessionMessageCounts)

            composeRule.onNode(hasSetTextAction()).performTextClearance()
            composeRule.waitForIdle()
            waitForText("로그인 오류 확인", timeoutMs = 10_000L)
            composeRule.onNodeWithText("로그인 오류 확인").assertIsDisplayed().performClick()
            composeRule.waitForIdle()

            waitForText("아직 대화 내용이 없습니다", timeoutMs = 15_000L)
            composeRule.onAllNodesWithText("무엇을 맡길까요?").assertCountEquals(0)
            composeRule.onAllNodesWithText("로그인 오류 확인").onFirst().assertIsDisplayed()
            composeRule.onAllNodesWithText("agentflow-desk").onFirst().assertIsDisplayed()
        }

        val afterOpenSession = readServerLedgerState(serverUrl, token)
        Log.i(
            "BriefingHomeGuideE2E",
            "AFTER_OPEN_SESSION serverUrl=$serverUrl projects=${afterOpenSession.projectCount} activeSessions=${afterOpenSession.activeSessionCount} archivedSessions=${afterOpenSession.archivedSessionCount} messageCounts=${afterOpenSession.sessionMessageCounts}",
        )
        assertEquals("Server project count must remain unchanged after opening session", beforeExamples.projectCount, afterOpenSession.projectCount)
        assertEquals("Server active session count must remain unchanged after opening session", beforeExamples.activeSessionCount, afterOpenSession.activeSessionCount)
        assertEquals("Server archived session count must remain unchanged after opening session", beforeExamples.archivedSessionCount, afterOpenSession.archivedSessionCount)
        assertEquals("Server session message counts must remain unchanged after opening session", beforeExamples.sessionMessageCounts, afterOpenSession.sessionMessageCounts)
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            hasAnyNodeWithText(text)
        }
    }
}
