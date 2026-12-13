package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Rule
import org.junit.Test

class RoomWorkspaceFooterRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun realServerGroupRoomHidesInternalRoomIdAndEmojiInFooter() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) {
            "Missing instrumentation argument 'afdesk_pair_uri'; run against live af-desk-server with seeded room"
        }
        val roomName = args.getString("afdesk_room_name")?.trim().orEmpty().ifBlank { "릴리즈 점검 방" }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        ActivityScenario.launch<MainActivity>(launchIntent).use {
            val pairingLabels = listOf(
                "코드가 같습니다",
                "주소가 같습니다",
                "호스트 확인하고 연결",
                "이 권한으로 연결",
                "생체 인증 없이 완료",
                "완료",
                "홈으로",
                "닫기",
            )

            val deadlineMs = System.currentTimeMillis() + 45_000L
            while (System.currentTimeMillis() < deadlineMs) {
                if (hasAnyNodeWithText("봇") && hasAnyNodeWithText("확인") && hasAnyNodeWithText("홈")) {
                    break
                }
                var clicked = false
                for (label in pairingLabels) {
                    if (hasAnyNodeWithText(label)) {
                        Log.i("RoomFooterE2E", "PAIRING_CLICK label=$label")
                        val node = composeRule.onAllNodesWithText(label).onFirst()
                        runCatching { node.performScrollTo() }
                        node.performClick()
                        composeRule.waitForIdle()
                        clicked = true
                        break
                    }
                }
                if (!clicked) {
                    val scrollables = composeRule.onAllNodes(hasScrollAction()).fetchSemanticsNodes()
                    if (scrollables.isNotEmpty()) {
                        for (scrollTarget in listOf("완료", "홈으로", "닫기", "코드가 같습니다", "호스트 확인하고 연결", "이 권한으로 연결")) {
                            val scrolled = runCatching {
                                composeRule.onAllNodes(hasScrollAction()).onFirst().performScrollToNode(hasText(scrollTarget))
                                composeRule.waitForIdle()
                                true
                            }.getOrDefault(false)
                            if (scrolled && hasAnyNodeWithText(scrollTarget)) {
                                Log.i("RoomFooterE2E", "PAIRING_SCROLL_CLICK label=$scrollTarget")
                                composeRule.onAllNodesWithText(scrollTarget).onFirst().performClick()
                                composeRule.waitForIdle()
                                clicked = true
                                break
                            }
                        }
                    }
                    if (!clicked) {
                        Thread.sleep(300L)
                    }
                }
            }

            waitForText("봇", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText("봇").onFirst().performClick()
            composeRule.waitForIdle()

            val scrollMatcher = hasScrollAction()
            composeRule.waitUntil(timeoutMillis = 20_000L) {
                hasAnyNodeWithText(roomName) || composeRule.onAllNodes(scrollMatcher).fetchSemanticsNodes().isNotEmpty()
            }
            if (!hasAnyNodeWithText(roomName)) {
                composeRule.onAllNodes(scrollMatcher).onFirst().performScrollToNode(hasText(roomName))
                composeRule.waitForIdle()
            }

            waitForText(roomName, timeoutMs = 15_000L)
            composeRule.onAllNodesWithText(roomName).onFirst().performClick()
            composeRule.waitForIdle()

            waitForText("답장: 자동", timeoutMs = 20_000L)
            composeRule.onAllNodesWithText(roomName).onFirst().assertIsDisplayed()
            composeRule.onAllNodesWithText("답장: 자동").onFirst().assertIsDisplayed()
            composeRule.onAllNodesWithText("room_", substring = true, useUnmergedTree = true).assertCountEquals(0)
            composeRule.onAllNodesWithText("📁", substring = true, useUnmergedTree = true).assertCountEquals(0)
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
