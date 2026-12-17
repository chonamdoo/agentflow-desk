package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.view.PixelCopy
import android.util.Log
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTouchHeightIsEqualTo
import androidx.compose.ui.test.assertTouchWidthIsEqualTo
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDrawerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.isSystemNightMode
import com.agentflow.mobile.prefs.DisplayMode
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class HomeTopChromeRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun homeDrawerButtonMeetsMinimumTouchTargetAgainstRealServer() {
        val pairUri = InstrumentationRegistry.getArguments().getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        composeRule.withRealServerMainActivity(launchIntent) { activity ->
            logSafeScreen("after_launch")
            completeInitialPairing()
            logSafeScreen("after_pairing_home")
            assertWindowEdges(activity, drawer = false)
            composeRule.onNodeWithTag("home-status-pill")
                .assertIsDisplayed()
                .assertTouchWidthIsEqualTo(48.dp)
                .assertTouchHeightIsEqualTo(48.dp)

            waitForContentDescription("빠른 메뉴 열기", timeoutMs = 20_000L)
            composeRule.onNodeWithContentDescription("빠른 메뉴 열기")
                .assertIsDisplayed()
                .assertWidthIsAtLeast(44.dp)
                .assertHeightIsAtLeast(44.dp)
                .performClick()
            waitForContentDescription("메뉴 닫기", timeoutMs = 5_000L)
            composeRule.onNodeWithContentDescription("메뉴 닫기")
                .assertIsDisplayed()
                .assertTouchWidthIsEqualTo(48.dp)
                .assertTouchHeightIsEqualTo(48.dp)
            assertWindowEdges(activity, drawer = true)
            composeRule.onNodeWithContentDescription("빠른 메뉴 열기").assertDoesNotExist()
            composeRule.onRoot().performKeyInput { pressKey(Key.Escape) }
            waitForContentDescription("빠른 메뉴 열기", timeoutMs = 5_000L)
            composeRule.onNodeWithContentDescription("메뉴 닫기").assertDoesNotExist()
            assertWindowEdges(activity, drawer = false)
        }
    }

    private fun assertWindowEdges(activity: MainActivity, drawer: Boolean) {
        val result = CompletableFuture<Int>()
        val dark = when (activity.devicePrefs.state.value.displayMode) {
            DisplayMode.SYSTEM -> isSystemNightMode(activity.resources.configuration)
            DisplayMode.LIGHT -> false
            DisplayMode.DARK -> true
        }
        val colors = (if (dark) AgentFlowDarkColors else AgentFlowLightColors).mobileShell()
        val frame = composeRule.runOnIdle {
            val view = activity.window.decorView
            val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            PixelCopy.request(activity.window, bitmap, { result.complete(it) }, Handler(Looper.getMainLooper()))
            bitmap
        }
        try {
            assertEquals(PixelCopy.SUCCESS, result.get(5, TimeUnit.SECONDS))
            val left = frame.width / 16
            val right = frame.width - left - 1
            val shadow = AgentFlowDrawerMetrics.panelShadow
            val inShadow = drawer && with(composeRule.density) {
                val panel = AgentFlowDrawerMetrics.widthFor(frame.width.toDp())
                right.toDp() <= panel + shadow.offset.x + shadow.radius * 2
            }
            val background = colors.bg.toArgb()
            val shaded = shadow.color.compositeOver(colors.bg).toArgb()
            assertEquals("Uniform right edge", frame.getPixel(right, 0), frame.getPixel(right, frame.height - 1))
            for (y in listOf(0, frame.height - 1)) {
                val expected = if (drawer) colors.menuBackground else colors.bg
                assertEquals("Left edge at row $y", expected.toArgb(), frame.getPixel(left, y))
                val actual = frame.getPixel(right, y)
                if (inShadow) {
                    for (shift in listOf(0, 8, 16, 24)) {
                        val from = (background ushr shift) and 255
                        val to = (shaded ushr shift) and 255
                        val channel = (actual ushr shift) and 255
                        assertTrue("Shadow at row $y", channel in minOf(from, to)..maxOf(from, to))
                    }
                } else {
                    assertEquals("Right edge at row $y", background, actual)
                }
            }
        } finally {
            result.whenComplete { _, _ -> frame.recycle() }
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
            throw AssertionError("Pairing failed against real server during registration step")
        }
        if (hasAnyNodeWithText("권한 등록")) {
            val doneBtn = waitForAnyScrollableText(listOf("완료", "생체 인증 없이 완료"), timeoutMs = 15_000L)
            scrollToAndClick(doneBtn)
            logSafeScreen("after_step4_permissions_done")
        }

        waitForText("연결됨", timeoutMs = 15_000L)
        logSafeScreen("step5_connected")
        waitForScrollableText("홈으로", timeoutMs = 15_000L)
        scrollToAndClick("홈으로")
        logSafeScreen("after_home_cta")
    }

    private fun waitForContentDescription(desc: String, timeoutMs: Long) {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            val found = runCatching {
                composeRule.onAllNodesWithContentDescription(desc).fetchSemanticsNodes().isNotEmpty()
            }.getOrDefault(false)
            if (found) {
                return
            }
            Thread.sleep(250L)
        }
        throw AssertionError("Timed out waiting for contentDescription='$desc'")
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()
        }.getOrDefault(false)

    private fun isDisplayed(node: SemanticsNodeInteraction): Boolean =
        runCatching { node.assertIsDisplayed() }.isSuccess

    private fun waitForText(text: String, timeoutMs: Long) {
        try {
            composeRule.waitUntil(timeoutMillis = timeoutMs) {
                hasAnyNodeWithText(text)
            }
        } catch (err: Throwable) {
            throw AssertionError("Timed out waiting for text='$text'", err)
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
        throw AssertionError("Timed out waiting for any of $labels")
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
        Log.i("RepE2e", "branch=2 stage=$stage")
    }

}
