package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Rule
import org.junit.Test

class ComposerFocusRingRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun composerFocusesAndAcceptsInputAgainstRealServer() {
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
            composeRule.onNode(hasSetTextAction()).assertIsDisplayed().performClick()
            composeRule.onNode(hasSetTextAction()).performTextInput("포커스 링 점검")
            composeRule.waitForIdle()
        }
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
        }.getOrDefault(false)
}
