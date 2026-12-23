package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.util.Log
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class Incidents1058RealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun incidentsScreenLoadsLiveDraftsAndCountsFromRealServer() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }
        val expectedDraftId = args.getString("af1058_expected_draft_id")?.trim().orEmpty()
        val expectedLinkedIssue = args.getString("af1058_expected_linked_issue")?.trim().orEmpty()
        val capturePrefix = args.getString("af1058_capture_prefix")?.trim().orEmpty()
        require(expectedDraftId.isNotEmpty() && expectedLinkedIssue.isNotEmpty())
        require(capturePrefix in setOf("", "dark", "light"))

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        var launchedActivity: MainActivity? = null
        var primaryFailure: Throwable? = null
        try {
            launchedActivity = launchMainActivity(launchIntent)
            completeInitialPairing()

            waitForTag("home-drawer-button", timeoutMs = 20_000L)
            composeRule.onNodeWithTag("home-drawer-button").assertIsDisplayed().performClick()
            waitForTag("home-drawer-heading", timeoutMs = 10_000L)
            composeRule.waitForIdle()

            waitForText("설정", timeoutMs = 10_000L)
            composeRule.onNode(hasText("설정")).performClick()
            waitForText("일반", timeoutMs = 15_000L)
            val incidents = scrollTo("안전 · 장애 이력")
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-settings")
            incidents.performClick()

            waitForText("장애 접수", timeoutMs = 15_000L)
            waitForText("공유 가능 초안", timeoutMs = 15_000L)
            composeRule.waitForIdle()

            val rootBounds = composeRule.onRoot().fetchSemanticsNode().boundsInRoot
            val titleBounds = composeRule.onAllNodesWithText("장애 접수").onFirst().fetchSemanticsNode().boundsInRoot
            Log.i(TAG, "stage=incidents rootW=${rootBounds.width} title=[${titleBounds.left},${titleBounds.top},${titleBounds.right},${titleBounds.bottom}]")
            assertTrue("Incidents title clipped horizontally", titleBounds.left >= 0f && titleBounds.right <= rootBounds.right)
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-incidents-top")

            scrollTo(expectedDraftId)
            val layouts = mutableListOf<TextLayoutResult>()
            val linkedStatus = scrollTo("이슈 연결")
            linkedStatus.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { getLayout ->
                assertTrue(getLayout(layouts))
            }
            val status = layouts.single()
            val bounds = linkedStatus.fetchSemanticsNode().boundsInRoot
            val metrics = "lines=${status.lineCount} bounds=$bounds right=${status.getLineRight(0)} bottom=${status.getLineBottom(0)}"
            Log.i(TAG, "linked_issue_status $metrics")
            assertTrue(
                "Linked issue status wrapped or clipped: $metrics",
                status.lineCount == 1 && !status.isLineEllipsized(0) &&
                    status.getLineEnd(0) == status.layoutInput.text.length &&
                    status.getLineLeft(0) >= 0f && status.getLineRight(0) <= bounds.width &&
                    status.getLineTop(0) >= 0f && status.getLineBottom(0) <= bounds.height,
            )
            scrollTo(expectedLinkedIssue)
            Log.i(TAG, "verified_draft_id=$expectedDraftId verified_linked_issue=$expectedLinkedIssue")
            scrollTo("미관측(unobserved)")
            scrollTo("환경 오류(env_only)")
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-incidents-bottom")
        } catch (err: Throwable) {
            primaryFailure = err
            throw err
        } finally {
            val teardownFailure = runCatching { finishAllMainActivities(launchedActivity) }.exceptionOrNull()
            if (teardownFailure != null) {
                if (primaryFailure != null) {
                    primaryFailure.addSuppressed(teardownFailure)
                } else {
                    throw teardownFailure
                }
            }
        }
    }

    private fun capture(stem: String) {
        val pfd = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(
            "screencap -p /data/local/tmp/af1058/$stem.png",
        )
        ParcelFileDescriptor.AutoCloseInputStream(pfd).bufferedReader().use { it.readText() }
        Log.i(TAG, "capture=$stem.png")
    }

    private fun runOnMain(block: () -> Unit) {
        InstrumentationRegistry.getInstrumentation().runOnMainSync(block)
    }

    private fun launchMainActivity(baseIntent: Intent): MainActivity {
        finishAllMainActivities()
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val launchIntent = Intent(baseIntent).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        }
        val launched = instrumentation.startActivitySync(launchIntent) as MainActivity
        waitForMainActivity(timeoutMs = 20_000L) { current ->
            current === launched && !current.isFinishing && !current.isDestroyed
        }
        instrumentation.waitForIdleSync()
        composeRule.waitForIdle()
        return launched
    }

    private fun waitForMainActivity(
        timeoutMs: Long,
        predicate: (MainActivity) -> Boolean,
    ): MainActivity {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            var matched: MainActivity? = null
            runOnMain {
                val current = ActivityLifecycleMonitorRegistry.getInstance()
                    .getActivitiesInStage(Stage.RESUMED)
                    .filterIsInstance<MainActivity>()
                    .lastOrNull()
                if (current != null && predicate(current)) {
                    matched = current
                }
            }
            matched?.let { return it }
            Thread.sleep(150L)
        }
        throw AssertionError("Timed out waiting for RESUMED MainActivity")
    }

    private fun finishAllMainActivities(expectedActivity: MainActivity? = null) {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val monitor = ActivityLifecycleMonitorRegistry.getInstance()
        val liveStages = listOf(
            Stage.PRE_ON_CREATE,
            Stage.CREATED,
            Stage.STARTED,
            Stage.RESUMED,
            Stage.PAUSED,
            Stage.STOPPED,
            Stage.RESTARTED,
        )
        runOnMain {
            for (stage in liveStages) {
                monitor.getActivitiesInStage(stage)
                    .filterIsInstance<MainActivity>()
                    .forEach { activity ->
                        if (!activity.isFinishing) {
                            activity.finish()
                        }
                    }
            }
            expectedActivity?.let { activity ->
                if (!activity.isFinishing && !activity.isDestroyed) {
                    activity.finish()
                }
            }
        }
        val deadlineMs = System.currentTimeMillis() + 15_000L
        while (System.currentTimeMillis() < deadlineMs) {
            var anyAlive = false
            runOnMain {
                anyAlive = liveStages.any { stage ->
                    monitor.getActivitiesInStage(stage).any { it is MainActivity }
                } || (expectedActivity != null && !expectedActivity.isDestroyed)
            }
            if (!anyAlive) {
                instrumentation.waitForIdleSync()
                return
            }
            Thread.sleep(150L)
        }
        throw AssertionError("MainActivity did not reach DESTROYED")
    }

    private fun completeInitialPairing() {
        waitForText("호스트 확인", timeoutMs = 20_000L)
        composeRule.onNode(hasText("코드가 같습니다") or hasText("주소가 같습니다"))
            .assertIsDisplayed().performClick()
        waitForText("QR 읽기", timeoutMs = 15_000L)
        scrollTo("호스트 확인하고 연결").performClick()
        waitForText("이 기기의 권한", timeoutMs = 15_000L)
        scrollTo("이 권한으로 연결").performClick()
        composeRule.waitUntil(timeoutMillis = 25_000L) {
            hasAnyNodeWithText("권한 등록") || hasAnyNodeWithText("연결하지 못했습니다")
        }
        if (hasAnyNodeWithText("연결하지 못했습니다")) {
            throw AssertionError("Pairing failed against real server")
        }
        waitForText("지문 인증 등록", timeoutMs = 15_000L)
        scrollTo("완료").performClick()
        waitForText("연결됨", timeoutMs = 15_000L)
        scrollTo("대화로 가기").performClick()
    }

    private fun hasAnyNodeWithText(text: String): Boolean {
        return composeRule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    private fun scrollTo(text: String): androidx.compose.ui.test.SemanticsNodeInteraction {
        val target = hasText(text)
        composeRule.onNode(hasScrollToIndexAction()).performScrollToNode(target)
        return composeRule.onNode(target).performScrollTo().assertIsDisplayed()
    }

    private fun waitForTag(tag: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()
        }
    }

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            hasAnyNodeWithText(text)
        }
    }

    private companion object {
        const val TAG = "AF1058INC"
    }
}
