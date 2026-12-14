package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Bitmap
import android.net.Uri
import android.util.Log
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.prefs.DisplayMode
import com.agentflow.mobile.ui.components.measureTopBorderRingCoverage
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

class ComposerFocusRingRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun composerFocusesAndAcceptsInputAgainstRealServer() {
        val pairUri = InstrumentationRegistry.getArguments().getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val density = context.resources.displayMetrics.density
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        ActivityScenario.launch<MainActivity>(launchIntent).use { scenario ->
            logSafeScreen("after_launch")
            completeInitialPairing()
            logSafeScreen("after_pairing_home")

            var isDarkTheme = false
            scenario.onActivity { activity ->
                val systemDark =
                    (activity.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
                isDarkTheme = when (activity.devicePrefs.state.value.displayMode) {
                    DisplayMode.SYSTEM -> systemDark
                    DisplayMode.LIGHT -> false
                    DisplayMode.DARK -> true
                }
            }
            val expectedRingArgb = (if (isDarkTheme) AgentFlowDarkColors.ring else AgentFlowLightColors.ring).toArgb()

            waitForComposer(timeoutMs = 20_000L)
            val composerCard = composeRule.onNodeWithTag("unified-composer-card")
            composerCard.assertIsDisplayed()
            val composer = composeRule.onNode(hasSetTextAction())
            composer.assertIsDisplayed()
            composer.assertIsNotFocused()
            val unfocusedCardBounds = composerCard.fetchSemanticsNode().boundsInRoot
            val beforeBitmap = composeRule.onRoot().captureToImage().asAndroidBitmap()
            val beforeStrip = captureTopBorderStrip(beforeBitmap, unfocusedCardBounds, density)
            val unfocusedCoverage = measureTopBorderRingCoverage(
                pixels = beforeStrip.pixels,
                width = beforeStrip.width,
                height = beforeStrip.height,
                expectedRingArgb = expectedRingArgb,
            )
            assertTrue("Expected non-empty unfocused border pixel sample", unfocusedCoverage.totalColumns > 0)
            assertTrue(
                "Expected no focus ring color before focus (matched=${unfocusedCoverage.matchedColumns}/${unfocusedCoverage.totalColumns}, dark=$isDarkTheme)",
                unfocusedCoverage.ratio < 0.05f,
            )

            composer.performClick()
            composeRule.waitForIdle()
            composer.assertIsFocused()

            val focusedCardBounds = composerCard.fetchSemanticsNode().boundsInRoot
            val focusedBitmap = composeRule.onRoot().captureToImage().asAndroidBitmap()
            val focusedStrip = captureTopBorderStrip(focusedBitmap, focusedCardBounds, density)
            val focusedCoverage = measureTopBorderRingCoverage(
                pixels = focusedStrip.pixels,
                width = focusedStrip.width,
                height = focusedStrip.height,
                expectedRingArgb = expectedRingArgb,
            )
            assertTrue("Expected non-empty focused border pixel sample", focusedCoverage.totalColumns > 0)
            assertTrue(
                "Expected active theme tokens.ring border coverage >= 60% after focus (matched=${focusedCoverage.matchedColumns}/${focusedCoverage.totalColumns}, ratio=${focusedCoverage.ratio}, dark=$isDarkTheme)",
                focusedCoverage.ratio >= 0.60f,
            )

            val expectedText = "포커스 링 점검"
            composer.performTextInput(expectedText)
            composeRule.waitForIdle()
            composer.assertIsFocused()
            val observedText = composer.fetchSemanticsNode().config
                .getOrNull(SemanticsProperties.EditableText)
                ?.text
                .orEmpty()
            assertEquals(expectedText, observedText)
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
        waitForScrollableText("홈으로", timeoutMs = 15_000L)
        scrollToAndClick("홈으로")
        logSafeScreen("after_home_cta")
    }

    private fun waitForComposer(timeoutMs: Long) {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            val found = runCatching {
                composeRule.onAllNodes(hasSetTextAction()).fetchSemanticsNodes().isNotEmpty()
            }.getOrDefault(false)
            if (found) {
                return
            }
            Thread.sleep(250L)
        }
        throw AssertionError("Composer field not visible after pairing (labels=${safeVisibleLabels()})")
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

    private fun logSafeScreen(stage: String) {
        Log.i("Rep1E2e", "stage=$stage labels=${safeVisibleLabels()}")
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

    private data class BorderStripSample(
        val pixels: IntArray,
        val width: Int,
        val height: Int,
    )

    private fun captureTopBorderStrip(
        bitmap: Bitmap,
        cardBounds: androidx.compose.ui.geometry.Rect,
        density: Float,
    ): BorderStripSample {
        val insetX = max(12, (28f * density).roundToInt())
        val bandAbovePx = max(2, (1f * density).roundToInt())
        val bandBelowPx = max(6, (4f * density).roundToInt())
        val left = max(0, cardBounds.left.roundToInt() + insetX)
        val right = min(bitmap.width - 1, cardBounds.right.roundToInt() - insetX)
        val cardTop = cardBounds.top.roundToInt()
        val yStart = max(0, cardTop - bandAbovePx)
        val yEnd = min(bitmap.height, cardTop + bandBelowPx)
        if (left >= right || yStart >= yEnd) {
            return BorderStripSample(IntArray(0), 0, 0)
        }
        val width = right - left
        val height = yEnd - yStart
        val pixels = IntArray(width * height)
        bitmap.getPixels(pixels, 0, width, left, yStart, width, height)
        return BorderStripSample(pixels = pixels, width = width, height = height)
    }

    companion object {
        private val SENSITIVE_CODE_REGEX = Regex("[0-9A-Fa-f]{4,}|[0-9A-Fa-f]{3}\\s*[-—–]\\s*[0-9A-Fa-f]{3}")
    }
}
