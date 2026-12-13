package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.net.Uri
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.prefs.DisplayMode
import org.junit.Assert.assertEquals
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

        ActivityScenario.launch<MainActivity>(launchIntent).use { scenario ->
            try {
                completeInitialPairing()

                waitForText("프로젝트", timeoutMs = 20_000L)
                composeRule.onAllNodesWithText("프로젝트").onFirst().performClick()
                composeRule.waitForIdle()

                waitForScrollableText(expectedProject, timeoutMs = 20_000L)
                scrollToAndClick(expectedProject)

                waitForScrollableText("작업 · PR", timeoutMs = 15_000L)
                scrollToAndClick("작업 · PR")

                waitForScrollableText(expectedSession, timeoutMs = 20_000L)
                scrollToAndClick(expectedSession)

                assertSessionPreservedWithoutPairingReentry(expectedProject, expectedSession)

                val beforeRecreateId = currentActivityIdentity(scenario)
                scenario.onActivity { activity ->
                    activity.devicePrefs.setDisplayMode(DisplayMode.DARK)
                }
                composeRule.waitForIdle()
                scenario.onActivity { activity ->
                    activity.devicePrefs.setDisplayMode(DisplayMode.LIGHT)
                }
                composeRule.waitForIdle()

                scenario.recreate()
                composeRule.waitForIdle()

                val afterThemeRecreateId = currentActivityIdentity(scenario)
                assertNotEquals(beforeRecreateId, afterThemeRecreateId)
                scenario.onActivity { activity ->
                    assertEquals(DisplayMode.LIGHT, activity.devicePrefs.state.value.displayMode)
                }
                assertSessionPreservedWithoutPairingReentry(expectedProject, expectedSession)

                val afterLandscapeId = rotateAndWaitForOrientation(
                    scenario = scenario,
                    requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE,
                    expectedOrientation = Configuration.ORIENTATION_LANDSCAPE,
                    previousActivityId = afterThemeRecreateId,
                )
                assertNotEquals(afterThemeRecreateId, afterLandscapeId)
                assertSessionPreservedWithoutPairingReentry(expectedProject, expectedSession)

                val afterPortraitId = rotateAndWaitForOrientation(
                    scenario = scenario,
                    requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT,
                    expectedOrientation = Configuration.ORIENTATION_PORTRAIT,
                    previousActivityId = afterLandscapeId,
                )
                assertNotEquals(afterLandscapeId, afterPortraitId)
                assertSessionPreservedWithoutPairingReentry(expectedProject, expectedSession)
            } finally {
                runCatching {
                    scenario.onActivity { activity ->
                        activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
                    }
                }
            }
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

        ActivityScenario.launch<MainActivity>(launcherIntent).use { scenario ->
            waitForText("프로젝트", timeoutMs = 20_000L)
            assertNoPairingPromptVisible()

            scenario.onActivity { activity ->
                val freshIntent = Intent(Intent.ACTION_VIEW, Uri.parse(newPairUri), activity, MainActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                }
                activity.startActivity(freshIntent)
            }
            composeRule.waitForIdle()

            waitForText("호스트 확인", timeoutMs = 15_000L)
            composeRule.onAllNodesWithText("호스트 확인").onFirst().assertIsDisplayed()
            composeRule.onAllNodesWithText("1 / 4").onFirst().assertIsDisplayed()

            scrollToAndClick("뒤로")
            waitForText("프로젝트", timeoutMs = 15_000L)
            assertNoPairingPromptVisible()

            scenario.recreate()
            composeRule.waitForIdle()

            waitForText("프로젝트", timeoutMs = 15_000L)
            assertNoPairingPromptVisible()
        }
    }

    private fun currentActivityIdentity(scenario: ActivityScenario<MainActivity>): Int {
        var identity = 0
        scenario.onActivity { activity ->
            identity = System.identityHashCode(activity)
        }
        return identity
    }

    private fun rotateAndWaitForOrientation(
        scenario: ActivityScenario<MainActivity>,
        requestedOrientation: Int,
        expectedOrientation: Int,
        previousActivityId: Int,
    ): Int {
        scenario.onActivity { activity ->
            activity.requestedOrientation = requestedOrientation
        }
        composeRule.waitUntil(timeoutMillis = 20_000L) {
            runCatching {
                var matched = false
                scenario.onActivity { activity ->
                    val orientationOk = activity.resources.configuration.orientation == expectedOrientation
                    val recreated = System.identityHashCode(activity) != previousActivityId
                    matched = orientationOk && recreated
                }
                matched
            }.getOrDefault(false)
        }
        composeRule.waitForIdle()
        var actualOrientation = Configuration.ORIENTATION_UNDEFINED
        var actualIdentity = 0
        scenario.onActivity { activity ->
            actualOrientation = activity.resources.configuration.orientation
            actualIdentity = System.identityHashCode(activity)
        }
        assertEquals(expectedOrientation, actualOrientation)
        return actualIdentity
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
        composeRule.onAllNodesWithText("오프라인 상태에서는 메시지를 보낼 수 없습니다. 연결 후 다시 시도해 주세요.").assertCountEquals(0)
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
        waitForScrollableText("홈으로", timeoutMs = 15_000L)
        scrollToAndClick("홈으로")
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
