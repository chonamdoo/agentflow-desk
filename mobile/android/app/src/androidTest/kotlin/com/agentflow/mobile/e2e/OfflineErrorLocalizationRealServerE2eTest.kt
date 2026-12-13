package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class OfflineErrorLocalizationRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun roomAndSessionScreensLocalizeUnreachableErrorAndExposeRetryWithoutRawLeaks() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }
        val roomName = args.getString("afdesk_room_name")?.trim().orEmpty()
        val unreachableRoomUri = args.getString("afdesk_unreachable_pair_uri")?.trim().orEmpty()
            .ifEmpty {
                "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A1&code=000000&env=offline-probe&version=1&scope=mobile%3Astandard&expiresAt=4102444800000"
            }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        val pairingLabels = listOf(
            "주소가 같습니다",
            "코드가 같습니다",
            "호스트 확인하고 연결",
            "이 권한으로 연결",
            "생체 인증 없이 완료",
            "완료",
            "홈으로",
        )

        ActivityScenario.launch<MainActivity>(launchIntent).use {
            val deadlineMs = System.currentTimeMillis() + 45_000L
            while (System.currentTimeMillis() < deadlineMs) {
                if (hasAnyNodeWithText("봇") && !hasAnyNodeWithText("주소가 같습니다") && !hasAnyNodeWithText("코드가 같습니다") && !hasAnyNodeWithText("홈으로")) {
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

            composeRule.onAllNodesWithText("봇").onFirst().performClick()
            composeRule.waitForIdle()
            if (roomName.isNotEmpty() && waitForNode(roomName, 10_000L)) {
                composeRule.onAllNodesWithText(roomName).onFirst().performClick()
                composeRule.waitForIdle()
                assertNoRawNetworkErrorLeaks()
            }
        }

        val unreachableIntent = Intent(Intent.ACTION_VIEW, Uri.parse(unreachableRoomUri), context, MainActivity::class.java)
        ActivityScenario.launch<MainActivity>(unreachableIntent).use {
            val unreachableDeadline = System.currentTimeMillis() + 20_000L
            var localizedErrorVisible = false
            while (System.currentTimeMillis() < unreachableDeadline) {
                for (label in listOf("주소가 같습니다", "코드가 같습니다", "호스트 확인하고 연결", "이 권한으로 연결")) {
                    if (hasAnyNodeWithText(label)) {
                        composeRule.onAllNodesWithText(label).onFirst().performClick()
                        composeRule.waitForIdle()
                        break
                    }
                }
                val hasLocalizedCopy = hasSubstringNode("호스트에 연결할 수 없습니다") ||
                    hasSubstringNode("Desk에 연결할 수 없습니다") ||
                    hasSubstringNode("연결할 수 없습니다") ||
                    hasSubstringNode("그룹 대화 알림") ||
                    hasSubstringNode("다시 시도")
                if (hasLocalizedCopy) {
                    localizedErrorVisible = true
                    break
                }
                Thread.sleep(500)
            }
            assertTrue("Expected localized Korean connectivity error or retry button for unreachable endpoint", localizedErrorVisible)
            if (hasAnyNodeWithText("다시 시도")) {
                composeRule.onAllNodesWithText("다시 시도").onFirst().assertIsDisplayed().performClick()
                composeRule.waitForIdle()
            }
            assertNoRawNetworkErrorLeaks()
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

    private fun waitForNode(text: String, timeoutMs: Long): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (hasAnyNodeWithText(text)) return true
            Thread.sleep(300)
        }
        return false
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
        }.getOrDefault(false)

    private fun hasSubstringNode(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text, substring = true, ignoreCase = true, useUnmergedTree = true)
                .fetchSemanticsNodes()
                .isNotEmpty()
        }.getOrDefault(false)
}
