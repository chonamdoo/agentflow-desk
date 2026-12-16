package com.agentflow.mobile.e2e

import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import android.util.Log
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDisplayed
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleCallback
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.core.model.ProjectSessionSummary
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class ProjectSessionStarterRealServerE2eTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val json = Json { ignoreUnknownKeys = true }
    private val screenList get() = composeRule.onNode(
        hasScrollToNodeAction() and SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange),
    )
    private var deadlineMs = 0L

    private data class SessionLedgerSnapshot(
        val itemCount: Int,
        val status: String,
    )

    @Test
    fun starterCardsAndGuidePrefillWithoutPrematureSendAgainstRealServer() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val projectName = args.getString("afdesk_project_name")?.trim().orEmpty().ifEmpty { "Starter Project" }
        val sessionTitle = args.getString("afdesk_session_title")?.trim().orEmpty().ifEmpty { "Starter Empty Session" }
        val sessionId = args.getString("afdesk_session_id")?.trim().orEmpty()
        val baseUrl = args.getString("afdesk_base_url")?.trim().orEmpty().trimEnd('/')
        val adminToken = args.getString("afdesk_admin_token")?.trim().orEmpty()
        val seededIssueNumber = args.getString("afdesk_issue_number")?.trim().orEmpty()
        val mode = args.getString("afdesk_mode")?.trim().orEmpty().ifEmpty { "standard" }
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }
        require(baseUrl.isNotEmpty() && sessionId.isNotEmpty()) {
            "Missing required instrumentation arguments 'afdesk_base_url' and 'afdesk_session_id' for server-side zero-side-effects verification"
        }

        val initialLedger = readSessionLedgerSnapshot(baseUrl, adminToken, sessionId)
        assertFalse(
            "Seeded starter session must not have an active turn before user interaction",
            ProjectSessionSummary.isActiveTurnStatus(initialLedger.status),
        )

        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), instrumentation.targetContext, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        val monitor = ActivityLifecycleMonitorRegistry.getInstance()
        val activities = mutableSetOf<MainActivity>()
        val observer = ActivityLifecycleCallback { activity, stage ->
            if (activity is MainActivity) {
                activities.add(activity)
                Log.i(
                    "StarterJourney",
                    "activity=${System.identityHashCode(activity)} stage=$stage finishing=${activity.isFinishing} destroyed=${activity.isDestroyed}",
                )
            }
        }
        deadlineMs = SystemClock.elapsedRealtime() + 45_000L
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

            scrollToTag("project_session_starter_root")
            waitForText("무엇을 도와드릴까요?")

            scrollToTag("starter_guide_toggle")
            composeRule.onNodeWithTag("starter_guide_toggle").assertIsEnabled().performClick()
            scrollToTag("starter_guide_body")
            composeRule.onNodeWithTag("starter_guide_body").assertIsDisplayed()
            scrollToTag("starter_guide_toggle")
            composeRule.onNodeWithTag("starter_guide_toggle").performClick()

            if (seededIssueNumber.isNotEmpty()) {
                scrollToTag("starter_issue_view_$seededIssueNumber")
                composeRule.onNodeWithTag("starter_issue_view_$seededIssueNumber").assertIsEnabled().performClick()
                composeRule.waitUntil("Starter issue detail sheet visible", remainingMs()) {
                    runCatching { composeRule.onNodeWithTag("starter_issue_detail_sheet").isDisplayed() }.getOrDefault(false)
                }
                composeRule.onNodeWithTag("starter_detail_close").performScrollTo().performClick()
            }

            if (mode == "readonly") {
                scrollToTag("starter_example_run_project")
                composeRule.onNodeWithTag("starter_example_run_project").assertIsNotEnabled()
            } else {
                scrollToTag("starter_example_run_project")
                composeRule.onNodeWithTag("starter_example_run_project").assertIsEnabled().performClick()
                composeRule.waitUntil("Composer prefilled without sending", remainingMs()) {
                    runCatching {
                        composeRule.onNodeWithTag("composer-input")
                            .assertTextContains("프로젝트 실행 방법", substring = true)
                        true
                    }.getOrDefault(false)
                }
                assertEquals(0, composeRule.onAllNodesWithTag("starter_example_run_project").fetchSemanticsNodes().size)
            }

            val afterLedger = readSessionLedgerSnapshot(baseUrl, adminToken, sessionId)
            assertEquals(
                "Starter selection must not send or mutate server messages",
                initialLedger.itemCount,
                afterLedger.itemCount,
            )
            assertEquals(
                "Starter selection must not mutate server session status",
                initialLedger.status,
                afterLedger.status,
            )
            assertFalse(
                "Starter selection must not start an active turn on the server",
                ProjectSessionSummary.isActiveTurnStatus(afterLedger.status),
            )
        }
        assertTrue("Starter journey exceeded 45s", SystemClock.elapsedRealtime() <= deadlineMs)
    }

    private fun remainingMs() = (deadlineMs - SystemClock.elapsedRealtime()).coerceAtLeast(1L)

    private fun disengageChatAutoFollow() {
        runCatching { screenList.performTouchInput { swipeDown() } }
    }

    private fun scrollToTag(tag: String) {
        disengageChatAutoFollow()
        runCatching { screenList.performScrollToNode(hasTestTag(tag)) }
        runCatching { composeRule.onNodeWithTag(tag).performScrollTo() }
    }

    private fun waitForText(text: String, substring: Boolean = false) {
        composeRule.waitUntil("Visible: $text", remainingMs()) {
            runCatching {
                composeRule.onNodeWithText(text, substring = substring).isDisplayed()
            }.getOrDefault(false)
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
        scrollToButton("홈으로").performTouchInput { click() }
    }

    private fun openProjectSession(projectName: String, sessionTitle: String) {
        waitForText("홈")
        val tab = SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)
        composeRule.onNode(tab and hasText("프로젝트")).assertIsDisplayed().assertIsEnabled().performClick()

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
        composeRule.waitUntil("Starter root visible", remainingMs()) {
            runCatching {
                disengageChatAutoFollow()
                runCatching { screenList.performScrollToNode(hasTestTag("project_session_starter_root")) }
                composeRule.onNodeWithTag("project_session_starter_root").isDisplayed()
            }.getOrDefault(false)
        }
    }

    private fun readSessionLedgerSnapshot(baseUrl: String, token: String, sessionId: String): SessionLedgerSnapshot {
        val conn = (URL("$baseUrl/api/sessions/$sessionId").openConnection() as HttpURLConnection).apply {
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
        assertEquals("GET /api/sessions/$sessionId failed", 200, code)
        val root = json.parseToJsonElement(body).jsonObject
        val items = root["items"] as? JsonArray
            ?: error("Missing 'items' array in GET /api/sessions/$sessionId response")
        val sessionObj = root["session"] as? JsonObject
            ?: error("Missing 'session' object in GET /api/sessions/$sessionId response")
        val status = sessionObj["status"]?.jsonPrimitive?.contentOrNull?.trim()
            ?.takeIf { it.isNotEmpty() }
            ?: error("Missing 'session.status' in GET /api/sessions/$sessionId response")
        return SessionLedgerSnapshot(itemCount = items.size, status = status)
    }
}
