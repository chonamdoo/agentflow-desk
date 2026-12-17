package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo

internal fun ComposeTestRule.openBotsFromDrawer() {
    val home = hasText("홈") and isSelectable()
    waitUntil(timeoutMillis = 20_000L) { onAllNodes(home).fetchSemanticsNodes().isNotEmpty() }
    onNode(home).assertIsDisplayed().performClick()
    waitUntil(timeoutMillis = 10_000L) { onAllNodesWithTag("home-drawer-button").fetchSemanticsNodes().isNotEmpty() }
    onNodeWithTag("home-drawer-button").assertIsDisplayed().performClick()
    waitUntil(timeoutMillis = 10_000L) { onAllNodesWithText("빠른 이동").fetchSemanticsNodes().isNotEmpty() }
    onNodeWithText("내 봇과 그룹").performScrollTo().assertIsDisplayed().performClick()
    waitForBotList()
}

internal fun ComposeTestRule.openBotsFromHeader() {
    onNodeWithContentDescription("내 봇과 그룹").assertIsDisplayed().performClick()
    waitForBotList()
}

private fun ComposeTestRule.waitForBotList() {
    waitUntil(timeoutMillis = 10_000L) { onAllNodesWithText("대화").fetchSemanticsNodes().isNotEmpty() }
    onNodeWithContentDescription("뒤로").assertIsDisplayed()
}

internal fun ComposeTestRule.closeBotList() {
    onNodeWithContentDescription("뒤로").assertIsDisplayed().performClick()
    waitForIdle()
}
