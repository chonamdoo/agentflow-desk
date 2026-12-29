package com.agentflow.mobile.e2e

import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDisplayed
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleCallback
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class ProjectSessionRecallRealServerE2eTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val json = Json { ignoreUnknownKeys = true }
    private val screenList
        get() = composeRule.onNode(
            hasScrollToNodeAction() and SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange),
        )
    private var deadlineMs = 0L

    @Test
    fun ownerSearchSourceVerifyOneShotQuoteAndIdentifierOnlyAuditAgainstRealServer() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val baseUrl = args.getString("afdesk_base_url")?.trim().orEmpty().trimEnd('/')
        val adminToken = args.getString("afdesk_admin_token")?.trim().orEmpty()
        val projectId = args.getString("afdesk_project_id")?.trim().orEmpty()
        val projectName = args.getString("afdesk_project_name")?.trim().orEmpty().ifEmpty { "Recall Project" }
        val sessionId = args.getString("afdesk_session_id")?.trim().orEmpty()
        val sessionTitle = args.getString("afdesk_session_title")?.trim().orEmpty().ifEmpty { "Recall Target Session" }
        val seedQuery = args.getString("afdesk_seed_query")?.trim().orEmpty()
        val seedSessionId = args.getString("afdesk_seed_session_id")?.trim().orEmpty()
        val seedItemId = args.getString("afdesk_seed_item_id")?.trim().orEmpty()
        val mode = args.getString("afdesk_mode")?.trim().orEmpty().ifEmpty { "standard" }

        require(pairUri.isNotEmpty()) { "Missing required instrumentation argument 'afdesk_pair_uri'" }
        require(baseUrl.isNotEmpty()) { "Missing required instrumentation argument 'afdesk_base_url'" }
        require(projectId.isNotEmpty()) { "Missing required instrumentation argument 'afdesk_project_id'" }
        require(sessionId.isNotEmpty()) { "Missing required instrumentation argument 'afdesk_session_id'" }
        require(seedQuery.isNotEmpty()) { "Missing required instrumentation argument 'afdesk_seed_query'" }
        require(seedSessionId.isNotEmpty() && seedItemId.isNotEmpty()) {
            "Missing required instrumentation arguments 'afdesk_seed_session_id' and 'afdesk_seed_item_id'"
        }

        verifySnapshotCapabilitiesSchema(baseUrl, adminToken)
        val seededSourceText = verifySeededOwnerSourceSchema(baseUrl, adminToken, seedSessionId, seedItemId)
        val baselineAuditIds = readAuditEntries(baseUrl, adminToken)
            .mapNotNull { it["auditId"]?.jsonPrimitive?.contentOrNull }
            .toSet()
        val initialLedgerCount = readSessionItemCount(baseUrl, adminToken, sessionId)

        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), instrumentation.targetContext, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        val monitor = ActivityLifecycleMonitorRegistry.getInstance()
        val activities = mutableSetOf<MainActivity>()
        val observer = ActivityLifecycleCallback { activity, _ ->
            if (activity is MainActivity) {
                activities.add(activity)
            }
        }
        deadlineMs = SystemClock.elapsedRealtime() + 60_000L
        val teardown = AutoCloseable {
            try {
                composeRule.waitUntil("MainActivity DESTROYED", 15_000L) {
                    composeRule.runOnUiThread {
                        activities.forEach { if (!it.isFinishing && !it.isDestroyed) it.finish() }
                        activities.all { it.isDestroyed && monitor.getLifecycleStageOf(it) == Stage.DESTROYED }
                    }
                }
            } finally {
                monitor.removeLifecycleCallback(observer)
            }
        }
        monitor.addLifecycleCallback(observer)
        teardown.use {
            val launched = instrumentation.startActivitySync(intent) as MainActivity
            composeRule.waitUntil("MainActivity RESUMED", remainingMs()) {
                composeRule.runOnUiThread {
                    launched in activities && monitor.getLifecycleStageOf(launched) == Stage.RESUMED &&
                        !launched.isFinishing && !launched.isDestroyed
                }
            }
            completePairing(mode)
            openProjectSession(projectName, sessionTitle)

            composeRule.onNodeWithContentDescription("대화 정보").performClick()
            waitForTag("project-session-recall-search-button")
            composeRule.onNodeWithTag("project-session-recall-search-button").assertIsEnabled().performClick()

            waitForTag("recall-search-sheet")
            composeRule.onNodeWithTag("recall-search-input").performTextInput(seedQuery)
            composeRule.onNodeWithTag("recall-search-submit").assertIsEnabled().performClick()

            waitForTag("recall-hit-$seedItemId")
            composeRule.onNodeWithTag("recall-hit-$seedItemId").performClick()

            waitForTag("recall-source-verbatim-text")
            composeRule.onNodeWithText(seededSourceText, substring = true).assertIsDisplayed()

            if (mode == "readonly") {
                composeRule.onNodeWithTag("recall-action-quote-once").assertIsNotEnabled()
                composeRule.onNodeWithTag("recall-action-approve-memory").assertIsNotEnabled()
                composeRule.onNodeWithTag("recall-search-close").performClick()
            } else {
                composeRule.onNodeWithTag("recall-action-quote-once").assertIsEnabled().performClick()
                waitForTag("recall-quote-chip-$seedItemId")
                composeRule.onNodeWithTag("recall-quote-chip-$seedItemId").assertIsDisplayed()
            }

            assertEquals(
                "Inspecting and attaching quote must not prematurely mutate target session ledger",
                initialLedgerCount,
                readSessionItemCount(baseUrl, adminToken, sessionId),
            )
            verifyNewUiAuditEntryIsIdentifierOnly(
                baseUrl = baseUrl,
                token = adminToken,
                baselineAuditIds = baselineAuditIds,
                expectedItemId = seedItemId,
                forbiddenTexts = listOf(seededSourceText, seedQuery),
            )
        }
        assertTrue("Recall E2E journey exceeded 60s", SystemClock.elapsedRealtime() <= deadlineMs)
    }

    private fun remainingMs() = (deadlineMs - SystemClock.elapsedRealtime()).coerceAtLeast(1L)

    private fun httpGetJson(url: String, token: String): Pair<Int, JsonObject> {
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 5_000
            readTimeout = 5_000
            if (token.isNotBlank()) {
                setRequestProperty("Authorization", "Bearer $token")
            }
        }
        val code = conn.responseCode
        val stream = if (code in 200..299) conn.inputStream else conn.errorStream
        val body = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
        conn.disconnect()
        val obj = json.parseToJsonElement(body).jsonObject
        return code to obj
    }

    private fun verifySnapshotCapabilitiesSchema(baseUrl: String, token: String) {
        val (code, root) = httpGetJson("$baseUrl/api/snapshot", token)
        assertEquals("GET /api/snapshot must return 200", 200, code)
        val capabilities = root["capabilities"] as? JsonObject
            ?: error("Missing 'capabilities' object in GET /api/snapshot")
        assertEquals(
            "Expected capabilities.schema == 1",
            1,
            capabilities["schema"]?.jsonPrimitive?.intOrNull,
        )
        val items = capabilities["items"] as? JsonObject
            ?: error("Missing 'capabilities.items' object in GET /api/snapshot")
        val quoteCap = items["sessions.conversation_quote"] as? JsonObject
            ?: error("Missing 'sessions.conversation_quote' entry in capabilities.items")
        assertEquals(
            "Expected sessions.conversation_quote state == available",
            "available",
            quoteCap["state"]?.jsonPrimitive?.contentOrNull,
        )
    }

    private fun verifySeededOwnerSourceSchema(
        baseUrl: String,
        token: String,
        sessionId: String,
        itemId: String,
    ): String {
        val (code, root) = httpGetJson("$baseUrl/api/sessions/$sessionId/items/$itemId/source", token)
        assertEquals("GET /api/sessions/$sessionId/items/$itemId/source must return 200", 200, code)
        assertEquals(sessionId, root["sessionId"]?.jsonPrimitive?.contentOrNull)
        assertEquals(itemId, root["itemId"]?.jsonPrimitive?.contentOrNull)
        assertEquals("owner", root["speakerOrigin"]?.jsonPrimitive?.contentOrNull)
        val rev = root["contentRevision"]?.jsonPrimitive?.intOrNull ?: 0
        assertTrue("Expected contentRevision >= 1", rev >= 1)
        val sha = root["contentSha256"]?.jsonPrimitive?.contentOrNull.orEmpty()
        assertEquals("Expected 64-char sha256", 64, sha.length)
        val text = root["text"]?.jsonPrimitive?.contentOrNull?.trim().orEmpty()
        assertTrue("Expected non-empty owner source text", text.isNotEmpty())
        return text
    }

    private fun readSessionItemCount(baseUrl: String, token: String, sessionId: String): Int {
        val (code, root) = httpGetJson("$baseUrl/api/sessions/$sessionId", token)
        assertEquals("GET /api/sessions/$sessionId must return 200", 200, code)
        val items = root["items"] as? JsonArray
            ?: error("Missing 'items' array in GET /api/sessions/$sessionId")
        return items.size
    }

    private fun readAuditEntries(baseUrl: String, token: String): List<JsonObject> {
        val (code, root) = httpGetJson("$baseUrl/api/recall/audit?limit=50", token)
        assertEquals("GET /api/recall/audit must return 200", 200, code)
        val items = root["items"] as? JsonArray
            ?: error("Missing 'items' array in GET /api/recall/audit")
        return items.map { it.jsonObject }
    }

    private fun verifyNewUiAuditEntryIsIdentifierOnly(
        baseUrl: String,
        token: String,
        baselineAuditIds: Set<String>,
        expectedItemId: String,
        forbiddenTexts: List<String>,
    ) {
        val allowedKeys = setOf(
            "auditId",
            "actor",
            "action",
            "sourceSessionId",
            "sourceItemId",
            "memoryId",
            "targetSessionId",
            "clientMessageId",
            "at",
            "decision",
            "reasonCode",
        )
        val entries = readAuditEntries(baseUrl, token)
        val newEntries = entries.filter { entry ->
            val id = entry["auditId"]?.jsonPrimitive?.contentOrNull.orEmpty()
            id.isNotEmpty() && id !in baselineAuditIds
        }
        assertTrue(
            "Expected at least one NEW source_read audit entry created by the UI for item $expectedItemId",
            newEntries.any { entry ->
                entry["action"]?.jsonPrimitive?.contentOrNull == "source_read" &&
                    entry["sourceItemId"]?.jsonPrimitive?.contentOrNull == expectedItemId
            },
        )
        entries.forEach { obj ->
            val unexpectedKeys = obj.keys - allowedKeys
            assertTrue("Audit entry contains disallowed keys: $unexpectedKeys", unexpectedKeys.isEmpty())
            assertTrue("Audit entry must include auditId", !obj["auditId"]?.jsonPrimitive?.contentOrNull.isNullOrBlank())
            assertTrue("Audit entry must include action", !obj["action"]?.jsonPrimitive?.contentOrNull.isNullOrBlank())
            assertTrue("Audit entry must include decision", !obj["decision"]?.jsonPrimitive?.contentOrNull.isNullOrBlank())
            obj.values.forEach { value ->
                val raw = value.toString()
                forbiddenTexts.filter { it.isNotEmpty() }.forEach { forbidden ->
                    assertFalse("Audit entry value must never contain raw text or query", raw.contains(forbidden))
                }
            }
        }
    }

    private fun disengageChatAutoFollow() {
        runCatching { screenList.performTouchInput { swipeDown() } }
    }

    private fun scrollToTag(tag: String) {
        disengageChatAutoFollow()
        runCatching { screenList.performScrollToNode(hasTestTag(tag)) }
        runCatching { composeRule.onNodeWithTag(tag).performScrollTo() }
    }

    private fun waitForTag(tag: String) {
        composeRule.waitUntil("Visible tag: $tag", remainingMs()) {
            runCatching { composeRule.onNodeWithTag(tag).isDisplayed() }.getOrDefault(false)
        }
    }

    private fun waitForText(text: String, substring: Boolean = false) {
        composeRule.waitUntil("Visible: $text", remainingMs()) {
            runCatching { composeRule.onNodeWithText(text, substring = substring).isDisplayed() }.getOrDefault(false)
        }
    }

    private fun scrollToButton(label: String) =
        run {
            runCatching { screenList.performScrollToNode(hasText(label)) }
            composeRule.onNodeWithText(label).performScrollTo().assertIsDisplayed().assertIsEnabled()
        }

    private fun completePairing(mode: String) {
        waitForText("호스트 확인")
        composeRule.onNode(hasText("코드가 같습니다") or hasText("주소가 같습니다"))
            .assertIsDisplayed().assertIsEnabled().performClick()

        waitForText("QR 읽기")
        scrollToButton("호스트 확인하고 연결").performClick()

        waitForText("이 기기의 권한")
        val expectedScopeLabel = if (mode == "readonly") "읽기 전용" else "표준 접근 · 조회·승인"
        waitForText(expectedScopeLabel)
        scrollToButton("이 권한으로 연결").performClick()

        composeRule.waitUntil("Permission registration", remainingMs()) {
            val failed = runCatching { composeRule.onNodeWithText("연결하지 못했습니다").isDisplayed() }.getOrDefault(false)
            check(!failed) { "Pairing failed against the real server" }
            runCatching { composeRule.onNodeWithText("권한 등록").isDisplayed() }.getOrDefault(false)
        }
        waitForText("지문 인증 등록")
        scrollToButton("완료").performTouchInput { click() }

        waitForText("연결됨")
        scrollToButton("대화로").performTouchInput { click() }
    }

    private fun openProjectSession(projectName: String, sessionTitle: String) {
        val tab = SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)
        composeRule.waitUntil("Project tab visible", remainingMs()) {
            composeRule.onAllNodes(tab and hasContentDescription("프로젝트")).fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNode(tab and hasContentDescription("프로젝트")).assertIsDisplayed().assertIsEnabled().performClick()

        composeRule.waitUntil("Project visible: $projectName", remainingMs()) {
            runCatching {
                runCatching { screenList.performScrollToNode(hasText(projectName, substring = true)) }
                composeRule.onNodeWithText(projectName, substring = true).isDisplayed()
            }.getOrDefault(false)
        }
        composeRule.onNodeWithText(projectName, substring = true).performScrollTo().performClick()

        waitForText("활성 대화", substring = true)
        composeRule.onNodeWithText("활성 대화", substring = true).performScrollTo().performClick()

        composeRule.waitUntil("Session visible: $sessionTitle", remainingMs()) {
            runCatching {
                val activeChats = composeRule.onAllNodesWithText("활성 대화", substring = true)
                if (activeChats.fetchSemanticsNodes().isNotEmpty()) {
                    runCatching { activeChats[0].performClick() }
                }
                runCatching { screenList.performScrollToNode(hasText(sessionTitle, substring = true)) }
                composeRule.onNodeWithText(sessionTitle, substring = true).isDisplayed()
            }.getOrDefault(false)
        }
        composeRule.onNodeWithText(sessionTitle, substring = true).performScrollTo().performClick()
        waitForText(sessionTitle, substring = true)
    }
}
