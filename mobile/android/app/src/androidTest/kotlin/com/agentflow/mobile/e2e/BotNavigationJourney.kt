package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo

internal fun ComposeTestRule.openBotsFromDrawer() {
    val home = hasText("대화") and isSelectable()
    waitUntil(timeoutMillis = 20_000L) { onAllNodes(home).fetchSemanticsNodes().isNotEmpty() }
    onNode(home).assertIsDisplayed().performClick()
    waitUntil(timeoutMillis = 10_000L) { onAllNodesWithTag("home-drawer-button").fetchSemanticsNodes().isNotEmpty() }
    onNodeWithTag("home-drawer-button").assertIsDisplayed().performClick()
    waitUntil(timeoutMillis = 10_000L) { onAllNodesWithTag("home-drawer-heading").fetchSemanticsNodes().isNotEmpty() }
    openDrawerBots()
}

internal fun ComposeTestRule.openNewChat(project: String) {
    waitUntil(timeoutMillis = 20_000L) { onAllNodesWithTag("home-drawer-button").fetchSemanticsNodes().isNotEmpty() }
    onNodeWithTag("home-drawer-button").assertIsDisplayed().performClick()
    waitUntil(timeoutMillis = 10_000L) { onAllNodesWithTag("home-drawer-heading").fetchSemanticsNodes().isNotEmpty() }
    val drawer = hasTestTag("mobile-menu-sheet")
    onNode(hasText("추가 작업") and hasAnyAncestor(drawer)).performScrollTo().performClick()
    waitForIdle()
    onNode(hasText("$project · 담당 PM") and hasAnyAncestor(drawer)).performScrollTo().performClick()
    waitUntil(timeoutMillis = 10_000L) { onAllNodesWithTag("home-idle-scroll").fetchSemanticsNodes().isNotEmpty() }
}

internal fun ComposeTestRule.openBotsFromProjectMenu() {
    onNodeWithTag("project-drawer-button").assertIsDisplayed().performClick()
    waitUntil(timeoutMillis = 10_000L) { onAllNodesWithTag("home-drawer-heading").fetchSemanticsNodes().isNotEmpty() }
    openDrawerBots()
}

private fun ComposeTestRule.openDrawerBots() {
    val drawer = hasTestTag("mobile-menu-sheet")
    onNode(hasText("내 봇과 그룹") and hasAnyAncestor(drawer)).performScrollTo().assertIsDisplayed().performClick()
    waitForBotList()
}

internal fun ComposeTestRule.openBotsFromHeader() {
    onNodeWithContentDescription("내 봇과 그룹").assertIsDisplayed().performClick()
    waitForBotList()
}

private fun ComposeTestRule.waitForBotList() {
    waitUntil(timeoutMillis = 10_000L) {
        onAllNodesWithText("대화").fetchSemanticsNodes().isNotEmpty() &&
            onAllNodesWithContentDescription("뒤로").fetchSemanticsNodes().size == 1
    }
    onNodeWithContentDescription("뒤로").assertIsDisplayed()
}

internal fun ComposeTestRule.closeBotList() {
    onNodeWithContentDescription("뒤로").assertIsDisplayed().performClick()
    waitForIdle()
}
