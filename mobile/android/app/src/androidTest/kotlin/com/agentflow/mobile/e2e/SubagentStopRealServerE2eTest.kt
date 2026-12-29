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
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class SubagentStopRealServerE2eTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val screenList get() = composeRule.onNode(
        hasScrollToNodeAction() and SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange),
    )
    private var deadlineMs = 0L

    @Test
    fun subagentIndividualStopAndReadonlyBoundaryAgainstRealServer() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val projectName = args.getString("afdesk_project_name")?.trim().orEmpty().ifEmpty { "Subagent1747 Project" }
        val sessionTitle = args.getString("afdesk_session_title")?.trim().orEmpty().ifEmpty { "Subagent1747 Real Session" }
        val targetItemId = args.getString("afdesk_target_item_id")?.trim().orEmpty()
        val siblingItemId = args.getString("afdesk_sibling_item_id")?.trim().orEmpty()
        val mode = args.getString("afdesk_mode")?.trim().orEmpty().ifEmpty { "standard" }
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }
        require(targetItemId.isNotEmpty()) { "Missing instrumentation argument 'afdesk_target_item_id'" }

        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), instrumentation.targetContext, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        val monitor = ActivityLifecycleMonitorRegistry.getInstance()
        val activities = mutableSetOf<MainActivity>()
        val observer = ActivityLifecycleCallback { activity, stage ->
            if (activity is MainActivity) {
                activities.add(activity)
                Log.i(
                    "SubagentStopE2e",
                    "activity=${System.identityHashCode(activity)} stage=$stage finishing=${activity.isFinishing} destroyed=${activity.isDestroyed}",
                )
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

            composeRule.waitUntil("Subagents section visible", remainingMs()) {
                runCatching {
                    scrollToTag("project_subagents_section")
                    composeRule.onNodeWithTag("project_subagents_section").isDisplayed()
                }.getOrDefault(false)
            }
            composeRule.waitUntil("Target subagent card visible", remainingMs()) {
                runCatching {
                    scrollToTag("subagent_card_$targetItemId")
                    composeRule.onNodeWithTag("subagent_card_$targetItemId").isDisplayed()
                }.getOrDefault(false)
            }

            if (mode == "readonly") {
                composeRule.waitUntil("Readonly observe-only badge visible", remainingMs()) {
                    runCatching {
                        scrollToTag("subagent_observe_only_$targetItemId")
                        composeRule.onNodeWithTag("subagent_observe_only_$targetItemId").isDisplayed()
                    }.getOrDefault(false)
                }
                assertEquals(
                    0,
                    composeRule.onAllNodesWithTag("subagent_stop_btn_$targetItemId").fetchSemanticsNodes().size,
                )
                if (siblingItemId.isNotEmpty()) {
                    assertEquals(
                        0,
                        composeRule.onAllNodesWithTag("subagent_stop_btn_$siblingItemId").fetchSemanticsNodes().size,
                    )
                }
                assertNoPersistedConnectionId()
                return@use
            }

            composeRule.waitUntil("Stop button visible for target subagent", remainingMs()) {
                runCatching {
                    scrollToTag("subagent_stop_btn_$targetItemId")
                    composeRule.onNodeWithTag("subagent_stop_btn_$targetItemId").isDisplayed()
                }.getOrDefault(false)
            }
            assertNoPersistedConnectionId()
            composeRule.onNodeWithTag("subagent_stop_btn_$targetItemId").performScrollTo().performClick()

            composeRule.waitUntil("Target subagent cancelled", remainingMs()) {
                runCatching {
                    scrollToTag("subagent_card_$targetItemId")
                    val cancelledMatcher = hasText("중지됨") and hasAnyAncestor(hasTestTag("subagent_card_$targetItemId"))
                    composeRule.onNode(cancelledMatcher, useUnmergedTree = true).isDisplayed()
                }.getOrDefault(false)
            }
            assertEquals(
                0,
                composeRule.onAllNodesWithTag("subagent_stop_btn_$targetItemId").fetchSemanticsNodes().size,
            )

            if (siblingItemId.isNotEmpty()) {
                composeRule.waitUntil("Sibling subagent completed unaffected", remainingMs()) {
                    runCatching {
                        scrollToTag("subagent_card_$siblingItemId")
                        val completedMatcher = hasText("완료") and hasAnyAncestor(hasTestTag("subagent_card_$siblingItemId"))
                        composeRule.onNode(completedMatcher, useUnmergedTree = true).isDisplayed()
                    }.getOrDefault(false)
                }
            }
        }
        assertTrue("SubagentStop E2E exceeded 60s", SystemClock.elapsedRealtime() <= deadlineMs)
    }

    private fun remainingMs() = (deadlineMs - SystemClock.elapsedRealtime()).coerceAtLeast(1L)

    private fun assertNoPersistedConnectionId() {
        val dataDir = instrumentation.targetContext.filesDir.parentFile ?: return
        val roots = listOf(
            java.io.File(dataDir, "shared_prefs"),
            java.io.File(instrumentation.targetContext.filesDir, "datastore"),
        )
        for (root in roots) {
            if (!root.exists()) continue
            root.walkTopDown().filter { it.isFile }.forEach { file ->
                val text = runCatching { file.readText() }.getOrDefault("")
                assertTrue(
                    "Persisted file ${file.name} must never store live WS connectionId",
                    !text.contains("wsc_"),
                )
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
    }
}
