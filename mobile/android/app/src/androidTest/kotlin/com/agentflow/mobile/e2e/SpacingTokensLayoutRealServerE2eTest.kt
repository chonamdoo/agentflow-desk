package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasContentDescription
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
import kotlin.math.abs
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class SpacingTokensLayoutRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun tokenizedHomeBotsAndProjectsRenderWithoutClippingOrAsymmetricMargins() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }
        val capturePrefix = args.getString("af1038_capture_prefix")?.trim().orEmpty()

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        var launchedActivity: MainActivity? = null
        var primaryFailure: Throwable? = null
        try {
            launchedActivity = launchMainActivity(launchIntent)
            completeInitialPairing()

            waitForTag("composer-container", timeoutMs = 20_000L)
            composeRule.waitForIdle()
            val rootBounds = composeRule.onRoot().fetchSemanticsNode().boundsInRoot
            val composerBounds = composeRule.onNodeWithTag("composer-container").fetchSemanticsNode().boundsInRoot
            val padLeft = composerBounds.left - rootBounds.left
            val padRight = rootBounds.right - composerBounds.right
            val symDiff = abs(padLeft - padRight)
            Log.i(TAG, "stage=home rootW=${rootBounds.width} composer=[${composerBounds.left},${composerBounds.top},${composerBounds.right},${composerBounds.bottom}] padL=$padLeft padR=$padRight symDiff=$symDiff")
            assertTrue("Home composer clipped horizontally", composerBounds.left >= 0f && composerBounds.right <= rootBounds.right)
            assertTrue("Home composer asymmetric horizontal padding: $symDiff", symDiff <= 1.5f)
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-home")

            waitForTag("home-drawer-button", timeoutMs = 15_000L)
            composeRule.onNodeWithTag("home-drawer-button").assertIsDisplayed().performClick()
            waitForTag("home-drawer-heading", timeoutMs = 10_000L)
            composeRule.waitForIdle()
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-drawer")

            scrollToAndClick("봇 대화")
            waitForText("DS4 Ops Bot", timeoutMs = 15_000L)
            composeRule.waitForIdle()
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-bots")

            composeRule.onAllNodes(hasContentDescription("프로젝트")).onFirst().assertIsDisplayed().performClick()
            waitForText("프로젝트 추가", timeoutMs = 15_000L)
            composeRule.waitForIdle()
            val projectsRoot = composeRule.onRoot().fetchSemanticsNode().boundsInRoot
            val addBtnBounds = composeRule.onAllNodesWithText("프로젝트 추가").onFirst().fetchSemanticsNode().boundsInRoot
            Log.i(TAG, "stage=projects rootW=${projectsRoot.width} addBtn=[${addBtnBounds.left},${addBtnBounds.top},${addBtnBounds.right},${addBtnBounds.bottom}]")
            assertTrue("Projects add button clipped horizontally", addBtnBounds.left >= 0f && addBtnBounds.right <= projectsRoot.right)
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-projects")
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
            "screencap -p /data/local/tmp/af1038ds4/$stem.png",
        )
        android.os.ParcelFileDescriptor.AutoCloseInputStream(pfd).bufferedReader().use { it.readText() }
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
        val tracked = LinkedHashSet<MainActivity>()
        if (expectedActivity != null) {
            tracked.add(expectedActivity)
        }
        runOnMain {
            for (stage in liveStages) {
                monitor.getActivitiesInStage(stage)
                    .filterIsInstance<MainActivity>()
                    .forEach { tracked.add(it) }
            }
            tracked.forEach { if (!it.isFinishing && !it.isDestroyed) it.finish() }
        }
        val deadlineMs = System.currentTimeMillis() + 15_000L
        var allDestroyed = false
        var lastStages = ""
        while (System.currentTimeMillis() < deadlineMs) {
            runOnMain {
                for (stage in liveStages) {
                    monitor.getActivitiesInStage(stage)
                        .filterIsInstance<MainActivity>()
                        .forEach { activity ->
                            tracked.add(activity)
                            if (!activity.isFinishing && !activity.isDestroyed) activity.finish()
                        }
                }
                val anyLive = liveStages.any { stage ->
                    monitor.getActivitiesInStage(stage).any { it is MainActivity }
                }
                lastStages = tracked.joinToString(", ") { activity ->
                    "${System.identityHashCode(activity)}:${monitor.getLifecycleStageOf(activity)}(destroyed=${activity.isDestroyed})"
                }
                allDestroyed = !anyLive && tracked.all { monitor.getLifecycleStageOf(it) == Stage.DESTROYED }
            }
            if (allDestroyed) break
            Thread.sleep(150L)
        }
        instrumentation.waitForIdleSync()
        if (!allDestroyed) {
            throw AssertionError("MainActivity did not reach Stage.DESTROYED within 15s (tracked=[$lastStages])")
        }
        if (tracked.isNotEmpty()) {
            Log.i(TAG, "stage=after_destroy stages=[$lastStages]")
        }
    }

    private fun completeInitialPairing() {
        waitForText("호스트 확인", timeoutMs = 20_000L)
        composeRule.onAllNodesWithText("1 / 4").onFirst().assertIsDisplayed()
        val step1Button = waitForAnyScrollableText(listOf("코드가 같습니다", "주소가 같습니다"), timeoutMs = 10_000L)
        scrollToAndClick(step1Button)

        waitForText("QR 읽기", timeoutMs = 15_000L)
        waitForScrollableText("호스트 확인하고 연결", timeoutMs = 15_000L)
        scrollToAndClick("호스트 확인하고 연결")

        waitForText("이 기기의 권한", timeoutMs = 15_000L)
        waitForScrollableText("이 권한으로 연결", timeoutMs = 15_000L)
        scrollToAndClick("이 권한으로 연결")

        composeRule.waitUntil(timeoutMillis = 25_000L) {
            hasAnyNodeWithText("권한 등록") || hasAnyNodeWithText("연결하지 못했습니다") || hasAnyNodeWithText("연결됨")
        }
        if (hasAnyNodeWithText("연결하지 못했습니다")) {
            throw AssertionError("Pairing failed against real server during registration step (labels=${safeVisibleLabels()})")
        }
        if (hasAnyNodeWithText("권한 등록")) {
            val doneBtn = waitForAnyScrollableText(listOf("완료", "생체 인증 없이 완료"), timeoutMs = 15_000L)
            scrollToAndClick(doneBtn)
        }

        waitForText("연결됨", timeoutMs = 25_000L)
        val finishButton = waitForAnyScrollableText(listOf("대화로", "닫기"), timeoutMs = 15_000L)
        scrollToAndClick(finishButton)
    }

    private fun waitForTag(tag: String, timeoutMs: Long) {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            val found = runCatching {
                composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()
            }.getOrDefault(false)
            if (found) return
            Thread.sleep(250L)
        }
        throw AssertionError("Timed out waiting for tag='$tag' (labels=${safeVisibleLabels()})")
    }

    private fun waitForNode(text: String, timeoutMs: Long): Boolean {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            if (hasAnyNodeWithText(text)) return true
            Thread.sleep(250L)
        }
        return false
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching { composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

    private fun isDisplayed(node: SemanticsNodeInteraction): Boolean =
        runCatching { node.assertIsDisplayed() }.isSuccess

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) { hasAnyNodeWithText(text) }
    }

    private fun waitForScrollableText(text: String, timeoutMs: Long) {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            if (hasAnyNodeWithText(text)) return
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val count = scrollables.fetchSemanticsNodes().size
            for (index in 0 until count) {
                if (runCatching { scrollables[index].performScrollToNode(hasText(text)) }.isSuccess) {
                    composeRule.waitForIdle()
                    if (hasAnyNodeWithText(text)) return
                }
            }
            if (count > 0) {
                runCatching { scrollables[0].performTouchInput { swipeUp() } }
                composeRule.waitForIdle()
            }
            Thread.sleep(250L)
        }
        waitForText(text, timeoutMs = 1_000L)
    }

    private fun waitForAnyScrollableText(labels: List<String>, timeoutMs: Long): String {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            for (label in labels) {
                if (hasAnyNodeWithText(label)) return label
            }
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val count = scrollables.fetchSemanticsNodes().size
            for (label in labels) {
                for (index in 0 until count) {
                    if (runCatching { scrollables[index].performScrollToNode(hasText(label)) }.isSuccess) {
                        composeRule.waitForIdle()
                        if (hasAnyNodeWithText(label)) return label
                    }
                }
            }
            if (count > 0) {
                runCatching { scrollables[0].performTouchInput { swipeUp() } }
                composeRule.waitForIdle()
            }
            Thread.sleep(250L)
        }
        throw AssertionError("Timed out waiting for any of $labels (labels=${safeVisibleLabels()})")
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

    private fun safeVisibleLabels(): List<String> {
        val root = runCatching { composeRule.onRoot(useUnmergedTree = true).fetchSemanticsNode() }.getOrNull()
            ?: return emptyList()
        val out = LinkedHashSet<String>()
        fun walk(node: SemanticsNode) {
            if (out.size >= 14) return
            node.config.getOrNull(SemanticsProperties.Text)?.forEach { out.add(it.text.take(40)) }
            node.config.getOrNull(SemanticsProperties.ContentDescription)?.forEach { out.add(it.take(40)) }
            for (child in node.children) walk(child)
        }
        walk(root)
        return out.toList()
    }

    private companion object {
        const val TAG = "AF1038DS4"
    }
}
