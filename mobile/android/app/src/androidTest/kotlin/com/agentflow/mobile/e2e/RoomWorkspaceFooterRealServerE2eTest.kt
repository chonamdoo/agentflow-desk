package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class RoomWorkspaceFooterRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun realServerGroupRoomHidesInternalRoomIdAndEmojiInFooter() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) {
            "Missing instrumentation argument 'afdesk_pair_uri'; run against live af-desk-server with seeded rooms"
        }
        val hiddenRoomName = args.getString("afdesk_room_name")?.trim().orEmpty().ifBlank { "릴리즈 점검 방" }
        val visibleRoomName = args.getString("afdesk_visible_room_name")?.trim().orEmpty().ifBlank { "워크스페이스 점검 방" }
        val expectedWorkspaceLabel = args.getString("afdesk_expected_workspace_label")?.trim().orEmpty()
            .ifBlank { DEFAULT_LONG_WORKSPACE_LABEL }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        var launchedActivity: MainActivity? = null
        try {
            launchedActivity = launchMainActivity(launchIntent)
            logSafeScreen("after_launch")
            completeInitialPairing()
            logSafeScreen("after_pairing_home")

            composeRule.waitUntil(timeoutMillis = 20_000L) {
                composeRule.onAllNodes(hasContentDescription("대화")).fetchSemanticsNodes().isNotEmpty()
            }
            composeRule.openBotsFromDrawer()
            composeRule.waitForIdle()

            openRoomFromBotsTab(hiddenRoomName)
            waitForText("답장: 자동", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText(hiddenRoomName).onFirst().assertIsDisplayed()
            composeRule.onAllNodesWithText("답장: 자동").onFirst().assertIsDisplayed()
            composeRule.onAllNodesWithText("room_", substring = true, useUnmergedTree = true).assertCountEquals(0)
            composeRule.onAllNodesWithText("📁", substring = true, useUnmergedTree = true).assertCountEquals(0)
            composeRule.onAllNodesWithContentDescription("작업 공간:", substring = true).assertCountEquals(0)
            composeRule.onAllNodesWithTag("room-workspace-footer").assertCountEquals(0)
            Log.i("RoomFooterE2E", "stage=hidden_room_verified room=$hiddenRoomName")

            composeRule.onAllNodesWithContentDescription("봇").onFirst().performClick()
            composeRule.waitForIdle()

            openRoomFromBotsTab(visibleRoomName)
            waitForText("답장: 자동", timeoutMs = 20_000L)
            waitForTag("room-workspace-footer", timeoutMs = 15_000L)
            composeRule.onAllNodesWithText(visibleRoomName).onFirst().assertIsDisplayed()
            composeRule.onAllNodesWithText("답장: 자동").onFirst().assertIsDisplayed()
            composeRule.onAllNodesWithText("room_", substring = true, useUnmergedTree = true).assertCountEquals(0)
            composeRule.onAllNodesWithText("📁", substring = true, useUnmergedTree = true).assertCountEquals(0)
            composeRule.onNodeWithTag("room-workspace-footer").assertIsDisplayed()
            composeRule.onNodeWithContentDescription("작업 공간: $expectedWorkspaceLabel").assertIsDisplayed()
            composeRule.onNodeWithText(expectedWorkspaceLabel, useUnmergedTree = true).assertIsDisplayed()

            val footerBounds = composeRule.onNodeWithTag("room-workspace-footer")
                .fetchSemanticsNode()
                .boundsInWindow
            val textBounds = composeRule.onNodeWithText(expectedWorkspaceLabel, useUnmergedTree = true)
                .fetchSemanticsNode()
                .boundsInWindow

            var windowWidthPx = 0
            var windowHeightPx = 0
            var navBarBottomPx = 0
            var density = 0f
            val activeActivity = launchedActivity
            runOnMain {
                val decorView = activeActivity.window.decorView
                windowWidthPx = decorView.width
                windowHeightPx = decorView.height
                val rootInsets = ViewCompat.getRootWindowInsets(decorView)
                navBarBottomPx = rootInsets?.getInsets(WindowInsetsCompat.Type.navigationBars())?.bottom ?: 0
                density = activeActivity.resources.displayMetrics.density
            }
            val safeBottomPx = windowHeightPx - navBarBottomPx
            Log.i(
                "RoomFooterE2E",
                "stage=visible_room_verified room=$visibleRoomName " +
                    "footer=[${footerBounds.left.toInt()},${footerBounds.top.toInt()}][${footerBounds.right.toInt()},${footerBounds.bottom.toInt()}] " +
                    "text=[${textBounds.left.toInt()},${textBounds.top.toInt()}][${textBounds.right.toInt()},${textBounds.bottom.toInt()}] " +
                    "safeBottom=$safeBottomPx navBarBottom=$navBarBottomPx window=${windowWidthPx}x${windowHeightPx}",
            )

            assertTrue("Window size must be positive ($windowWidthPx x $windowHeightPx)", windowWidthPx > 0 && windowHeightPx > 0)
            assertTrue("Display density must be positive ($density)", density > 0f)
            assertTrue("System navigation bar bottom inset must be positive ($navBarBottomPx)", navBarBottomPx > 0)
            assertTrue("Footer top must be non-negative (${footerBounds.top})", footerBounds.top >= 0f)
            assertTrue(
                "RoomWorkspaceFooter overlaps system navigation bar: footerBottom=${footerBounds.bottom} > safeBottom=$safeBottomPx (navBarBottom=$navBarBottomPx, windowHeight=$windowHeightPx)",
                footerBounds.bottom <= safeBottomPx.toFloat(),
            )
            assertTrue(
                "RoomWorkspaceFooter overflows horizontal bounds: left=${footerBounds.left}, right=${footerBounds.right}, windowWidth=$windowWidthPx",
                footerBounds.left >= 0f && footerBounds.right <= windowWidthPx.toFloat(),
            )
            assertTrue(
                "RoomWorkspaceFooter text height exceeded single line: height=${textBounds.bottom - textBounds.top}px, max=${24f * density}px",
                (textBounds.bottom - textBounds.top) <= 24f * density,
            )
            assertTrue(
                "RoomWorkspaceFooter text overflows footer right edge: textRight=${textBounds.right}, footerRight=${footerBounds.right}",
                textBounds.right <= footerBounds.right + 1f,
            )
        } finally {
            finishAllMainActivities(launchedActivity)
        }
    }

    private fun openRoomFromBotsTab(roomName: String) {
        waitForScrollableText(roomName, timeoutMs = 20_000L)
        scrollToAndClick(roomName)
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
        var lastInfo = "none"
        runOnMain {
            val last = ActivityLifecycleMonitorRegistry.getInstance()
                .getActivitiesInStage(Stage.RESUMED)
                .filterIsInstance<MainActivity>()
                .lastOrNull()
            lastInfo = "id=${last?.let(System::identityHashCode)}"
        }
        throw AssertionError("Timed out waiting for RESUMED MainActivity matching condition ($lastInfo)")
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
                    .forEach { activity ->
                        tracked.add(activity)
                    }
            }
            tracked.forEach { activity ->
                if (!activity.isFinishing && !activity.isDestroyed) {
                    activity.finish()
                }
            }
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
                            if (!activity.isFinishing && !activity.isDestroyed) {
                                activity.finish()
                            }
                        }
                }
                val anyLive = liveStages.any { stage ->
                    monitor.getActivitiesInStage(stage).any { it is MainActivity }
                }
                val stages = tracked.map { activity ->
                    val stage = monitor.getLifecycleStageOf(activity)
                    "${System.identityHashCode(activity)}:$stage(destroyed=${activity.isDestroyed})"
                }
                lastStages = stages.joinToString(", ")
                allDestroyed = !anyLive && tracked.all { activity ->
                    monitor.getLifecycleStageOf(activity) == Stage.DESTROYED
                }
            }
            if (allDestroyed) {
                break
            }
            Thread.sleep(150L)
        }
        instrumentation.waitForIdleSync()
        if (!allDestroyed) {
            throw AssertionError("MainActivity did not reach Stage.DESTROYED within 15s (tracked=[$lastStages])")
        }
        if (tracked.isNotEmpty()) {
            Log.i("RoomFooterE2E", "stage=after_destroy stages=[$lastStages]")
        }
    }

    private fun completeInitialPairing() {
        waitForText("호스트 확인", timeoutMs = 20_000L)
        logSafeScreen("step1_host_confirm")
        composeRule.onAllNodesWithText("1 / 4").onFirst().assertIsDisplayed()
        val step1Button = waitForAnyScrollableText(listOf("코드가 같습니다", "주소가 같습니다"), timeoutMs = 10_000L)
        scrollToAndClick(step1Button)
        logSafeScreen("after_step1_click")

        waitForText("QR 읽기", timeoutMs = 15_000L)
        logSafeScreen("step2_qr_summary")
        waitForScrollableText("호스트 확인하고 연결", timeoutMs = 15_000L)
        scrollToAndClick("호스트 확인하고 연결")
        logSafeScreen("after_step2_click")

        waitForText("이 기기의 권한", timeoutMs = 15_000L)
        logSafeScreen("step3_permissions_preview")
        waitForScrollableText("이 권한으로 연결", timeoutMs = 15_000L)
        scrollToAndClick("이 권한으로 연결")
        logSafeScreen("after_step3_click")

        composeRule.waitUntil(timeoutMillis = 25_000L) {
            hasAnyNodeWithText("권한 등록") || hasAnyNodeWithText("연결하지 못했습니다") || hasAnyNodeWithText("연결됨")
        }
        logSafeScreen("step4_registration_outcome")
        if (hasAnyNodeWithText("연결하지 못했습니다")) {
            throw AssertionError("Pairing failed against real server during registration step (labels=${safeVisibleLabels()})")
        }
        if (hasAnyNodeWithText("권한 등록")) {
            val doneBtn = waitForAnyScrollableText(listOf("완료", "생체 인증 없이 완료"), timeoutMs = 15_000L)
            scrollToAndClick(doneBtn)
            logSafeScreen("after_step4_permissions_done")
        }

        waitForText("연결됨", timeoutMs = 25_000L)
        logSafeScreen("step4_connected")
        val finishButton = waitForAnyScrollableText(listOf("대화로", "닫기"), timeoutMs = 15_000L)
        scrollToAndClick(finishButton)
        logSafeScreen("after_step4_finish")
    }

    private fun hasAnyNodeWithText(text: String): Boolean {
        return composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()
    }

    private fun hasAnyNodeWithTag(tag: String): Boolean {
        return composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()
    }

    private fun isDisplayed(interaction: SemanticsNodeInteraction): Boolean {
        return runCatching {
            interaction.assertIsDisplayed()
            true
        }.getOrDefault(false)
    }

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            hasAnyNodeWithText(text)
        }
    }

    private fun waitForTag(tag: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            hasAnyNodeWithTag(tag)
        }
    }

    private fun waitForScrollableText(text: String, timeoutMs: Long) {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            if (hasAnyNodeWithText(text)) {
                return
            }
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val count = scrollables.fetchSemanticsNodes().size
            for (index in 0 until count) {
                if (runCatching { scrollables[index].performScrollToNode(hasText(text)) }.isSuccess) {
                    composeRule.waitForIdle()
                    if (hasAnyNodeWithText(text)) {
                        return
                    }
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
                if (hasAnyNodeWithText(label)) {
                    return label
                }
            }
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val count = scrollables.fetchSemanticsNodes().size
            for (label in labels) {
                for (index in 0 until count) {
                    if (runCatching { scrollables[index].performScrollToNode(hasText(label)) }.isSuccess) {
                        composeRule.waitForIdle()
                        if (hasAnyNodeWithText(label)) {
                            return label
                        }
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

    private fun logSafeScreen(stage: String) {
        Log.i("RoomFooterE2E", "stage=$stage labels=${safeVisibleLabels()}")
    }

    private fun safeVisibleLabels(): List<String> {
        val root = runCatching { composeRule.onRoot(useUnmergedTree = true).fetchSemanticsNode() }.getOrNull()
            ?: return emptyList()
        val out = LinkedHashSet<String>()
        fun walk(node: SemanticsNode) {
            if (out.size >= 14) return
            node.config.getOrNull(SemanticsProperties.Text)?.forEach { item ->
                sanitizeLabel(item.text)?.let { out.add(it) }
            }
            node.config.getOrNull(SemanticsProperties.ContentDescription)?.forEach { desc ->
                sanitizeLabel(desc)?.let { out.add(it) }
            }
            for (child in node.children) {
                walk(child)
            }
        }
        walk(root)
        return out.toList()
    }

    private fun sanitizeLabel(raw: String): String? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() || trimmed.length > 48) return null
        val lower = trimmed.lowercase()
        if (
            lower.contains("agentflow://") ||
            lower.contains("http://") ||
            lower.contains("https://") ||
            lower.contains("token") ||
            lower.contains("bearer") ||
            lower.contains("code=") ||
            SENSITIVE_CODE_REGEX.containsMatchIn(trimmed)
        ) {
            return null
        }
        return trimmed
    }

    companion object {
        private const val DEFAULT_LONG_WORKSPACE_LABEL =
            "agentflow-desk-mobile-android-very-long-workspace-directory-name-exceeding-eighty-characters-for-ellipsis-check"
        private val SENSITIVE_CODE_REGEX = Regex("[0-9A-Fa-f]{4,}|\\b\\d{3}[\\s-]\\d{3}\\b")
    }
}
