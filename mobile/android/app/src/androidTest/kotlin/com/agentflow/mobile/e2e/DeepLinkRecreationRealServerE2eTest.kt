package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.net.Uri
import android.os.Bundle
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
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
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.prefs.DisplayMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runners.MethodSorters

@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class DeepLinkRecreationRealServerE2eTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun t1_consumedPairingDeepLinkDoesNotReopenAfterThemeAndRotationRecreation() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) {
            "Missing instrumentation argument 'afdesk_pair_uri'"
        }
        val expectedProject = args.getString("afdesk_expected_project")?.trim().orEmpty().ifEmpty { "ux4b-demo-repo" }
        val expectedSession = args.getString("afdesk_expected_session")?.trim().orEmpty().ifEmpty { "UX4b Active Session" }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        try {
            val initialActivity = launchMainActivity(launchIntent)
            completeInitialPairing()

            composeRule.waitUntil(timeoutMillis = 20_000L) {
                composeRule.onAllNodes(hasContentDescription("프로젝트")).fetchSemanticsNodes().isNotEmpty()
            }
            composeRule.onAllNodes(hasContentDescription("프로젝트")).onFirst().performClick()
            composeRule.waitForIdle()

            waitForScrollableText(expectedProject, timeoutMs = 20_000L)
            scrollToAndClick(expectedProject)

            waitForScrollableText("이슈 · PR", timeoutMs = 15_000L)
            scrollToAndClick("이슈 · PR")

            waitForScrollableText(expectedSession, timeoutMs = 20_000L)
            scrollToAndClick(expectedSession)

            assertSessionPreservedWithoutPairingReentry(expectedProject, expectedSession)

            val beforeThemeActivity = currentResumedMainActivity() ?: initialActivity
            runOnMain {
                beforeThemeActivity.devicePrefs.setDisplayMode(DisplayMode.DARK)
            }
            composeRule.waitForIdle()
            runOnMain {
                beforeThemeActivity.devicePrefs.setDisplayMode(DisplayMode.LIGHT)
            }
            composeRule.waitForIdle()

            val afterThemeRecreate = recreateAndWaitForNewActivity(beforeThemeActivity)
            assertEquals(DisplayMode.LIGHT, afterThemeRecreate.devicePrefs.state.value.displayMode)
            assertSessionPreservedWithoutPairingReentry(expectedProject, expectedSession)

            val afterLandscape = rotateAndWaitForNewActivity(
                previousActivity = afterThemeRecreate,
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE,
                expectedOrientation = Configuration.ORIENTATION_LANDSCAPE,
            )
            assertSessionPreservedWithoutPairingReentry(expectedProject, expectedSession)

            rotateAndWaitForNewActivity(
                previousActivity = afterLandscape,
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT,
                expectedOrientation = Configuration.ORIENTATION_PORTRAIT,
            )
            assertSessionPreservedWithoutPairingReentry(expectedProject, expectedSession)
        } finally {
            finishAllMainActivities()
        }
    }

    @Test
    fun t2_freshPairingDeepLinkViaOnNewIntentOpensPairingOnce() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val newPairUri = args.getString("afdesk_new_pair_uri")?.trim().orEmpty()
        require(newPairUri.isNotEmpty()) {
            "Missing instrumentation argument 'afdesk_new_pair_uri'"
        }
        if (pairUri.isNotEmpty()) {
            require(newPairUri != pairUri) {
                "'afdesk_new_pair_uri' must be distinct from 'afdesk_pair_uri'"
            }
        }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launcherIntent = Intent(context, MainActivity::class.java)

        try {
            val activity = launchMainActivity(launcherIntent)
            composeRule.waitUntil(timeoutMillis = 20_000L) {
                composeRule.onAllNodes(hasContentDescription("프로젝트")).fetchSemanticsNodes().isNotEmpty()
            }
            assertNoPairingPromptVisible()

            runOnMain {
                val freshIntent = Intent(Intent.ACTION_VIEW, Uri.parse(newPairUri), activity, MainActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                }
                activity.startActivity(freshIntent)
            }
            InstrumentationRegistry.getInstrumentation().waitForIdleSync()
            composeRule.waitForIdle()

            waitForText("호스트 확인", timeoutMs = 15_000L)
            composeRule.onAllNodesWithText("호스트 확인").onFirst().assertIsDisplayed()
            composeRule.onAllNodesWithText("1 / 4").onFirst().assertIsDisplayed()

            scrollToAndClick("뒤로")
            composeRule.waitUntil(timeoutMillis = 15_000L) {
                composeRule.onAllNodes(hasContentDescription("프로젝트")).fetchSemanticsNodes().isNotEmpty()
            }
            assertNoPairingPromptVisible()

            val currentBeforeRecreate = requireNotNull(currentResumedMainActivity())
            recreateAndWaitForNewActivity(currentBeforeRecreate)

            composeRule.waitUntil(timeoutMillis = 15_000L) {
                composeRule.onAllNodes(hasContentDescription("프로젝트")).fetchSemanticsNodes().isNotEmpty()
            }
            assertNoPairingPromptVisible()
        } finally {
            finishAllMainActivities()
        }
    }

    @Test
    fun t3_qaDeepLinkClearsPendingQaUriAcrossActivityRecreation() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val qaUri = "agentflow://qa?afRun=run-qa-e2e&requestId=req-qa-e2e&attempt=1&platform=android&requiresBiometric=false"
        val qaIntent = Intent(Intent.ACTION_VIEW, Uri.parse(qaUri), context, MainActivity::class.java)
        val instrumentation = InstrumentationRegistry.getInstrumentation()

        try {
            val activity = launchMainActivity(qaIntent)
            val savedState = Bundle()
            runOnMain {
                instrumentation.callActivityOnSaveInstanceState(activity, savedState)
            }
            assertFalse(savedState.containsKey("agentflow.deeplink.pending_qa_uri"))

            val recreated = recreateAndWaitForNewActivity(activity)
            val resavedState = Bundle()
            runOnMain {
                instrumentation.callActivityOnSaveInstanceState(recreated, resavedState)
            }
            assertFalse(resavedState.containsKey("agentflow.deeplink.pending_qa_uri"))
        } finally {
            finishAllMainActivities()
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
            lastInfo = "id=${last?.let(System::identityHashCode)}, orientation=${last?.resources?.configuration?.orientation}"
        }
        throw AssertionError("Timed out waiting for RESUMED MainActivity matching condition ($lastInfo)")
    }

    private fun recreateAndWaitForNewActivity(previousActivity: MainActivity): MainActivity {
        val previousId = System.identityHashCode(previousActivity)
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        runOnMain {
            previousActivity.recreate()
        }
        val recreated = waitForMainActivity(timeoutMs = 20_000L) { current ->
            System.identityHashCode(current) != previousId &&
                !current.isFinishing &&
                !current.isDestroyed
        }
        instrumentation.waitForIdleSync()
        composeRule.waitForIdle()
        assertNotEquals(previousId, System.identityHashCode(recreated))
        return recreated
    }

    private fun rotateAndWaitForNewActivity(
        previousActivity: MainActivity,
        requestedOrientation: Int,
        expectedOrientation: Int,
    ): MainActivity {
        val previousId = System.identityHashCode(previousActivity)
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        runOnMain {
            previousActivity.requestedOrientation = requestedOrientation
        }
        val rotated = waitForMainActivity(timeoutMs = 20_000L) { current ->
            System.identityHashCode(current) != previousId &&
                current.resources.configuration.orientation == expectedOrientation &&
                !current.isFinishing &&
                !current.isDestroyed
        }
        instrumentation.waitForIdleSync()
        composeRule.waitForIdle()
        assertNotEquals(previousId, System.identityHashCode(rotated))
        assertEquals(expectedOrientation, rotated.resources.configuration.orientation)
        return rotated
    }

    private fun finishAllMainActivities() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val liveStages = listOf(
            Stage.RESUMED,
            Stage.PAUSED,
            Stage.STOPPED,
            Stage.CREATED,
            Stage.STARTED,
        )
        runOnMain {
            for (stage in liveStages) {
                ActivityLifecycleMonitorRegistry.getInstance()
                    .getActivitiesInStage(stage)
                    .filterIsInstance<MainActivity>()
                    .forEach { activity ->
                        activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
                        if (!activity.isFinishing) {
                            activity.finish()
                        }
                    }
            }
        }
        val deadlineMs = System.currentTimeMillis() + 15_000L
        while (System.currentTimeMillis() < deadlineMs) {
            var anyAlive = false
            runOnMain {
                anyAlive = liveStages.any { stage ->
                    ActivityLifecycleMonitorRegistry.getInstance()
                        .getActivitiesInStage(stage)
                        .any { it is MainActivity }
                }
            }
            if (!anyAlive) break
            Thread.sleep(150L)
        }
        instrumentation.waitForIdleSync()
    }

    private fun assertNoPairingPromptVisible() {
        composeRule.onAllNodesWithText("호스트 확인").assertCountEquals(0)
        composeRule.onAllNodesWithText("코드가 같습니다").assertCountEquals(0)
        composeRule.onAllNodesWithText("주소가 같습니다").assertCountEquals(0)
        composeRule.onAllNodesWithText("1 / 4").assertCountEquals(0)
    }

    private fun assertSessionPreservedWithoutPairingReentry(
        expectedProject: String,
        expectedSession: String,
    ) {
        assertNoPairingPromptVisible()
        waitForText(expectedSession, timeoutMs = 15_000L)
        waitForText(expectedProject, timeoutMs = 15_000L)
        composeRule.onAllNodesWithText(expectedSession).onFirst().assertIsDisplayed()
        composeRule.onAllNodesWithText(expectedProject).onFirst().assertIsDisplayed()
        composeRule.onAllNodesWithText("대화를 불러오지 못했습니다").assertCountEquals(0)
        composeRule.onAllNodesWithText(NaraReconnectionCopy.OFFLINE).assertCountEquals(0)
    }

    private fun completeInitialPairing() {
        waitForText("호스트 확인", timeoutMs = 20_000L)
        composeRule.onAllNodesWithText("1 / 4").onFirst().assertIsDisplayed()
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
            throw AssertionError("Pairing failed against real server during registration step")
        }
        waitForScrollableText("완료", timeoutMs = 15_000L)
        scrollToAndClick("완료")

        waitForText("연결됨", timeoutMs = 15_000L)
        waitForScrollableText("대화로", timeoutMs = 15_000L)
        scrollToAndClick("대화로")
    }

    private fun hasAnyNodeWithText(text: String): Boolean {
        return composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()
    }

    private fun isDisplayed(node: SemanticsNodeInteraction): Boolean {
        return runCatching { node.assertIsDisplayed() }.isSuccess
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
            Thread.sleep(250L)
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
}
