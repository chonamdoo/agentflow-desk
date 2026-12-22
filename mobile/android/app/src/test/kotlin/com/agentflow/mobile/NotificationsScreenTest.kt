package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.NotificationEntryRoute
import com.agentflow.mobile.core.model.NotificationEntryRouteResolver
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.ui.screens.NotificationsScreen
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class NotificationsScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    private fun entry(id: String, title: String, sessionId: String?) = NotificationEntry(
        id = id,
        title = title,
        kindTag = "작업",
        createdAtEpochMs = 10L,
        isOpen = true,
        isError = false,
        cardState = CardState.NEEDS_YOU,
        sessionId = sessionId,
    )

    @Test
    fun onlyEntriesWithADestinationLookAndActPressable() {
        val longTitle = "갈 곳이 없는 긴 알림 제목입니다 ".repeat(8).trim()
        val snapshot = DeskSnapshot(
            serverVersion = "0.7.10",
            generatedAt = "2026-12-22T00:00:00Z",
            estop = EstopState(active = false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
        )
        var dark by mutableStateOf(true)
        val opened = mutableListOf<NotificationEntryRoute>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = dark) {
                NotificationsScreen(
                    entries = listOf(entry("n1", "세션 알림", "s1"), entry("n2", longTitle, null)),
                    connected = true,
                    filter = NotificationFilter.ALL,
                    lastReadEpochMs = 0L,
                    nowMs = 20L,
                    onSelectFilter = {},
                    onMarkAllRead = {},
                    routeFor = { NotificationEntryRouteResolver.resolve(it, snapshot) },
                    onOpenRoute = { opened += it },
                    onBack = {},
                )
            }
        }
        listOf(true, false).forEach { isDark ->
            dark = isDark
            composeRule.waitForIdle()
            composeRule.onNodeWithText(longTitle).assertIsDisplayed()
        }
        composeRule.onNodeWithText("세션 알림").assertHasClickAction()
        composeRule.onNodeWithText(longTitle).assertHasNoClickAction()
        composeRule.onNode(hasClickAction() and hasAnyDescendant(hasText(longTitle)), useUnmergedTree = true).assertDoesNotExist()
        composeRule.onNodeWithText(longTitle).performClick()
        composeRule.onNodeWithText("세션 알림").performClick()
        assertEquals(listOf<NotificationEntryRoute>(NotificationEntryRoute.ProjectSession("s1", "")), opened)
    }
}
