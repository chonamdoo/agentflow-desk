package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Rule
import org.junit.Test

class DeepLinkRecreationRealServerE2eTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun consumedPairingDeepLinkDoesNotReopenPairingAfterActivityRecreationAgainstRealServer() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) {
            "Missing instrumentation argument 'afdesk_pair_uri'; run via cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools -- mobile-real-server-ui-e2e --platform android"
        }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        ActivityScenario.launch<MainActivity>(launchIntent).use { scenario ->
            val pairingLabels = listOf(
                "코드가 같습니다",
                "호스트 확인하고 연결",
                "이 권한으로 연결",
                "생체 인증 없이 완료",
                "완료",
                "홈으로",
            )

            val deadlineMs = System.currentTimeMillis() + 45_000L
            while (System.currentTimeMillis() < deadlineMs) {
                if (hasAnyNodeWithText("확인") && !hasAnyNodeWithText("코드가 같습니다") && !hasAnyNodeWithText("홈으로")) {
                    break
                }
                var clicked = false
                for (label in pairingLabels) {
                    if (hasAnyNodeWithText(label)) {
                        composeRule.onAllNodesWithText(label).onFirst().performClick()
                        composeRule.waitForIdle()
                        clicked = true
                        break
                    }
                }
                if (!clicked) {
                    Thread.sleep(300L)
                }
            }

            waitForText("확인", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText("확인").onFirst().performClick()
            composeRule.waitForIdle()

            scenario.recreate()
            composeRule.waitForIdle()

            composeRule.onAllNodesWithText("호스트 확인").assertCountEquals(0)
            composeRule.onAllNodesWithText("코드가 같습니다").assertCountEquals(0)
            composeRule.onAllNodesWithText("1 / 4").assertCountEquals(0)
            waitForText("확인", timeoutMs = 15_000L)
            composeRule.onAllNodesWithText("확인").onFirst().assertIsDisplayed()
        }
    }

    private fun hasAnyNodeWithText(text: String): Boolean {
        return composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()
    }

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            hasAnyNodeWithText(text)
        }
    }
}
