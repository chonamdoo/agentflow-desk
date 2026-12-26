package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Bitmap
import android.net.Uri
import android.util.Log
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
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
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.unit.dp
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDockMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowStartMetrics
import com.agentflow.mobile.prefs.DisplayMode
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class ProjectHome1193RealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    private fun withPairedHome(checkHome: (MainActivity) -> Unit) {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) {
            "Missing instrumentation argument 'afdesk_pair_uri'; run via cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools -- mobile-real-server-ui-e2e --platform android"
        }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        var launchedActivity: MainActivity? = null
        try {
            launchedActivity = launchMainActivity(launchIntent)
            completeInitialPairing()

            waitForTag("home-starter-list", timeoutMs = 20_000L)
            checkHome(launchedActivity)
        } finally {
            finishAllMainActivities(launchedActivity)
        }
    }

    private fun composerShowsTheThemeRingOnlyOnFocusAndKeepsKoreanInput(activity: MainActivity) {
        val dark = when (activity.devicePrefs.state.value.displayMode) {
            DisplayMode.SYSTEM ->
                (activity.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
            DisplayMode.LIGHT -> false
            DisplayMode.DARK -> true
        }
        val colors = if (dark) AgentFlowDarkColors else AgentFlowLightColors
        val ring = colors.ring.toArgb()
        val accent = colors.accent.toArgb()
        val input = composeRule.onNodeWithTag("composer-input")
        val card = composeRule.onNodeWithTag("composer-container")

        fun checkBorder(focused: Boolean) {
            val image = card.assertIsDisplayed().captureToImage().asAndroidBitmap()
            val columns = image.width / 4 until image.width * 3 / 4
            assertTrue(!columns.isEmpty() && image.height > 1)
            val ringCount = columns.count { image.getPixel(it, 1) == ring }
            val accentCount = columns.count { image.getPixel(it, 1) == accent }
            val ringCoverage = (0 until image.width).count { image.getPixel(it, 1) == ring }.toFloat() / image.width
            val sample = "dark=$dark focused=$focused ring=$ringCount accent=$accentCount columns=${columns.count()} coverage=$ringCoverage"
            Log.i("HomeFocus", sample)
            assertTrue(sample, if (focused) ringCoverage >= 0.60f else ringCoverage < 0.05f)
            assertEquals(sample, 0, accentCount)
            assertEquals(sample, if (focused) columns.count() else 0, ringCount)
            if (InstrumentationRegistry.getArguments().getString("afdesk_capture") == "true") {
                val file = File(activity.cacheDir, if (focused) "focused.png" else "unfocused.png")
                file.outputStream().use { assertTrue(image.compress(Bitmap.CompressFormat.PNG, 100, it)) }
            }
        }

        input.assertIsDisplayed().assertIsNotFocused()
        checkBorder(false)
        input.performTouchInput { click() }
        input.assertIsFocused()
        input.performTextReplacement("  포커스 링 점검  ")
        input.assertIsFocused()
        assertEquals("  포커스 링 점검  ", composerText())
        checkBorder(true)
        assertZeroSends()
    }

    private fun tabsReturnToHomeWithReachableQuickMenu(activity: MainActivity) {
        val config = activity.resources.configuration
        val tablet = minOf(config.smallestScreenWidthDp, config.screenWidthDp).dp >= AgentFlowDockMetrics.tabletMinWidth
        val tab = SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)
        composeRule.onAllNodes(tab).assertCountEquals(if (tablet) 4 else 3)
        for (label in listOf("확인", "프로젝트", "홈")) {
            val target = composeRule.onNode(tab and hasText(label))
            target.assertIsDisplayed().performClick()
            target.assertIsSelected()
            if (label != "홈") {
                if (tablet) {
                    val bots = composeRule.onNode(tab and hasText("봇"))
                    bots.assertIsDisplayed().performClick()
                    bots.assertIsSelected()
                    composeRule.onAllNodes(tab).assertCountEquals(4)
                } else {
                    if (label == "프로젝트") composeRule.openBotsFromProjectMenu() else composeRule.openBotsFromHeader()
                    composeRule.onAllNodes(tab).assertCountEquals(0)
                }
                composeRule.closeBotList()
                target.assertIsSelected()
            }
        }
        waitForTag("home-drawer-button", timeoutMs = 10_000L)
        val drawer = composeRule.onNodeWithTag("home-drawer-button").assertIsDisplayed()
        val bounds = drawer.getUnclippedBoundsInRoot()
        assertTrue((bounds.right - bounds.left).value >= 48f && (bounds.bottom - bounds.top).value >= 48f)
        drawer.performTouchInput { click() }
        waitForTag("home-drawer-heading", timeoutMs = 10_000L)
        val rootBounds = composeRule.onRoot().getUnclippedBoundsInRoot()
        val panelBounds = composeRule.onNodeWithTag("mobile-menu-sheet", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals(rootBounds.top, panelBounds.top)
        assertEquals(rootBounds.bottom, panelBounds.bottom)
        assertTrue(panelBounds.right < rootBounds.right)
        composeRule.onNodeWithContentDescription("전체 검색").assertIsDisplayed()
        composeRule.onNodeWithText("새 대화").assertIsDisplayed()
        composeRule.onNodeWithText("최근 대화").assertIsDisplayed()
        composeRule.onNodeWithText("연결 · 채널").assertExists()
        composeRule.onNodeWithContentDescription("메뉴 닫기").assertIsDisplayed().performClick()
        waitForTag("home-idle-scroll", timeoutMs = 10_000L)
        composeRule.onNode(tab and hasText("홈")).assertIsSelected()
    }

    @Test
    fun homeNeutralStartersDraftConflictAndUndoKeepZeroSendsAgainstRealServer() {
        withPairedHome { activity ->
            val start = composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().getUnclippedBoundsInRoot()
            val text = composeRule.onNodeWithText("글 다듬기", useUnmergedTree = true).getUnclippedBoundsInRoot()
            val stacked = AgentFlowStartMetrics.stacked(activity.resources.configuration.screenWidthDp)
            val heading = composeRule.onNodeWithTag("home-welcome-header", useUnmergedTree = true).getUnclippedBoundsInRoot()
            val title = composeRule.onNodeWithText("무엇을 도와드릴까요?").getUnclippedBoundsInRoot()
            val titleTop = AgentFlowStartMetrics.logo + AgentFlowStartMetrics.logoGap
            assertEquals(titleTop.value, (title.top - heading.top).value, 0.5f)
            val titleSize = AgentFlowStartMetrics.heading(activity.resources.configuration.screenWidthDp)
            with(composeRule.density) {
                val referenceHeight = (titleSize * AgentFlowStartMetrics.headingLineRatio).toPx()
                val measuredHeight = (title.bottom - title.top).toPx()
                assertEquals(referenceHeight, measuredHeight, 0.5f)
            }
            val directory = composeRule.onNodeWithText("내 봇과 그룹").getUnclippedBoundsInRoot()
            assertTrue(directory.top >= title.bottom + AgentFlowStartMetrics.directoryGap - 0.5.dp)
            assertTrue(directory.right - directory.left >= AgentFlowStartMetrics.directoryMinWidth - 0.5.dp)
            assertTrue(start.top >= heading.bottom + AgentFlowStartMetrics.groupGap - 0.5.dp)
            val labelOffset = (text.top - start.top).value
            assertTrue(if (stacked) labelOffset >= 60f else labelOffset < 58f)
            assertTrue(start.bottom - start.top >= AgentFlowStartMetrics.cardMinHeight(stacked) - 0.5.dp)
            composerShowsTheThemeRingOnlyOnFocusAndKeepsKoreanInput(activity)
            resetComposer(activity)
            composeRule.onNodeWithTag("home-starter-group").assertIsDisplayed()
            composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithTag("home-starter-row-organize-todos").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithTag("home-starter-row-continue-project").performScrollTo().assertIsDisplayed()
            assertZeroSends()

            val polishPrompt = "아래 메모를 읽는 사람이 이해하기 쉽게 자연스럽게 다듬어 주세요."
            val todoPrompt = "해야 할 일을 우선순위와 순서대로 정리해 주세요."

            composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().performClick()
            composeRule.waitForIdle()
            assertEquals(polishPrompt, composerText())
            assertEquals(TextRange(polishPrompt.length), composerSelection())
            composeRule.onNodeWithTag("home-starter-undo-banner").assertIsDisplayed()
            assertZeroSends()

            composeRule.onNodeWithTag("home-starter-undo-button").performClick()
            composeRule.waitForIdle()
            assertEquals("", composerText())
            composeRule.onAllNodesWithTag("home-starter-undo-banner").assertCountEquals(0)
            assertZeroSends()

            composeRule.onNodeWithTag("composer-input").performTextReplacement("@")
            composeRule.waitForIdle()
            assertEquals("@", composerText())
            assertZeroSends()
            composeRule.onNodeWithTag("composer-input").performTextReplacement("")
            composeRule.waitForIdle()

            val existingDraft = "  기존 메모 초안  "
            composeRule.onNodeWithTag("composer-input").performTextReplacement(existingDraft)
            composeRule.waitForIdle()
            assertEquals(existingDraft, composerText())

            composeRule.onNodeWithTag("home-starter-row-organize-todos").performScrollTo().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("starter-conflict-dialog").assertIsDisplayed()
            composeRule.onNodeWithText("이어 붙이기").assertIsDisplayed()
            composeRule.onNodeWithText("덮어쓰기").assertIsDisplayed()
            composeRule.onNodeWithText("취소").assertIsDisplayed()

            composeRule.onNodeWithTag("starter-conflict-cancel").performScrollTo().performClick()
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("starter-conflict-dialog").assertCountEquals(0)
            assertEquals(existingDraft, composerText())
            assertZeroSends()

            composeRule.onNodeWithTag("home-starter-row-organize-todos").performScrollTo().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("starter-conflict-append").performScrollTo().performClick()
            composeRule.waitForIdle()
            val expectedAppended = "$existingDraft\n$todoPrompt"
            assertEquals(expectedAppended, composerText())
            assertEquals(TextRange(expectedAppended.length), composerSelection())
            composeRule.onNodeWithTag("home-starter-undo-banner").assertIsDisplayed()
            assertZeroSends()

            composeRule.onNodeWithTag("home-starter-undo-button").performClick()
            composeRule.waitForIdle()
            assertEquals(existingDraft, composerText())
            composeRule.onAllNodesWithTag("home-starter-undo-banner").assertCountEquals(0)
            assertZeroSends()

            composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("starter-conflict-overwrite").performScrollTo().performClick()
            composeRule.waitForIdle()
            assertEquals(polishPrompt, composerText())
            assertEquals(TextRange(polishPrompt.length), composerSelection())
            composeRule.onNodeWithTag("home-starter-undo-banner").assertIsDisplayed()
            assertZeroSends()

            composeRule.onNodeWithTag("home-starter-undo-button").performClick()
            composeRule.waitForIdle()
            assertEquals(existingDraft, composerText())
            composeRule.onAllNodesWithTag("home-starter-undo-banner").assertCountEquals(0)
            assertZeroSends()
            resetComposer(activity)
            tabsReturnToHomeWithReachableQuickMenu(activity)
            assertZeroSends()
        }
    }

    private fun resetComposer(activity: MainActivity) {
        val input = composeRule.onNodeWithTag("composer-input")
        input.performTextReplacement("")
        composeRule.waitForIdle()
        val ime = WindowInsetsCompat.Type.ime()
        runOnMain {
            val window = activity.window
            WindowCompat.getInsetsController(window, window.decorView).hide(ime)
            activity.currentFocus?.clearFocus()
        }
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            var hidden = false
            runOnMain {
                hidden = ViewCompat.getRootWindowInsets(activity.window.decorView)?.isVisible(ime) == false
            }
            hidden
        }
        input.assertIsNotFocused()
        assertEquals("", composerText())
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
            Log.i("ProjectHome1193E2E", "stage=after_destroy stages=[$lastStages]")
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
        val finishButton = waitForAnyScrollableText(listOf("홈으로", "닫기"), timeoutMs = 15_000L)
        scrollToAndClick(finishButton)
    }

    private fun composerText(): String =
        composeRule.onNodeWithTag("composer-input")
            .fetchSemanticsNode()
            .config[SemanticsProperties.EditableText]
            .text

    private fun composerSelection(): TextRange =
        composeRule.onNodeWithTag("composer-input")
            .fetchSemanticsNode()
            .config[SemanticsProperties.TextSelectionRange]

    private fun assertZeroSends() {
        composeRule.onAllNodesWithTag("home-idle-scroll").assertCountEquals(1)
        composeRule.onAllNodesWithText("전달하는 중…").assertCountEquals(0)
        composeRule.onAllNodesWithText("응답을 기다리는 중…").assertCountEquals(0)
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()
        }.getOrDefault(false)

    private fun hasAnyNodeWithTag(tag: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()
        }.getOrDefault(false)

    private fun isDisplayed(node: SemanticsNodeInteraction): Boolean =
        runCatching { node.assertIsDisplayed() }.isSuccess

    private fun waitForTag(tag: String, timeoutMs: Long) {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            if (hasAnyNodeWithTag(tag)) {
                return
            }
            Thread.sleep(250L)
        }
        throw AssertionError("Timed out waiting for tag='$tag' (labels=${safeVisibleLabels()})")
    }

    private fun waitForText(text: String, timeoutMs: Long) {
        try {
            composeRule.waitUntil(timeoutMillis = timeoutMs) {
                hasAnyNodeWithText(text)
            }
        } catch (err: Throwable) {
            throw AssertionError("Timed out waiting for text='$text' (labels=${safeVisibleLabels()})", err)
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
        private val SENSITIVE_CODE_REGEX = Regex("[0-9A-Fa-f]{4,}|\\b\\d{3}[\\s-]\\d{3}\\b")
    }
}
