package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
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
                if (hasAnyNodeWithText("홈") && !hasAnyNodeWithText("코드가 같습니다") && !hasAnyNodeWithText("홈으로")) {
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

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
        }.getOrDefault(false)
}
