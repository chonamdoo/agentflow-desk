package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Rule
import org.junit.Test

class NaraUsageSheetRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun drawerOpensUsageSheetAndSwitchesTabsAgainstRealServer() {
        val pairUri = InstrumentationRegistry.getArguments().getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        composeRule.withRealServerMainActivity(launchIntent) {
            completeInitialPairing()

            waitForContentDescription("빠른 메뉴 열기", timeoutMs = 20_000L)
            composeRule.onNodeWithContentDescription("빠른 메뉴 열기").performClick()

            waitForTag("drawer-usage-row", timeoutMs = 10_000L)
            composeRule.onNodeWithTag("drawer-usage-row").assertIsDisplayed().performClick()

            waitForTag("nara-usage-screen", timeoutMs = 10_000L)
            composeRule.onNodeWithTag("nara-usage-screen").assertIsDisplayed()
            composeRule.waitUntil(timeoutMillis = 5_000L) {
                composeRule.onAllNodesWithTag("agentflow-tab-capsule").fetchSemanticsNodes().isEmpty()
            }
            composeRule.onNodeWithTag("nara-part-head").assertIsDisplayed()
            composeRule.onAllNodesWithText("사용량").assertCountEquals(1)

            composeRule.onNodeWithTag("nara-usage-filter-toggle").assertIsDisplayed().performClick()
            waitForTag("nara-usage-filters", timeoutMs = 5_000L)
            composeRule.onNodeWithTag("nara-usage-filters").assertIsDisplayed()

            composeRule.onNodeWithTag("nara-usage-filter-toggle").assertIsDisplayed().performClick()
            composeRule.waitUntil(timeoutMillis = 5_000L) {
                composeRule.onAllNodesWithTag("nara-usage-filters").fetchSemanticsNodes().isEmpty()
            }

            composeRule.onNodeWithTag("nara-usage-tab-한도").assertIsDisplayed().assertIsSelected()
            composeRule.onNodeWithTag("nara-usage-tab-비용").assertIsDisplayed().assertIsNotSelected()
            composeRule.onNodeWithTag("nara-usage-tab-토큰").assertIsDisplayed().assertIsNotSelected()

            composeRule.onNodeWithTag("nara-usage-tab-비용").performClick()
            composeRule.onNodeWithTag("nara-usage-tab-비용").assertIsSelected()
            composeRule.onNodeWithTag("nara-usage-tab-한도").assertIsNotSelected()
            composeRule.onNodeWithTag("nara-usage-tab-토큰").assertIsNotSelected()

            composeRule.onNodeWithTag("nara-usage-tab-토큰").performClick()
            composeRule.onNodeWithTag("nara-usage-tab-토큰").assertIsSelected()
            composeRule.onNodeWithTag("nara-usage-tab-한도").assertIsNotSelected()
            composeRule.onNodeWithTag("nara-usage-tab-비용").assertIsNotSelected()

            composeRule.onNodeWithTag("nara-usage-tab-한도").performClick()
            composeRule.onNodeWithTag("nara-usage-tab-한도").assertIsSelected()
            composeRule.onNodeWithTag("nara-usage-tab-비용").assertIsNotSelected()
            composeRule.onNodeWithTag("nara-usage-tab-토큰").assertIsNotSelected()

            composeRule.onNodeWithContentDescription("뒤로").assertIsDisplayed().performClick()
            composeRule.waitUntil(timeoutMillis = 5_000L) {
                composeRule.onAllNodesWithTag("nara-usage-screen").fetchSemanticsNodes().isEmpty()
            }
            waitForContentDescription("빠른 메뉴 열기", timeoutMs = 10_000L)
            composeRule.onNodeWithContentDescription("빠른 메뉴 열기").assertIsDisplayed()
        }
    }

    private fun completeInitialPairing() {
        waitForText("호스트 확인", timeoutMs = 20_000L)
        composeRule.onAllNodesWithText("1 / 4").onFirst().assertIsDisplayed()
        val step1Button = if (waitForAnyScrollableText(listOf("코드가 같습니다", "주소가 같습니다"), timeoutMs = 10_000L) == "코드가 같습니다") {
            "코드가 같습니다"
        } else {
            "주소가 같습니다"
        }
        scrollToAndClick(step1Button)

        waitForText("QR 읽기", timeoutMs = 15_000L)
        waitForAnyScrollableText(listOf("호스트 확인하고 연결"), timeoutMs = 15_000L)
        scrollToAndClick("호스트 확인하고 연결")

        waitForText("이 기기의 권한", timeoutMs = 15_000L)
        waitForAnyScrollableText(listOf("이 권한으로 연결"), timeoutMs = 15_000L)
        scrollToAndClick("이 권한으로 연결")

        composeRule.waitUntil(timeoutMillis = 25_000L) {
            hasAnyNodeWithText("권한 등록") || hasAnyNodeWithText("연결하지 못했습니다") || hasAnyNodeWithText("연결됨")
        }
        if (hasAnyNodeWithText("연결하지 못했습니다")) {
            throw AssertionError("Pairing failed against real server during registration step")
        }
        if (hasAnyNodeWithText("권한 등록")) {
            val doneBtn = waitForAnyScrollableText(listOf("완료", "생체 인증 없이 완료"), timeoutMs = 15_000L)
            scrollToAndClick(doneBtn)
        }

        waitForText("연결됨", timeoutMs = 15_000L)
        waitForAnyScrollableText(listOf("대화로"), timeoutMs = 15_000L)
        scrollToAndClick("대화로")
    }

    private fun waitForTag(tag: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()
        }
    }

    private fun waitForContentDescription(desc: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            composeRule.onAllNodesWithContentDescription(desc).fetchSemanticsNodes().isNotEmpty()
        }
    }

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            hasAnyNodeWithText(text)
        }
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        composeRule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()

    private fun waitForAnyScrollableText(labels: List<String>, timeoutMs: Long): String {
        var matched: String? = null
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            matched = labels.firstOrNull { hasAnyNodeWithText(it) }
            matched != null
        }
        return checkNotNull(matched)
    }

    private fun scrollToAndClick(text: String) {
        val scrollable = composeRule.onAllNodes(hasScrollAction()).fetchSemanticsNodes()
        if (scrollable.isNotEmpty()) {
            runCatching {
                composeRule.onNode(hasScrollAction()).performScrollToNode(hasText(text, substring = true))
            }
        }
        composeRule.onAllNodesWithText(text, substring = true).onFirst().performClick()
    }
}
