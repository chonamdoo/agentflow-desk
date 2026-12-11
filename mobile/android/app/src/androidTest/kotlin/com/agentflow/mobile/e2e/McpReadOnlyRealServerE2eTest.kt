package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Rule
import org.junit.Test

class McpReadOnlyRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun botThreadMcpSectionIsReadOnlyAgainstRealServer() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) {
            "Missing instrumentation argument 'afdesk_pair_uri'; run via cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools -- mobile-real-server-ui-e2e --platform android"
        }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        ActivityScenario.launch<MainActivity>(launchIntent).use {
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
                if (hasAnyNodeWithText("봇") && !hasAnyNodeWithText("코드가 같습니다") && !hasAnyNodeWithText("홈으로")) {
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

            waitForText("봇", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText("봇").onFirst().performClick()
            composeRule.waitForIdle()

            waitForText("MCP Verify Bot", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText("MCP Verify Bot").onFirst().performClick()
            composeRule.waitForIdle()

            val scrollMatcher = hasScrollAction()
            val noticeText = "MCP 연결은 데스크톱에서 바꿀 수 있습니다."
            composeRule.waitUntil(timeoutMillis = 20_000L) {
                composeRule.onAllNodes(scrollMatcher).fetchSemanticsNodes().isNotEmpty()
            }

            composeRule.onAllNodes(scrollMatcher).onFirst().performScrollToNode(hasText("연결된 MCP 도구"))
            composeRule.onAllNodes(scrollMatcher).onFirst().performScrollToNode(hasText(noticeText))
            composeRule.waitForIdle()

            val switchRoleMatcher = SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Switch)
            composeRule.onAllNodes(switchRoleMatcher).assertCountEquals(0)

            val threadToggleableMatcher =
                SemanticsMatcher.keyIsDefined(SemanticsProperties.ToggleableState) and hasAnyAncestor(scrollMatcher)
            composeRule.onAllNodes(threadToggleableMatcher).assertCountEquals(0)

            val attachedRow = hasTestTag("mcp-row-mcp-attached")
            val unattachedRow = hasTestTag("mcp-row-mcp-unattached")

            composeRule.onAllNodesWithText("연결된 MCP 도구").onFirst().assertIsDisplayed()
            composeRule.onNode(hasText("Attached MCP") and hasAnyAncestor(attachedRow), useUnmergedTree = true).assertIsDisplayed()
            composeRule.onNode(hasText("stdio · 미점검") and hasAnyAncestor(attachedRow), useUnmergedTree = true).assertIsDisplayed()
            composeRule.onNode(hasText("연결됨") and hasAnyAncestor(attachedRow), useUnmergedTree = true).assertIsDisplayed()
            composeRule.onAllNodes(hasText("연결 안 됨") and hasAnyAncestor(attachedRow), useUnmergedTree = true).assertCountEquals(0)
            composeRule.onNode(hasText("Unattached MCP") and hasAnyAncestor(unattachedRow), useUnmergedTree = true).assertIsDisplayed()
            composeRule.onNode(hasText("stdio · 비활성") and hasAnyAncestor(unattachedRow), useUnmergedTree = true).assertIsDisplayed()
            composeRule.onNode(hasText("연결 안 됨") and hasAnyAncestor(unattachedRow), useUnmergedTree = true).assertIsDisplayed()
            composeRule.onAllNodes(hasText("연결됨") and hasAnyAncestor(unattachedRow), useUnmergedTree = true).assertCountEquals(0)
            composeRule.onNodeWithText(noticeText).assertIsDisplayed()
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
