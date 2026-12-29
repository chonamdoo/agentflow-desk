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
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasContentDescription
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
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleCallback
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.domain.starter.StarterIssuesDraftPolicy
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
import org.junit.Assert.assertThrows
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
        val projectId: String,
    )

    private data class LinkedIssue(
        val number: String,
        val repo: String,
        val title: String,
        val linkedSessionCount: Int,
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
        require(seededIssueNumber.isNotEmpty()) {
            "Missing instrumentation argument 'afdesk_issue_number' for an eligible linked open issue"
        }

        val initialLedger = readSessionLedgerSnapshot(baseUrl, adminToken, sessionId)
        val linkedIssue = readEligibleLinkedIssue(baseUrl, adminToken, initialLedger.projectId, seededIssueNumber)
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
        deadlineMs = SystemClock.elapsedRealtime() + 75_000L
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

            openIssueDetailAndVerifyMetadata(linkedIssue)
            if (mode == "readonly") {
                composeRule.onNodeWithTag("starter_detail_fill_draft").performScrollTo().assertIsNotEnabled()
                composeRule.onNodeWithTag("starter_detail_close").performScrollTo().performClick()
                waitForTagAbsent("starter_issue_detail_sheet")
                scrollToTag("starter_issue_draft_${linkedIssue.number}")
                composeRule.onNodeWithTag("starter_issue_draft_${linkedIssue.number}").assertIsNotEnabled()
            } else {
                composeRule.onNodeWithTag("starter_detail_close").performScrollTo().performClick()
                waitForTagAbsent("starter_issue_detail_sheet")
                waitForTagAbsent("starter_selected_issue_banner")
                assertEquals("Closing the detail must leave the draft empty", "", composerText())
                val starterChoiceTags = listOf("starter_issue_draft_${linkedIssue.number}", "starter_example_run_project")
                starterChoiceTags.forEach { assertStarterChoiceExposed(it) }

                openIssueDetailAndVerifyMetadata(linkedIssue)
                composeRule.onNodeWithTag("starter_detail_fill_draft").performScrollTo().assertIsEnabled().performClick()
                waitForTagAbsent("starter_issue_detail_sheet")
                val issueDraft = "#${linkedIssue.number} "
                waitForComposerText(issueDraft)
                composeRule.onNodeWithTag("starter_selected_issue_banner").assertIsDisplayed()

                val editedSuffix = "원인과 재현 조건을 정리해 줘"
                composeRule.onNodeWithTag("composer-input").performTextInput(editedSuffix)
                waitForComposerText(issueDraft + editedSuffix)
                composeRule.onNodeWithTag("starter_selected_issue_banner").assertIsDisplayed()
                assertStarterChoicesCollapsed(starterChoiceTags)
                assertEquals(
                    "Filling and editing an issue draft must not mutate the server session",
                    initialLedger,
                    readSessionLedgerSnapshot(baseUrl, adminToken, sessionId),
                )
                assertEquals(issueDraft + editedSuffix, composerText())

                composeRule.onNodeWithTag("composer-input").performTextClearance()
                waitForComposerText("")
                waitForTagAbsent("starter_selected_issue_banner")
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
                assertStarterChoicesCollapsed(
                    listOf("starter_issue_draft_${linkedIssue.number}", "starter_example_run_project"),
                )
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
        assertTrue("Starter journey exceeded 75s", SystemClock.elapsedRealtime() <= deadlineMs)
    }

    private fun remainingMs() = (deadlineMs - SystemClock.elapsedRealtime()).coerceAtLeast(1L)

    private fun openIssueDetailAndVerifyMetadata(issue: LinkedIssue) {
        val viewTag = "starter_issue_view_${issue.number}"
        composeRule.waitUntil("Linked issue card visible: ${issue.number}", remainingMs()) {
            scrollToTag(viewTag)
            runCatching { composeRule.onNodeWithTag(viewTag).isDisplayed() }.getOrDefault(false)
        }
        composeRule.onNodeWithTag(viewTag).assertIsEnabled().performClick()
        composeRule.waitUntil("Starter issue detail sheet visible", remainingMs()) {
            runCatching { composeRule.onNodeWithTag("starter_issue_detail_sheet").isDisplayed() }.getOrDefault(false)
        }
        val inSheet = hasAnyAncestor(hasTestTag("starter_issue_detail_sheet"))
        listOf(
            "#${issue.number}",
            issue.repo,
            StarterIssuesDraftPolicy.sanitizePlainTitle(issue.title),
            "${issue.linkedSessionCount}건",
        ).forEach { value ->
            composeRule.onNode(hasText(value) and inSheet).performScrollTo().assertIsDisplayed()
        }
    }

    private fun composerText(): String = composeRule.onNodeWithTag("composer-input")
        .fetchSemanticsNode()
        .config[SemanticsProperties.EditableText]
        .text

    private fun waitForComposerText(expected: String) {
        composeRule.waitUntil("Composer text: $expected", remainingMs()) {
            runCatching { composerText() == expected }.getOrDefault(false)
        }
    }

    private fun waitForTagAbsent(tag: String) {
        composeRule.waitUntil("Absent: $tag", remainingMs()) {
            composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isEmpty()
        }
    }

    private fun assertStarterChoiceExposed(tag: String) {
        composeRule.waitUntil("Starter choice exposed: $tag", remainingMs()) {
            scrollToTag(tag)
            runCatching { composeRule.onNodeWithTag(tag).isDisplayed() }.getOrDefault(false)
        }
        composeRule.onNodeWithTag(tag).assertIsEnabled()
    }

    private fun assertStarterChoicesCollapsed(tags: List<String>) {
        waitForCollapsedStarterHint()
        tags.forEach { tag ->
            assertEquals(
                "Collapsed starter section must not expose $tag",
                0,
                composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().size,
            )
            assertThrows("Full list traversal must not find $tag", AssertionError::class.java) {
                screenList.performScrollToNode(hasTestTag(tag))
            }
        }
        waitForCollapsedStarterHint()
    }

    private fun waitForCollapsedStarterHint() {
        val hintInStarter = hasTestTag("starter_collapsed_hint") and
            hasAnyAncestor(hasTestTag("project_session_starter_root"))
        composeRule.waitUntil("Starter section collapsed", remainingMs()) {
            scrollToTag("starter_collapsed_hint")
            runCatching { composeRule.onNode(hintInStarter).isDisplayed() }.getOrDefault(false)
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
        composeRule.waitUntil("Starter root visible", remainingMs()) {
            runCatching {
                disengageChatAutoFollow()
                runCatching { screenList.performScrollToNode(hasTestTag("project_session_starter_root")) }
                composeRule.onNodeWithTag("project_session_starter_root").isDisplayed()
            }.getOrDefault(false)
        }
    }

    private fun readEligibleLinkedIssue(
        baseUrl: String,
        token: String,
        projectId: String,
        number: String,
    ): LinkedIssue {
        val root = getJson(baseUrl, token, "/api/projects/$projectId/starter-issues?limit=3")
        assertEquals("Starter issues must be fresh and linked", "ok", root.requiredText("status"))
        val items = root["items"] as? JsonArray ?: error("Missing 'items' array in starter-issues response")
        val item = items.map { it.jsonObject }.singleOrNull { it.requiredText("number") == number }
            ?: error("Issue #$number is not an eligible linked issue on the isolated server")
        assertEquals("Eligible issue must be open", "open", item.requiredText("state"))
        val rawLinkedSessionCount = item.requiredText("linkedSessionCount")
        val linkedSessionCount = rawLinkedSessionCount.toIntOrNull()
            ?: error("linkedSessionCount is not an integer: $rawLinkedSessionCount")
        assertTrue("Eligible issue must have a linked session: $linkedSessionCount", linkedSessionCount > 0)
        return LinkedIssue(
            number = number,
            repo = item.requiredText("repo"),
            title = item.requiredText("title"),
            linkedSessionCount = linkedSessionCount,
        )
    }

    private fun JsonObject.requiredText(key: String): String =
        this[key]?.jsonPrimitive?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
            ?: error("Missing '$key' in server response")

    private fun getJson(baseUrl: String, token: String, path: String): JsonObject {
        val conn = (URL("$baseUrl$path").openConnection() as HttpURLConnection).apply {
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
        assertEquals("GET $path failed", 200, code)
        return json.parseToJsonElement(body).jsonObject
    }

    private fun readSessionLedgerSnapshot(baseUrl: String, token: String, sessionId: String): SessionLedgerSnapshot {
        val root = getJson(baseUrl, token, "/api/sessions/$sessionId")
        val items = root["items"] as? JsonArray
            ?: error("Missing 'items' array in GET /api/sessions/$sessionId response")
        val sessionObj = root["session"] as? JsonObject
            ?: error("Missing 'session' object in GET /api/sessions/$sessionId response")
        return SessionLedgerSnapshot(
            itemCount = items.size,
            status = sessionObj.requiredText("status"),
            projectId = sessionObj.requiredText("projectId"),
        )
    }
}
