package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.net.Uri
import android.util.Log
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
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
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.swipeUp
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import kotlin.math.abs
import kotlin.math.roundToInt
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class GenUiHydration1262RealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun phase1PairEnterBotSubmitFormAndOpenSameApproval() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val botName = args.getString("af1262_bot_name")?.trim().orEmpty()
        val sheetTitle = args.getString("af1262_sheet_title")?.trim().orEmpty()
        val a2uiTitle = args.getString("af1262_a2ui_title")?.trim().orEmpty()
        val capturePrefix = args.getString("af1262_prefix")?.trim().orEmpty()
        val expectedApprovalId = args.getString("af1262_expected_approval_id")?.trim().orEmpty()
        require(pairUri.isNotEmpty() && botName.isNotEmpty())

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)
        var launchedActivity: MainActivity? = null
        var primaryFailure: Throwable? = null
        try {
            launchedActivity = launchMainActivity(launchIntent)
            completeInitialPairing()
            openBotFromHome(botName)

            waitForText("보내면 승인 카드로 올라갑니다", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText("보내기").onFirst().assertIsDisplayed()
            if (sheetTitle.isNotEmpty()) {
                val sheetTrigger = scrollIntoViewAndWaitButton(sheetTitle, timeoutMs = 15_000L)
                tapNodeAtRealCoordinates(sheetTrigger, "phase1_open_sheet")
                waitForScrollableText("항목 1", timeoutMs = 15_000L)
                waitForScrollableText("항목 4", timeoutMs = 10_000L)
                Log.i(TAG, "stage=phase1_sheet_reached title=$sheetTitle")
                if (capturePrefix.isNotEmpty()) capture("$capturePrefix-01b-sheet-open")
                pressSystemBack()
                waitForScrollableText("보내면 승인 카드로 올라갑니다", timeoutMs = 15_000L)
            }
            if (a2uiTitle.isNotEmpty()) {
                waitForScrollableText(a2uiTitle, timeoutMs = 10_000L)
                waitForScrollableText("항목", timeoutMs = 10_000L)
                waitForScrollableText("값", timeoutMs = 10_000L)
                Log.i(TAG, "stage=phase1_a2ui_table_reached title=$a2uiTitle")
            }
            val submitButton = scrollIntoViewAndWaitButton("보내기", timeoutMs = 15_000L)
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-01-before-submit")

            val submitBounds = submitButton.fetchSemanticsNode().boundsInWindow
            Log.i(
                TAG,
                "stage=phase1_rapid_double_tap cx=${submitBounds.center.x.roundToInt()} cy=${submitBounds.center.y.roundToInt()} tapCount=2",
            )
            submitButton.performTouchInput {
                down(center)
                up()
                down(center)
                up()
            }
            composeRule.waitForIdle()
            waitForScrollableText("최초 제출 접수됨 · 승인 대기", timeoutMs = 20_000L)
            waitForScrollableText("보낸 값", timeoutMs = 10_000L)
            waitForScrollableText("승인 카드 열기", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText("보내기").assertCountEquals(0)
            composeRule.onAllNodesWithText("보내지 못했습니다").assertCountEquals(0)
            composeRule.onAllNodesWithText("이미 제출됨 · 중복 차단").assertCountEquals(0)
            composeRule.onAllNodesWithText("제출 기록됨 · 재전송 불가").assertCountEquals(0)

            val ctaNode = scrollIntoViewAndWaitButton("승인 카드 열기", timeoutMs = 20_000L)
            val rootBounds = composeRule.onRoot().fetchSemanticsNode().boundsInRoot
            val ctaBounds = ctaNode.fetchSemanticsNode().boundsInRoot
            val padLeft = ctaBounds.left - rootBounds.left
            val padRight = rootBounds.right - ctaBounds.right
            val symDiff = abs(padLeft - padRight)
            Log.i(TAG, "stage=phase1_after_submit rootW=${rootBounds.width} cta=[${ctaBounds.left},${ctaBounds.top},${ctaBounds.right},${ctaBounds.bottom}] padL=$padLeft padR=$padRight symDiff=$symDiff")
            assertTrue("CTA must have positive bounds: $ctaBounds", ctaBounds.width > 0f && ctaBounds.height > 0f)
            assertTrue("CTA asymmetric horizontal padding: $symDiff", symDiff <= 1.5f)
            assertTrue("CTA clipped horizontally", ctaBounds.left >= 0f && ctaBounds.right <= rootBounds.right)
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-02-after-submit-201")

            tapNodeAtRealCoordinates(ctaNode, "phase1_open_approval_cta")
            waitForText("확인 요청", timeoutMs = 20_000L)
            if (expectedApprovalId.isNotEmpty()) {
                waitForTag("approval-detail:$expectedApprovalId", timeoutMs = 15_000L)
            }
            val detailTag = findApprovalDetailTag()
            Log.i(TAG, "stage=phase1_opened_approval tag=$detailTag")
            assertTrue("Expected approval-detail tag on ApprovalScreen", detailTag.startsWith("approval-detail:"))
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-03-approval-detail")
        } catch (err: Throwable) {
            primaryFailure = err
            throw err
        } finally {
            finishSafely(launchedActivity, primaryFailure)
        }
    }

    @Test
    fun phase2ColdRestartAfterForceStopReentryZeroPostAndSameApproval() {
        val args = InstrumentationRegistry.getArguments()
        val botName = args.getString("af1262_bot_name")?.trim().orEmpty()
        val expectedApprovalId = args.getString("af1262_expected_approval_id")?.trim().orEmpty()
        val capturePrefix = args.getString("af1262_prefix")?.trim().orEmpty()
        require(botName.isNotEmpty() && expectedApprovalId.isNotEmpty())

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(context, MainActivity::class.java)
        var launchedActivity: MainActivity? = null
        var primaryFailure: Throwable? = null
        try {
            launchedActivity = launchMainActivity(launchIntent)
            openBotFromHome(botName)

            waitForScrollableText("제출 기록됨 · 재전송 불가", timeoutMs = 20_000L)
            waitForScrollableText("제출된 양식", timeoutMs = 10_000L)
            waitForScrollableText("승인 카드 열기", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText("보내기").assertCountEquals(0)
            composeRule.onAllNodesWithText("최초 제출 접수됨 · 승인 대기").assertCountEquals(0)
            composeRule.onAllNodesWithText("보내지 못했습니다").assertCountEquals(0)
            val ctaBeforeRotate = scrollIntoViewAndWaitButton("승인 카드 열기", timeoutMs = 20_000L)
            assertTrue(ctaBeforeRotate.fetchSemanticsNode().boundsInRoot.width > 0f)
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-04-after-force-stop-reentry")

            val beforeRotateActivity = requireNotNull(currentResumedMainActivity())
            val landscapeActivity = rotateAndWait(
                previous = beforeRotateActivity,
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE,
                expectedOrientation = Configuration.ORIENTATION_LANDSCAPE,
            )
            waitForScrollableText("제출 기록됨 · 재전송 불가", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText("보내기").assertCountEquals(0)
            Log.i(TAG, "stage=phase2_landscape_preserved orientation=${landscapeActivity.resources.configuration.orientation}")

            val portraitActivity = rotateAndWait(
                previous = landscapeActivity,
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT,
                expectedOrientation = Configuration.ORIENTATION_PORTRAIT,
            )
            waitForScrollableText("제출 기록됨 · 재전송 불가", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText("보내기").assertCountEquals(0)
            Log.i(TAG, "stage=phase2_portrait_preserved orientation=${portraitActivity.resources.configuration.orientation}")

            val ctaNode = scrollIntoViewAndWaitButton("승인 카드 열기", timeoutMs = 20_000L)
            tapNodeAtRealCoordinates(ctaNode, "phase2_open_approval_cta")
            waitForTag("approval-detail:$expectedApprovalId", timeoutMs = 20_000L)
            val detailTag = findApprovalDetailTag()
            Log.i(TAG, "stage=phase2_opened_approval tag=$detailTag expected=$expectedApprovalId")
            assertTrue("Reopened approval id mismatch: $detailTag", detailTag == "approval-detail:$expectedApprovalId")
            if (capturePrefix.isNotEmpty()) capture("$capturePrefix-05-after-force-stop-approval-detail")
        } catch (err: Throwable) {
            primaryFailure = err
            throw err
        } finally {
            finishSafely(launchedActivity, primaryFailure)
        }
    }

    @Test
    fun phase3ReadOnlyAndRevokedStayReadOnlyWithZeroWrites() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val botName = args.getString("af1262_bot_name")?.trim().orEmpty()
        val expectRevoked = args.getString("af1262_expect_revoked")?.trim()?.equals("true", ignoreCase = true) ?: false
        val capturePrefix = args.getString("af1262_prefix")?.trim().orEmpty()
        require(botName.isNotEmpty())

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = if (pairUri.isNotEmpty()) {
            Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)
        } else {
            Intent(context, MainActivity::class.java)
        }
        var launchedActivity: MainActivity? = null
        var primaryFailure: Throwable? = null
        try {
            launchedActivity = launchMainActivity(launchIntent)
            if (pairUri.isNotEmpty()) {
                completeInitialPairing()
            }
            if (expectRevoked) {
                waitForScrollableText(NaraReconnectionCopy.ACTION_RECONNECT, timeoutMs = 20_000L)
                composeRule.onAllNodesWithText("보내기").assertCountEquals(0)
                if (hasAnyNodeWithTag("home-drawer-button")) {
                    composeRule.onNodeWithTag("home-drawer-button").performClick()
                    waitForTag("home-drawer-heading", timeoutMs = 10_000L)
                    scrollToAndClick("봇 대화")
                    waitForScrollableText(NaraReconnectionCopy.COMPOSER_CLEARED, timeoutMs = 15_000L)
                    waitForScrollableText(NaraReconnectionCopy.ACTION_RECONNECT, timeoutMs = 10_000L)
                }
                composeRule.onAllNodesWithText("보내기").assertCountEquals(0)
                composeRule.onAllNodesWithText("보내면 승인 카드로 올라갑니다").assertCountEquals(0)
                Log.i(TAG, "stage=phase3_revoked_verified labels=${safeVisibleLabels()}")
                if (capturePrefix.isNotEmpty()) capture("$capturePrefix-06-revoked")
            } else {
                openBotFromHome(botName)
                waitForText("보내면 승인 카드로 올라갑니다", timeoutMs = 20_000L)
                composeRule.onAllNodesWithText("보내기").onFirst().performClick()
                waitForScrollableText("보내지 못했습니다", timeoutMs = 15_000L)
                waitForScrollableText("거부 — 읽기 전용 세션은 폼을 보낼 수 없습니다 (mobile_readonly)", timeoutMs = 10_000L)
                composeRule.onAllNodesWithText("최초 제출 접수됨 · 승인 대기").assertCountEquals(0)
                composeRule.onAllNodesWithText("승인 카드 열기").assertCountEquals(0)
                Log.i(TAG, "stage=phase3_readonly_verified labels=${safeVisibleLabels()}")
                if (capturePrefix.isNotEmpty()) capture("$capturePrefix-06-readonly")
            }
        } catch (err: Throwable) {
            primaryFailure = err
            throw err
        } finally {
            finishSafely(launchedActivity, primaryFailure)
        }
    }

    private fun openBotFromHome(botName: String) {
        waitForTag("home-drawer-button", timeoutMs = 25_000L)
        composeRule.onNodeWithTag("home-drawer-button").assertIsDisplayed().performClick()
        waitForTag("home-drawer-heading", timeoutMs = 10_000L)
        scrollToAndClick("봇 대화")
        waitForScrollableText(botName, timeoutMs = 20_000L)
        scrollToAndClick(botName)
    }

    private fun findApprovalDetailTag(): String {
        val root = composeRule.onRoot(useUnmergedTree = true).fetchSemanticsNode()
        fun walk(node: SemanticsNode): String? {
            val tag = node.config.getOrNull(SemanticsProperties.TestTag)
            if (tag != null && tag.startsWith("approval-detail:")) return tag
            for (child in node.children) {
                walk(child)?.let { return it }
            }
            return null
        }
        return walk(root).orEmpty()
    }

    private fun tapNodeAtRealCoordinates(node: SemanticsNodeInteraction, stage: String) {
        node.assertIsDisplayed().assertIsEnabled()
        val bounds = node.fetchSemanticsNode().boundsInWindow
        val cx = bounds.center.x.roundToInt()
        val cy = bounds.center.y.roundToInt()
        assertTrue("$stage non-positive boundsInWindow: $bounds", bounds.width > 0f && bounds.height > 0f && cx > 0 && cy > 0)
        Log.i(TAG, "stage=$stage coordTap=($cx,$cy) boundsInWindow=[${bounds.left},${bounds.top},${bounds.right},${bounds.bottom}]")
        val pfd = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand("input tap $cx $cy")
        android.os.ParcelFileDescriptor.AutoCloseInputStream(pfd).bufferedReader().use { it.readText() }
        InstrumentationRegistry.getInstrumentation().waitForIdleSync()
        composeRule.waitForIdle()
    }

    private fun pressSystemBack() {
        val pfd = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand("input keyevent 4")
        android.os.ParcelFileDescriptor.AutoCloseInputStream(pfd).bufferedReader().use { it.readText() }
        InstrumentationRegistry.getInstrumentation().waitForIdleSync()
        composeRule.waitForIdle()
    }

    private fun currentResumedMainActivity(): MainActivity? {
        var found: MainActivity? = null
        runOnMain {
            found = ActivityLifecycleMonitorRegistry.getInstance()
                .getActivitiesInStage(Stage.RESUMED)
                .filterIsInstance<MainActivity>()
                .lastOrNull()
        }
        return found
    }

    private fun rotateAndWait(
        previous: MainActivity,
        requestedOrientation: Int,
        expectedOrientation: Int,
    ): MainActivity {
        runOnMain { previous.requestedOrientation = requestedOrientation }
        val rotated = waitForMainActivity(timeoutMs = 20_000L) { current ->
            !current.isFinishing && !current.isDestroyed &&
                current.resources.configuration.orientation == expectedOrientation
        }
        InstrumentationRegistry.getInstrumentation().waitForIdleSync()
        composeRule.waitForIdle()
        return rotated
    }

    private fun capture(stem: String) {
        val pfd = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(
            "screencap -p /data/local/tmp/af1262e2e/$stem.png",
        )
        android.os.ParcelFileDescriptor.AutoCloseInputStream(pfd).bufferedReader().use { it.readText() }
        Log.i(TAG, "capture=$stem.png")
    }

    private fun finishSafely(launchedActivity: MainActivity?, primaryFailure: Throwable?) {
        val teardownFailure = runCatching { finishAllMainActivities(launchedActivity) }.exceptionOrNull()
        if (teardownFailure != null) {
            if (primaryFailure != null) {
                primaryFailure.addSuppressed(teardownFailure)
            } else {
                throw teardownFailure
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
                if (current != null && predicate(current)) matched = current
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
        if (expectedActivity != null) tracked.add(expectedActivity)
        runOnMain {
            for (stage in liveStages) {
                monitor.getActivitiesInStage(stage).filterIsInstance<MainActivity>().forEach { tracked.add(it) }
            }
            tracked.forEach { if (!it.isFinishing && !it.isDestroyed) it.finish() }
        }
        val deadlineMs = System.currentTimeMillis() + 15_000L
        var allDestroyed = false
        while (System.currentTimeMillis() < deadlineMs) {
            runOnMain {
                for (stage in liveStages) {
                    monitor.getActivitiesInStage(stage).filterIsInstance<MainActivity>().forEach { activity ->
                        tracked.add(activity)
                        if (!activity.isFinishing && !activity.isDestroyed) activity.finish()
                    }
                }
                val anyLive = liveStages.any { stage -> monitor.getActivitiesInStage(stage).any { it is MainActivity } }
                allDestroyed = !anyLive && tracked.all { monitor.getLifecycleStageOf(it) == Stage.DESTROYED }
            }
            if (allDestroyed) break
            Thread.sleep(150L)
        }
        instrumentation.waitForIdleSync()
        if (!allDestroyed) throw AssertionError("MainActivity did not reach Stage.DESTROYED within 15s")
    }

    private fun completeInitialPairing() {
        waitForText("호스트 확인", timeoutMs = 20_000L)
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
            throw AssertionError("Pairing failed against real server (labels=${safeVisibleLabels()})")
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
            if (hasAnyNodeWithTag(tag)) return
            Thread.sleep(250L)
        }
        throw AssertionError("Timed out waiting for tag='$tag' (labels=${safeVisibleLabels()})")
    }

    private fun hasAnyNodeWithTag(tag: String): Boolean =
        runCatching { composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching { composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

    private fun isDisplayed(node: SemanticsNodeInteraction): Boolean =
        runCatching { node.assertIsDisplayed() }.isSuccess

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) { hasAnyNodeWithText(text) }
    }

    private fun waitForScrollableText(text: String, timeoutMs: Long) {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        var attempt = 0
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
                runCatching {
                    if (attempt % 2 == 0) {
                        scrollables[0].performTouchInput { swipeDown() }
                    } else {
                        scrollables[0].performTouchInput { swipeUp() }
                    }
                }
                composeRule.waitForIdle()
            }
            attempt++
            Thread.sleep(250L)
        }
        throw AssertionError("Timed out waiting for scrollable text='$text' (labels=${safeVisibleLabels()})")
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

    private fun scrollIntoViewAndWaitButton(label: String, timeoutMs: Long): SemanticsNodeInteraction {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        var attempt = 0
        while (System.currentTimeMillis() < deadlineMs) {
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val count = scrollables.fetchSemanticsNodes().size
            for (index in 0 until count) {
                if (runCatching { scrollables[index].performScrollToNode(hasText(label)) }.isSuccess) {
                    composeRule.waitForIdle()
                    break
                }
            }
            val nodes = runCatching { composeRule.onAllNodesWithText(label).fetchSemanticsNodes() }.getOrDefault(emptyList())
            if (nodes.isNotEmpty()) {
                val target = composeRule.onAllNodesWithText(label).onFirst()
                runCatching { target.performScrollTo() }
                composeRule.waitForIdle()
                val bounds = runCatching { target.fetchSemanticsNode().boundsInRoot }.getOrNull()
                val ready = bounds != null && bounds.width > 0f && bounds.height > 0f &&
                    runCatching { target.assertIsDisplayed().assertIsEnabled() }.isSuccess
                if (ready) return target
            }
            if (count > 0) {
                runCatching {
                    if (attempt % 2 == 0) {
                        scrollables[0].performTouchInput { swipeDown() }
                    } else {
                        scrollables[0].performTouchInput { swipeUp() }
                    }
                }
                composeRule.waitForIdle()
            }
            attempt++
            Thread.sleep(250L)
        }
        throw AssertionError("Timed out waiting for visible enabled button='$label' (labels=${safeVisibleLabels()})")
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
        const val TAG = "AF1262E2E"
    }
}
