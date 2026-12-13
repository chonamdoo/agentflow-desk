package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import kotlin.math.abs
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

        ActivityScenario.launch<MainActivity>(launchIntent).use {
            val pairingLabels = listOf(
                "주소가 같습니다",
                "코드가 같습니다",
                "호스트 확인하고 연결",
                "이 권한으로 연결",
                "생체 인증 없이 완료",
                "완료",
                "홈으로",
            )
            val deadlineMs = System.currentTimeMillis() + 45_000L
            while (System.currentTimeMillis() < deadlineMs) {
                if (hasAnyNodeWithText("홈") && !hasAnyNodeWithText("주소가 같습니다") && !hasAnyNodeWithText("코드가 같습니다") && !hasAnyNodeWithText("홈으로")) {
                    break
                }
                for (label in pairingLabels) {
                    if (hasAnyNodeWithText(label)) {
                        composeRule.onAllNodesWithText(label).onFirst().performClick()
                        composeRule.waitForIdle()
                        break
                    }
                }
                Thread.sleep(500)
            }

            val composer = composeRule.onNode(hasSetTextAction())
            composer.assertIsDisplayed()
            composer.assertIsNotFocused()
            val unfocusedBounds = composer.fetchSemanticsNode().boundsInRoot
            val beforeBitmap = composeRule.onRoot().captureToImage().asAndroidBitmap()
            val beforeBorderStrip = sampleTopBorderStrip(beforeBitmap, unfocusedBounds, density)
            assertTrue("Expected non-empty unfocused border pixel sample", beforeBorderStrip.isNotEmpty())

            composer.performClick()
            composeRule.waitForIdle()
            composer.assertIsFocused()

            val focusedBounds = composer.fetchSemanticsNode().boundsInRoot
            val focusedBitmap = composeRule.onRoot().captureToImage().asAndroidBitmap()
            val focusedBorderStrip = sampleTopBorderStrip(focusedBitmap, focusedBounds, density)
            val sampleLen = min(beforeBorderStrip.size, focusedBorderStrip.size)
            assertTrue("Expected non-empty focused border pixel sample", sampleLen > 0)
            var changedBorderPixels = 0
            for (i in 0 until sampleLen) {
                val c1 = beforeBorderStrip[i]
                val c2 = focusedBorderStrip[i]
                val dr = abs(((c1 shr 16) and 0xff) - ((c2 shr 16) and 0xff))
                val dg = abs(((c1 shr 8) and 0xff) - ((c2 shr 8) and 0xff))
                val db = abs((c1 and 0xff) - (c2 and 0xff))
                if (dr + dg + db > 18) {
                    changedBorderPixels += 1
                }
            }
            assertTrue(
                "Expected visible composer focus ring border delta after focus (changed=$changedBorderPixels/$sampleLen)",
                changedBorderPixels > 0,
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

    private fun sampleTopBorderStrip(
        bitmap: Bitmap,
        fieldBounds: androidx.compose.ui.geometry.Rect,
        density: Float,
    ): IntArray {
        val topPadPx = (12f * density).roundToInt()
        val bandHalfPx = max(3, (3f * density).roundToInt())
        val insetX = max(12, (24f * density).roundToInt())
        val left = max(0, fieldBounds.left.roundToInt() + insetX)
        val right = min(bitmap.width - 1, fieldBounds.right.roundToInt() - insetX)
        val borderCenterY = fieldBounds.top.roundToInt() - topPadPx
        val yStart = max(0, borderCenterY - bandHalfPx)
        val yEnd = min(bitmap.height - 1, borderCenterY + bandHalfPx)
        if (left >= right || yStart >= yEnd) {
            return IntArray(0)
        }
        val width = right - left
        val height = yEnd - yStart
        val pixels = IntArray(width * height)
        bitmap.getPixels(pixels, 0, width, left, yStart, width, height)
        return pixels
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
        }.getOrDefault(false)
}
