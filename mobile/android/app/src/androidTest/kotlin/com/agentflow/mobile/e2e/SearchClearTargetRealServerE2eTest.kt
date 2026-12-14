package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Rule
import org.junit.Test

class SearchClearTargetRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun searchClearButtonEnforces48dpTouchTargetAgainstRealServer() {
        val pairUri = InstrumentationRegistry.getArguments().getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        ActivityScenario.launch<MainActivity>(launchIntent).use {
            logSafeScreen("after_launch")
            completeInitialPairing()
            logSafeScreen("after_pairing_home")

            waitForTag("home-project-target-picker", timeoutMs = 20_000L)
            composeRule.onNodeWithTag("home-project-target-picker").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("project-target-query").assertIsDisplayed().performTextInput("atlas")
            composeRule.waitForIdle()
            composeRule.onNodeWithContentDescription("검색어 지우기")
                .assertIsDisplayed()
                .assertWidthIsAtLeast(48.dp)
                .assertHeightIsAtLeast(48.dp)
                .performClick()
            composeRule.waitForIdle()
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

    private fun waitForTag(tag: String, timeoutMs: Long) {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            val found = runCatching {
                composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()
            }.getOrDefault(false)
            if (found) {
                return
            }
            Thread.sleep(250L)
        }
        throw AssertionError("Timed out waiting for tag='$tag' (labels=${safeVisibleLabels()})")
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
        Log.i("RepE2e", "branch=3 stage=$stage labels=${safeVisibleLabels()}")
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
