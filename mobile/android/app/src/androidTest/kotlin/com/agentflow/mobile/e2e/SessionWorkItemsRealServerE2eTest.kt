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
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleCallback
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import java.io.OutputStreamWriter
import java.net.HttpURLConnection
import java.net.URL
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class SessionWorkItemsRealServerE2eTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val screenList get() = composeRule.onNode(
        hasScrollToNodeAction() and SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange),
    )
    private var deadlineMs = 0L

    @Test
    fun sessionWorkItemsAndHistoryEndToEndAgainstRealServer() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val sessionTitle = args.getString("afdesk_session_title")?.trim().orEmpty().ifEmpty { "C52 Real Session" }
        val secondSessionTitle = args.getString("afdesk_second_session_title")?.trim().orEmpty()
        val sessionId = args.getString("afdesk_session_id")?.trim().orEmpty()
        val baseUrl = args.getString("afdesk_base_url")?.trim().orEmpty()
        val adminToken = args.getString("afdesk_admin_token")?.trim().orEmpty()
        val seededTitle = args.getString("afdesk_seeded_title")?.trim().orEmpty().ifEmpty { "재시작 복구 기준 항목" }
        val mode = args.getString("afdesk_mode")?.trim().orEmpty().ifEmpty { "standard" }
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }

        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), instrumentation.targetContext, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        val monitor = ActivityLifecycleMonitorRegistry.getInstance()
        val activities = mutableSetOf<MainActivity>()
        val observer = ActivityLifecycleCallback { activity, stage ->
            if (activity is MainActivity) {
                activities.add(activity)
                Log.i(
                    "WorkItemsJourney",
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
            openProjectSession(sessionTitle)
            scrollToTag("session_work_items_card")
            waitForText("할 일")
            waitForText("완료 판정(run.done) · 보고 TODO · 봇 B2 체크리스트와 분리됨")
            scrollToText(seededTitle)
            waitForText(seededTitle)

            if (mode == "readonly") {
                scrollToTag("work_items_lock_notice")
                composeRule.onNodeWithTag("work_items_lock_notice").assertIsDisplayed()
                waitForText("보기만 권한(mobile:readonly)에서는 작업 항목 조회와 이력 확인만 가능합니다.")
                assertEquals(0, composeRule.onAllNodesWithTag("work_items_open_add_btn").fetchSemanticsNodes().size)
                scrollToTag("work_items_history_btn")
                composeRule.onNodeWithTag("work_items_history_btn").performClick()
                scrollToTag("work_items_history_panel")
                waitForText("종결·변경 감사 이력")
                return@use
            }

            scrollToTag("work_items_open_add_btn")
            composeRule.onNodeWithTag("work_items_open_add_btn").performClick()
            scrollToTag("work_items_title_input")
            composeRule.onNodeWithTag("work_items_title_input").performTextReplacement("모바일 신규 체크 항목")
            scrollToTag("work_items_save_btn")
            composeRule.onNodeWithTag("work_items_save_btn").performClick()
            composeRule.waitUntil("Created item visible", remainingMs()) {
                runCatching {
                    scrollToText("모바일 신규 체크 항목")
                    composeRule.onNodeWithText("모바일 신규 체크 항목").isDisplayed()
                }.getOrDefault(false)
            }

            if (baseUrl.isNotEmpty() && adminToken.isNotEmpty() && sessionId.isNotEmpty()) {
                val (code, body) = httpJson(
                    method = "GET",
                    url = "$baseUrl/api/sessions/$sessionId/work-items",
                    token = adminToken,
                    payload = null,
                )
                assertEquals(200, code)
                val itemId = Regex("\"id\":\"([^\"]+)\"[^\\}]*\"title\":\"모바일 신규 체크 항목\"")
                    .find(body)?.groupValues?.get(1)
                    ?: Regex("\"title\":\"모바일 신규 체크 항목\"[^\\}]*\"id\":\"([^\"]+)\"")
                        .find(body)?.groupValues?.get(1)
                assertNotNull("Expected created item id in server response", itemId)
                val targetId = itemId!!
                val (otherCode, _) = httpJson(
                    method = "PATCH",
                    url = "$baseUrl/api/sessions/$sessionId/work-items/$targetId",
                    token = adminToken,
                    payload = """{"status":"in_progress","expectedRevision":1,"idempotencyKey":"other-device-r1"}""",
                )
                assertEquals(200, otherCode)
                waitForRowText(targetId, "r2")
                waitForRowText(targetId, "진행 중")

                scrollToTag("work_item_verify_$targetId")
                composeRule.onNodeWithTag("work_item_verify_$targetId").assertIsNotEnabled()
                scrollToTag("work_item_evidence_input_$targetId")
                composeRule.onNodeWithTag("work_item_evidence_input_$targetId").performTextReplacement("c52-r2:mobile-verified-proof")
                scrollToTag("work_item_verify_$targetId")
                composeRule.onNodeWithTag("work_item_verify_$targetId").assertIsEnabled().performClick()
                composeRule.waitUntil("Conflict 409 visible", remainingMs()) {
                    runCatching {
                        scrollToTag("session_work_items_card")
                        composeRule.onNodeWithText("HTTP 409", substring = true).isDisplayed()
                    }.getOrDefault(false)
                }
                waitForRowText(targetId, "r3")
                waitForRowText(targetId, "차단")
                scrollToTag("work_item_evidence_input_$targetId")
                composeRule.onNodeWithTag("work_item_evidence_input_$targetId").assertTextContains("c52-r2:mobile-verified-proof")
                scrollToTag("work_item_verify_$targetId")
                composeRule.onNodeWithTag("work_item_verify_$targetId").assertIsEnabled().performClick()
                waitForRowText(targetId, "r4")
                waitForRowText(targetId, "완료 확인")
                waitForRowText(targetId, "종결 근거: c52-r2:mobile-verified-proof")
            }

            scrollToTag("work_items_history_btn")
            composeRule.onNodeWithTag("work_items_history_btn").performClick()
            composeRule.waitUntil("History entries visible", remainingMs()) {
                runCatching {
                    scrollToTag("work_items_history_panel")
                    composeRule.onNodeWithText("종결·변경 감사 이력").isDisplayed() &&
                        composeRule.onAllNodesWithText("사용자·호스트", substring = true).fetchSemanticsNodes().isNotEmpty()
                }.getOrDefault(false)
            }

            if (secondSessionTitle.isNotEmpty()) {
                val tabMatcher = SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)
                val backHeaderMatcher = hasText("프로젝트") and SemanticsMatcher("NotTab") { !tabMatcher.matches(it) }
                disengageChatAutoFollow()
                runCatching { screenList.performScrollToNode(backHeaderMatcher) }
                composeRule.onNode(backHeaderMatcher).performScrollTo().performClick()
                openSessionFromProjectTasks(secondSessionTitle)
                composeRule.waitUntil("Empty checklist stays hidden", remainingMs()) {
                    composeRule.onAllNodesWithTag("session_work_items_card").fetchSemanticsNodes().isEmpty()
                }
                composeRule.onNodeWithContentDescription("할 일").assertIsDisplayed().assertIsEnabled().performClick()
                composeRule.waitUntil("Todo sheet visible", remainingMs()) {
                    runCatching { composeRule.onNodeWithTag("session_todo_add_btn").isDisplayed() }.getOrDefault(false)
                }
                composeRule.onNodeWithTag("session_todo_close").performClick()

                disengageChatAutoFollow()
                runCatching { screenList.performScrollToNode(backHeaderMatcher) }
                composeRule.onNode(backHeaderMatcher).performScrollTo().performClick()
                openSessionFromProjectTasks(sessionTitle)
                scrollToText(seededTitle)
                waitForText(seededTitle)
                scrollToText("모바일 신규 체크 항목")
                waitForText("모바일 신규 체크 항목")
            }
        }
        assertTrue("WorkItems journey exceeded 45s", SystemClock.elapsedRealtime() <= deadlineMs)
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

    private fun scrollToText(text: String, substring: Boolean = false) {
        disengageChatAutoFollow()
        runCatching { screenList.performScrollToNode(hasText(text, substring = substring)) }
        runCatching { composeRule.onNodeWithText(text, substring = substring).performScrollTo() }
    }

    private fun waitForText(text: String, substring: Boolean = false) {
        composeRule.waitUntil("Visible: $text", remainingMs()) {
            runCatching {
                composeRule.onNodeWithText(text, substring = substring).isDisplayed()
            }.getOrDefault(false)
        }
    }

    private fun waitForRowText(itemId: String, text: String) {
        val matcher = hasText(text) and hasAnyAncestor(hasTestTag("work_item_row_$itemId"))
        composeRule.waitUntil("Visible in row $itemId: $text", remainingMs()) {
            runCatching {
                scrollToTag("work_item_row_$itemId")
                composeRule.onNode(matcher, useUnmergedTree = true).isDisplayed()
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

    private fun openProjectSession(sessionTitle: String) {
        val tab = SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)
        composeRule.waitUntil("Project tab visible", remainingMs()) {
            composeRule.onAllNodes(tab and hasContentDescription("프로젝트")).fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNode(tab and hasContentDescription("프로젝트")).assertIsDisplayed().assertIsEnabled().performClick()

        composeRule.waitUntil("Project visible", remainingMs()) {
            runCatching {
                runCatching { screenList.performScrollToNode(hasText("C52 Project", substring = true)) }
                composeRule.onNodeWithText("C52 Project", substring = true).isDisplayed()
            }.getOrDefault(false)
        }
        composeRule.onNodeWithText("C52 Project", substring = true).performScrollTo().performClick()

        waitForText("활성 대화", substring = true)
        composeRule.onNodeWithText("활성 대화", substring = true).performScrollTo().performClick()

        openSessionFromProjectTasks(sessionTitle)
    }

    private fun openSessionFromProjectTasks(sessionTitle: String) {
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
        composeRule.waitUntil("WorkItems card visible", remainingMs()) {
            runCatching {
                disengageChatAutoFollow()
                runCatching { screenList.performScrollToNode(hasTestTag("session_work_items_card")) }
                composeRule.onNode(hasTestTag("session_work_items_card")).isDisplayed()
            }.getOrDefault(false)
        }
    }

    private fun httpJson(method: String, url: String, token: String, payload: String?): Pair<Int, String> {
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 5_000
            readTimeout = 5_000
            setRequestProperty("Authorization", "Bearer $token")
            if (payload != null) {
                doOutput = true
                setRequestProperty("Content-Type", "application/json")
            }
        }
        if (payload != null) {
            OutputStreamWriter(conn.outputStream, Charsets.UTF_8).use { it.write(payload) }
        }
        val code = conn.responseCode
        val stream = if (code in 200..299) conn.inputStream else conn.errorStream
        val text = stream?.bufferedReader()?.use { it.readText() }.orEmpty()
        conn.disconnect()
        return code to text
    }
}
