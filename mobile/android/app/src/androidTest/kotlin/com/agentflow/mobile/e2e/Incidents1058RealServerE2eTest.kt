package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.util.Log
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollAction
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
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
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

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        var launchedActivity: MainActivity? = null
        var primaryFailure: Throwable? = null
        try {
            launchedActivity = launchMainActivity(launchIntent)
            completeInitialPairing()

            waitForTag("home-drawer-button", timeoutMs = 20_000L)
            composeRule.onNodeWithTag("home-drawer-button").assertIsDisplayed().performClick()
            waitForText("빠른 이동", timeoutMs = 10_000L)
            composeRule.waitForIdle()

            scrollToAndClick("설정")
            waitForText("설정", timeoutMs = 15_000L)
            composeRule.waitForIdle()
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-settings")

            if (hasAnyNodeWithText("안전 · 장애 이력")) {
                scrollToAndClick("안전 · 장애 이력")
            } else {
                scrollToAndClick("안전·장애 이력")
            }

            waitForText("장애 접수", timeoutMs = 15_000L)
            waitForText("공유 가능 초안", timeoutMs = 15_000L)
            composeRule.waitForIdle()

            val rootBounds = composeRule.onRoot().fetchSemanticsNode().boundsInRoot
            val titleBounds = composeRule.onAllNodesWithText("장애 접수").onFirst().fetchSemanticsNode().boundsInRoot
            Log.i(TAG, "stage=incidents rootW=${rootBounds.width} title=[${titleBounds.left},${titleBounds.top},${titleBounds.right},${titleBounds.bottom}]")
            assertTrue("Incidents title clipped horizontally", titleBounds.left >= 0f && titleBounds.right <= rootBounds.right)
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-incidents-top")

            if (expectedDraftId.isNotEmpty()) {
                waitForScrollableText(expectedDraftId, timeoutMs = 15_000L)
                composeRule.onAllNodesWithText(expectedDraftId, substring = true).onFirst().assertIsDisplayed()
                Log.i(TAG, "verified_draft_id=$expectedDraftId")
            }
            if (expectedLinkedIssue.isNotEmpty()) {
                waitForScrollableText(expectedLinkedIssue, timeoutMs = 15_000L)
                composeRule.onAllNodesWithText(expectedLinkedIssue, substring = true).onFirst().assertIsDisplayed()
                Log.i(TAG, "verified_linked_issue=$expectedLinkedIssue")
            }

            waitForScrollableText("미관측(unobserved)", timeoutMs = 15_000L)
            composeRule.onAllNodesWithText("미관측(unobserved)").onFirst().assertIsDisplayed()
            waitForScrollableText("환경 오류(env_only)", timeoutMs = 10_000L)
            composeRule.onAllNodesWithText("환경 오류(env_only)").onFirst().assertIsDisplayed()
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
            if (!anyAlive) break
            Thread.sleep(150L)
        }
        instrumentation.waitForIdleSync()
    }

    private fun completeInitialPairing() {
        waitForText("호스트 확인", timeoutMs = 20_000L)
        if (hasAnyNodeWithText("코드가 같습니다")) {
            scrollToAndClick("코드가 같습니다")
        } else {
            scrollToAndClick("주소가 같습니다")
        }
        waitForText("QR 읽기", timeoutMs = 15_000L)
        waitForScrollableText("호스트 확인하고 연결", timeoutMs = 15_000L)
        scrollToAndClick("호스트 확인하고 연결")
        waitForText("이 기기의 권한", timeoutMs = 15_000L)
        waitForScrollableText("이 권한으로 연결", timeoutMs = 15_000L)
        scrollToAndClick("이 권한으로 연결")
        composeRule.waitUntil(timeoutMillis = 25_000L) {
            hasAnyNodeWithText("권한 등록") || hasAnyNodeWithText("연결하지 못했습니다")
        }
        if (hasAnyNodeWithText("연결하지 못했습니다")) {
            throw AssertionError("Pairing failed against real server")
        }
        waitForScrollableText("완료", timeoutMs = 15_000L)
        scrollToAndClick("완료")
        waitForText("연결됨", timeoutMs = 15_000L)
        waitForScrollableText("홈으로", timeoutMs = 15_000L)
        scrollToAndClick("홈으로")
    }

    private fun hasAnyNodeWithText(text: String): Boolean {
        return composeRule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    private fun isDisplayed(node: SemanticsNodeInteraction): Boolean {
        return runCatching { node.assertIsDisplayed() }.isSuccess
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

    private fun waitForScrollableText(text: String, timeoutMs: Long) {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            if (hasAnyNodeWithText(text)) {
                val target = composeRule.onAllNodesWithText(text, substring = true).onFirst()
                if (isDisplayed(target)) return
            }
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val count = scrollables.fetchSemanticsNodes().size
            for (index in 0 until count) {
                if (runCatching { scrollables[index].performScrollToNode(hasText(text, substring = true)) }.isSuccess) {
                    composeRule.waitForIdle()
                    return
                }
            }
            if (count > 0) {
                runCatching { scrollables[0].performTouchInput { swipeUp() } }
                composeRule.waitForIdle()
            }
            Thread.sleep(200L)
        }
        waitForText(text, timeoutMs = 1_000L)
    }

    private fun scrollToAndClick(label: String) {
        val scrollables = composeRule.onAllNodes(hasScrollAction())
        val count = scrollables.fetchSemanticsNodes().size
        for (index in 0 until count) {
            if (runCatching { scrollables[index].performScrollToNode(hasText(label)) }.isSuccess) {
                composeRule.waitForIdle()
                break
            }
        }
        val target = composeRule.onAllNodesWithText(label).onFirst()
        runCatching { target.performScrollTo() }
        composeRule.waitForIdle()
        if (!isDisplayed(target) && count > 0) {
            repeat(5) {
                if (!isDisplayed(target)) {
                    runCatching { scrollables[0].performTouchInput { swipeUp() } }
                    composeRule.waitForIdle()
                }
            }
        }
        target.assertIsDisplayed()
        target.performClick()
        composeRule.waitForIdle()
    }

    private companion object {
        const val TAG = "AF1058INC"
    }
}
