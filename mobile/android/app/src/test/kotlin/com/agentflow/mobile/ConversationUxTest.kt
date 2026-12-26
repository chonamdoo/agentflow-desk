package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.ui.components.ChatScreenList
import com.agentflow.mobile.ui.components.ScrollToEndTracker
import com.agentflow.mobile.ui.components.hidesScrollToEnd
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h640dp-xhdpi")
class ConversationUxTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun thePillAppearsPast160AndLeavesWithin48OrOverADecision() {
        val tracker = ScrollToEndTracker(160f, 48f, 160f, 48f)
        tracker.setEnabled(true)
        tracker.viewportMoved(Rect(0f, 0f, 320f, 400f))
        tracker.scrolled(159f)
        assertFalse(tracker.isShown)
        tracker.scrolled(160f)
        assertTrue(tracker.isShown)
        tracker.scrolled(49f)
        assertTrue(tracker.isShown)
        tracker.scrolled(48f)
        assertFalse(tracker.isShown)
        tracker.scrolled(160f)
        tracker.decisionMoved("card", Rect(0f, 300f, 320f, 360f))
        assertFalse(tracker.isShown)
        tracker.decisionMoved("card", Rect(0f, 200f, 320f, 352f))
        assertTrue(tracker.isShown)
    }

    @Test
    fun tappingThePillReturnsToTheLastMessage() {
        compose.setContent {
            AgentFlowTheme {
                ChatScreenList(conversationKey = "s1", hasMessages = true) {
                    items((0 until 40).toList(), key = { it }) {
                        Box(
                            Modifier
                                .fillMaxWidth()
                                .height(80.dp)
                                .hidesScrollToEnd(it in 0..9)
                                .testTag("row-$it"),
                        )
                    }
                }
            }
        }
        compose.onNodeWithTag("row-39").assertIsDisplayed()
        compose.onNodeWithTag("scroll-to-end").assertDoesNotExist()
        val list = compose.onNode(hasScrollToIndexAction())
        list.performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, -2_000f) }
        compose.waitForIdle()
        val pill = compose.onNodeWithTag("scroll-to-end").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("$pill", pill.bottom - pill.top >= 48.dp && pill.right - pill.left >= 48.dp)
        list.performSemanticsAction(SemanticsActions.ScrollToIndex) { it(0) }
        compose.waitForIdle()
        compose.onNodeWithTag("scroll-to-end").assertDoesNotExist()
        list.performSemanticsAction(SemanticsActions.ScrollToIndex) { it(20) }
        compose.waitForIdle()
        compose.onNodeWithTag("scroll-to-end").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("row-39").assertIsDisplayed()
        compose.onNodeWithTag("scroll-to-end").assertDoesNotExist()
    }

    @Test
    fun losingTheConnectionKeepsTheDraftAndFocusButBlocksSending() {
        var state by mutableStateOf(
            ProjectSessionUiState(
                sessionId = "s1",
                session = ProjectSessionSummary(sessionId = "s1", projectId = "p1", title = "대화", status = "idle"),
            ),
        )
        var scope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
        var sent = 0
        var retried = 0
        compose.setContent {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = state,
                    scope = scope,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = { state = state.copy(inputText = it) },
                    onSendMessage = { sent += 1 },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = { retried += 1 },
                    onBack = {},
                )
            }
        }
        val input = compose.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("쓰던 글")
        compose.runOnIdle {
            scope = MobileScope.MOBILE_READONLY.wire
            state = state.copy(isConnectionLost = true)
        }
        input.assertIsDisplayed().assertIsFocused().assertTextContains("쓰던 글")
        compose.onNodeWithText(NaraReconnectionCopy.OFFLINE).assertIsDisplayed()
        compose.onNodeWithText("쓰던 글은 그대로 남아 있어요.").assertIsDisplayed()
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        assertEquals(1, retried)
        compose.runOnIdle { state = state.copy(isReconnecting = true) }
        compose.onNodeWithTag("conversation-connection-line").assertIsDisplayed()
        compose.runOnIdle {
            scope = MobileScope.MOBILE_STANDARD.wire
            state = state.copy(isReconnecting = false, isConnectionLost = false)
        }
        input.assertIsFocused().assertTextContains("쓰던 글")
        assertEquals(0, sent)
        compose.runOnIdle { scope = MobileScope.MOBILE_READONLY.wire }
        input.assertDoesNotExist()
    }
}
