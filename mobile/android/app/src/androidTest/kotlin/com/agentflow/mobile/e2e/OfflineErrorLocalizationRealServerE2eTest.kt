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
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.test.core.app.ApplicationProvider
import androidx.test.espresso.Espresso
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import java.net.HttpURLConnection
import java.net.URL

class OfflineErrorLocalizationRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun roomAndSessionScreensLocalizeUnreachableErrorAndExposeRetryWithoutRawLeaks() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }
        val proxyCtrlUrl = args.getString("afdesk_proxy_ctrl_url")?.trim().orEmpty()
        require(proxyCtrlUrl.isNotEmpty()) { "Missing instrumentation argument 'afdesk_proxy_ctrl_url'" }
        val roomName = args.getString("afdesk_room_name")?.trim().orEmpty().ifEmpty { "릴리즈 점검" }
        val projectName = args.getString("afdesk_project_name")?.trim().orEmpty().ifEmpty { "atlas-api" }
        val sessionTitle = args.getString("afdesk_session_title")?.trim().orEmpty().ifEmpty { "회귀 점검 1" }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        var launchedActivity: MainActivity? = null
        var primaryFailure: Throwable? = null
        postProxyControl(proxyCtrlUrl, "/__test_proxy/restore")
        try {
            launchedActivity = launchMainActivity(launchIntent)
            logSafeScreen("after_launch")
            completeInitialPairing()
            logSafeScreen("after_pairing_home")

            assertTrue(
                "Bottom tabs must appear after pairing",
                waitForCondition(20_000L) {
                    composeRule.onAllNodes(hasContentDescription("대화")).fetchSemanticsNodes().isNotEmpty() &&
                        composeRule.onAllNodes(hasContentDescription("프로젝트")).fetchSemanticsNodes().isNotEmpty()
                },
            )

            composeRule.openBotsFromDrawer()
            composeRule.waitForIdle()
            logSafeScreen("after_bots_tab_click")
            assertTrue(
                "Seeded room '$roomName' must be listed under 봇 tab (labels=${safeVisibleLabels()})",
                waitForScrollableNode(roomName, 15_000L),
            )
            logSafeScreen("after_scroll_to_room")

            postProxyControl(proxyCtrlUrl, "/__test_proxy/cut")
            scrollToAndClick(roomName)
            logSafeScreen("after_room_outage_click")

            val roomErrorVisible = waitForCondition(20_000L) {
                hasSubstringNode("호스트에 연결할 수 없습니다") && hasAnyNodeWithText("다시 시도")
            }
            logSafeScreen("after_room_outage_error")
            assertTrue(
                "Room screen must display localized '호스트에 연결할 수 없습니다' and '다시 시도' button during outage (labels=${safeVisibleLabels()})",
                roomErrorVisible,
            )
            assertNoRawNetworkErrorLeaks()

            postProxyControl(proxyCtrlUrl, "/__test_proxy/restore")
            scrollToAndClick("다시 시도")

            val roomRecovered = waitForCondition(20_000L) {
                !hasSubstringNode("호스트에 연결할 수 없습니다") && hasAnyNodeWithText(roomName)
            }
            logSafeScreen("after_room_recovered")
            assertTrue("Room '$roomName' must recover cleanly after tapping 다시 시도 (labels=${safeVisibleLabels()})", roomRecovered)
            assertNoRawNetworkErrorLeaks()

            Espresso.pressBack()
            composeRule.waitForIdle()
            assertTrue(
                "Must return to bottom tab bar before opening 프로젝트 tab (labels=${safeVisibleLabels()})",
                waitForCondition(10_000L) {
                    composeRule.onAllNodes(hasContentDescription("프로젝트")).fetchSemanticsNodes().isNotEmpty()
                },
            )

            composeRule.onAllNodes(hasContentDescription("프로젝트")).onFirst().assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            logSafeScreen("after_projects_tab_click")
            assertTrue(
                "Seeded project '$projectName' must be listed under 프로젝트 tab (labels=${safeVisibleLabels()})",
                waitForScrollableNode(projectName, 15_000L),
            )
            scrollToAndClick(projectName)
            logSafeScreen("after_project_open")
            if (waitForCondition(4_000L) { hasAnyNodeWithText("이슈 · PR") } && !hasAnyNodeWithText(sessionTitle)) {
                scrollToAndClick("이슈 · PR")
            }
            assertTrue(
                "Seeded session '$sessionTitle' must be listed under '$projectName' (labels=${safeVisibleLabels()})",
                waitForScrollableNode(sessionTitle, 15_000L),
            )
            logSafeScreen("after_scroll_to_session")

            postProxyControl(proxyCtrlUrl, "/__test_proxy/cut")
            scrollToAndClick(sessionTitle)

            val sessionErrorVisible = waitForCondition(20_000L) {
                hasSubstringNode("대화를 불러오지 못했습니다") &&
                    hasSubstringNode("호스트에 연결할 수 없습니다") &&
                    hasAnyNodeWithText("다시 시도")
            }
            logSafeScreen("after_session_outage_error")
            assertTrue(
                "Session screen must display localized '대화를 불러오지 못했습니다', '호스트에 연결할 수 없습니다', and '다시 시도' during outage (labels=${safeVisibleLabels()})",
                sessionErrorVisible,
            )
            assertNoRawNetworkErrorLeaks()

            postProxyControl(proxyCtrlUrl, "/__test_proxy/restore")
            scrollToAndClick("다시 시도")

            val sessionRecovered = waitForCondition(20_000L) {
                !hasSubstringNode("대화를 불러오지 못했습니다") &&
                    !hasSubstringNode("호스트에 연결할 수 없습니다") &&
                    hasAnyNodeWithText(sessionTitle)
            }
            logSafeScreen("after_session_recovered")
            assertTrue("Session '$sessionTitle' must recover cleanly after tapping 다시 시도", sessionRecovered)
            assertNoRawNetworkErrorLeaks()
        } catch (err: Throwable) {
            primaryFailure = err
            throw err
        } finally {
            runCatching { postProxyControl(proxyCtrlUrl, "/__test_proxy/restore") }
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
            Log.i("RepE2e", "branch=4 stage=after_destroy stages=[$lastStages]")
        }
    }

    private fun completeInitialPairing() {
        waitForText("호스트 확인", timeoutMs = 20_000L)
        logSafeScreen("step1_host_confirm")
        composeRule.onAllNodesWithText("1 / 4").onFirst().assertIsDisplayed()
        val step1Button = if (waitForAnyScrollableText(listOf("코드가 같습니다", "주소가 같습니다"), timeoutMs = 10_000L) == "코드가 같습니다") {
            "코드가 같습니다"
        } else {
            "주소가 같습니다"
        }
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

        waitForText("연결됨", timeoutMs = 15_000L)
        logSafeScreen("step5_connected")
        waitForScrollableText("대화로", timeoutMs = 15_000L)
        scrollToAndClick("대화로")
        logSafeScreen("after_home_cta")
    }

    private fun postProxyControl(baseUrl: String, path: String) {
        val conn = (URL("${baseUrl.trimEnd('/')}$path").openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            connectTimeout = 5_000
            readTimeout = 5_000
            doOutput = false
        }
        try {
            val status = conn.responseCode
            assertEquals("Proxy control $path must return HTTP 200", 200, status)
        } finally {
            conn.disconnect()
        }
    }

    private fun assertNoRawNetworkErrorLeaks() {
        assertFalse(hasSubstringNode("unexpected end of stream"))
        assertFalse(hasSubstringNode("end of stream"))
        assertFalse(hasSubstringNode("http://127.0.0.1"))
        assertFalse(hasSubstringNode("127.0.0.1:"))
        assertFalse(hasSubstringNode("http://localhost"))
        assertFalse(hasSubstringNode("Failed to connect"))
    }

    private fun waitForCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(350)
        }
        return false
    }

    private fun waitForNode(text: String, timeoutMs: Long): Boolean =
        waitForCondition(timeoutMs) { hasAnyNodeWithText(text) }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()
        }.getOrDefault(false)

    private fun hasSubstringNode(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text, substring = true, ignoreCase = true, useUnmergedTree = true)
                .fetchSemanticsNodes()
                .isNotEmpty()
        }.getOrDefault(false)

    private fun isDisplayed(node: SemanticsNodeInteraction): Boolean =
        runCatching { node.assertIsDisplayed() }.isSuccess

    private fun waitForText(text: String, timeoutMs: Long) {
        try {
            composeRule.waitUntil(timeoutMillis = timeoutMs) {
                hasAnyNodeWithText(text)
            }
        } catch (err: Throwable) {
            throw AssertionError("Timed out waiting for text='$text' (labels=${safeVisibleLabels()})", err)
        }
    }

    private fun waitForScrollableNode(text: String, timeoutMs: Long): Boolean {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            if (hasAnyNodeWithText(text)) {
                return true
            }
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val nodes = scrollables.fetchSemanticsNodes()
            for (index in nodes.indices) {
                if (runCatching { scrollables[index].performScrollToNode(hasText(text)) }.isSuccess) {
                    composeRule.waitForIdle()
                    if (hasAnyNodeWithText(text)) {
                        return true
                    }
                }
            }
            val primaryIdx = nodes.indices.maxByOrNull { nodes[it].boundsInRoot.height }
            if (primaryIdx != null) {
                runCatching { scrollables[primaryIdx].performTouchInput { swipeUp() } }
                composeRule.waitForIdle()
                if (hasAnyNodeWithText(text)) {
                    return true
                }
            }
            Thread.sleep(250L)
        }
        return hasAnyNodeWithText(text)
    }

    private fun waitForScrollableText(text: String, timeoutMs: Long) {
        if (!waitForScrollableNode(text, timeoutMs)) {
            waitForText(text, timeoutMs = 1_000L)
        }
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
        val nodes = scrollables.fetchSemanticsNodes()
        for (index in nodes.indices) {
            if (runCatching { scrollables[index].performScrollToNode(hasText(label)) }.isSuccess) {
                composeRule.waitForIdle()
                break
            }
        }
        val target = composeRule.onAllNodesWithText(label).onFirst()
        runCatching { target.performScrollTo() }
        composeRule.waitForIdle()
        val primaryIdx = nodes.indices.maxByOrNull { nodes[it].boundsInRoot.height }
        if (!isDisplayed(target) && primaryIdx != null) {
            repeat(5) {
                if (!isDisplayed(target)) {
                    runCatching { scrollables[primaryIdx].performTouchInput { swipeUp() } }
                    composeRule.waitForIdle()
                }
            }
        }
        target.assertIsDisplayed()
        target.performClick()
        composeRule.waitForIdle()
    }

    private fun logSafeScreen(stage: String) {
        Log.i("RepE2e", "branch=4 stage=$stage labels=${safeVisibleLabels()}")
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
        private val SENSITIVE_CODE_REGEX = Regex("[0-9A-Fa-f]{4,}|[0-9A-Fa-f]{3}\\s*[-—–]\\s*[0-9A-Fa-f]{3}")
    }
}
