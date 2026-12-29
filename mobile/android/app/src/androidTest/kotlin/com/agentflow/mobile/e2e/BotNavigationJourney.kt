package com.agentflow.mobile.e2e

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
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

internal val DEFAULT_BOTTOM_TABS: List<String> = listOf("대화", "확인", "프로젝트")

internal fun bottomTabMatcher(label: String): SemanticsMatcher =
    isSelectable() and SemanticsMatcher("bottomTab($label)") { node ->
        val descriptions = node.config.getOrNull(SemanticsProperties.ContentDescription).orEmpty()
        descriptions.any { it == label || it.startsWith("$label,") }
    }

internal fun ComposeTestRule.hasBottomTab(label: String): Boolean =
    onAllNodes(bottomTabMatcher(label)).fetchSemanticsNodes().isNotEmpty()

internal fun ComposeTestRule.hasAllBottomTabs(
    labels: List<String> = DEFAULT_BOTTOM_TABS,
): Boolean = labels.all { hasBottomTab(it) }

internal fun ComposeTestRule.waitForBottomTab(
    label: String,
    timeoutMs: Long = 15_000L,
): SemanticsNodeInteraction {
    waitUntil(timeoutMillis = timeoutMs) { hasBottomTab(label) }
    return onNode(bottomTabMatcher(label))
}

internal fun ComposeTestRule.clickBottomTab(
    label: String,
    timeoutMs: Long = 15_000L,
) {
    waitForBottomTab(label, timeoutMs).assertIsDisplayed().performClick()
    waitForIdle()
}

internal fun ComposeTestRule.openBotsFromDrawer() {
    clickBottomTab("대화", timeoutMs = 20_000L)
    waitUntil(timeoutMillis = 10_000L) { onAllNodesWithTag("home-drawer-button").fetchSemanticsNodes().isNotEmpty() }
    onNodeWithTag("home-drawer-button").assertIsDisplayed().performClick()
    waitUntil(timeoutMillis = 10_000L) { onAllNodesWithTag("home-drawer-heading").fetchSemanticsNodes().isNotEmpty() }
    openDrawerBots()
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
