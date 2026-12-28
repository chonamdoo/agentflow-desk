package com.agentflow.mobile

import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActiveTodoPlan
import com.agentflow.mobile.core.model.AutomaticReturn
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CompletionCheck
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ReportedTodoEntry
import com.agentflow.mobile.core.model.ReportedTodoList
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.ui.components.ChatFocus
import com.agentflow.mobile.ui.components.ChatScreenList
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.searchHitFocus
import com.agentflow.mobile.ui.screens.searchHitMissing
import com.agentflow.mobile.ui.screens.sessionTranscriptRows
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h640dp-xhdpi")
class SearchHitFocusScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private val notice = "찾은 메시지를 보여 드릴 수 없어요"

    private fun conversation(count: Int = 40) = ProjectSessionUiState(
        sessionId = "s1",
        messages = (0 until count).map {
            ProjectSessionMessage("m$it", if (it % 2 == 0) BotChatRole.USER else BotChatRole.ASSISTANT, "알림 $it 끝")
        }.toImmutableList(),
    )

    private var shown by mutableStateOf(conversation())

    @Composable
    private fun Screen(itemId: String?) {
        AgentFlowTheme(darkTheme = false) {
            ProjectSessionScreen(
                state = shown,
                scope = MobileScope.MOBILE_READONLY.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                onEditInput = {},
                onSendMessage = {},
                onLoadModels = { Result.success(emptyList()) },
                onSelectModel = {},
                onRetry = {},
                onBack = {},
                focusItemId = itemId,
            )
        }
    }

    private fun show(itemId: String?) {
        compose.setContent { Screen(itemId) }
        compose.waitForIdle()
    }

    private fun showRestorable(itemId: String?): StateRestorationTester {
        val restorer = StateRestorationTester(compose)
        restorer.setContent { Screen(itemId) }
        compose.waitForIdle()
        return restorer
    }

    @Test
    fun anOldHitIsOnScreen() {
        show("m2")
        compose.onNodeWithText("알림 2 끝").assertIsDisplayed()
        compose.onNodeWithText("알림 39 끝").assertDoesNotExist()
        compose.onNodeWithText(notice).assertDoesNotExist()
    }

    @Test
    fun aHitThatArrivesAfterTheScreenIsStillShown() {
        shown = ProjectSessionUiState(sessionId = "s1", isLoading = true)
        show("m2")
        compose.onNodeWithText(notice).assertDoesNotExist()
        compose.runOnIdle { shown = conversation() }
        compose.waitForIdle()
        compose.onNodeWithText("알림 2 끝").assertIsDisplayed()
    }

    @Test
    fun withoutAHitTheLatestMessageShows() {
        show(null)
        compose.onNodeWithText("알림 39 끝").assertIsDisplayed()
        compose.onNodeWithText("알림 2 끝").assertDoesNotExist()
    }

    @Test
    fun aMissingHitSaysWhyAndKeepsTheConversation() {
        show("gone")
        compose.onNodeWithText(notice).assertIsDisplayed()
        compose.onNodeWithText("알림 39 끝").assertExists()
    }

    @Test
    fun theRestoredScreenStaysOnTheHit() {
        val restorer = showRestorable("m2")
        compose.onNodeWithText("알림 2 끝").assertIsDisplayed()
        restorer.emulateSavedInstanceStateRestore()
        compose.waitForIdle()
        compose.onNodeWithText("알림 2 끝").assertIsDisplayed()
        compose.onNodeWithText("알림 39 끝").assertDoesNotExist()
    }

    @Test
    fun aRestoredScreenThatWentBackToTheEndKeepsFollowing() {
        val restorer = showRestorable("m2")
        compose.onNodeWithTag("nara-scroll-to-bottom-btn").performClick()
        compose.waitForIdle()
        restorer.emulateSavedInstanceStateRestore()
        compose.waitForIdle()
        compose.runOnIdle { shown = conversation(41) }
        compose.waitForIdle()
        compose.onNodeWithText("알림 40 끝").assertIsDisplayed()
    }

    @Test
    fun anOldListIsNotEnoughToCallTheHitMissing() {
        shown = conversation().copy(awaitingRefresh = true)
        show("gone")
        compose.onNodeWithText(notice).assertDoesNotExist()
        compose.runOnIdle { shown = conversation() }
        compose.waitForIdle()
        compose.onNodeWithText(notice).assertIsDisplayed()
    }

    @Test
    fun aProviderSeenForTheFirstTimeShowsItsHit() {
        shown = conversation().copy(
            session = ProjectSessionSummary("s1", "p1", "처음 보는 실행기", "idle", provider = "zz-local-llm"),
        )
        show("m2")
        compose.onNodeWithText("알림 2 끝").assertIsDisplayed()
        compose.onNodeWithText(notice).assertDoesNotExist()
    }

    @Test
    fun aWindowedConversationSaysWhatWasLeftOut() {
        shown = conversation(4).copy(hasEarlierTurns = true, resumesAtMessageId = "m3")
        show("m2")
        compose.onNodeWithText("중간 대화는 생략했어요").assertIsDisplayed()
        val left = "찾은 메시지와 최근 대화만 불러왔어요."
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(left))
        compose.onNodeWithText(left).assertIsDisplayed()
    }

    @Test
    fun aWholeConversationHasNoLeftOutLines() {
        shown = conversation(4)
        show("m2")
        compose.onNodeWithText("찾은 메시지와 최근 대화만 불러왔어요.").assertDoesNotExist()
        compose.onNodeWithText("중간 대화는 생략했어요").assertDoesNotExist()
    }

    @Test
    fun aListThatFillsLateStillGoesToTheHit() {
        var rows by mutableStateOf(0)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ChatScreenList(conversationKey = "s1", hasMessages = rows > 0, focus = ChatFocus("m30", 10)) {
                    items(rows) { Text("늦게 온 $it 끝") }
                }
            }
        }
        compose.waitForIdle()
        compose.runOnIdle { rows = 40 }
        compose.waitForIdle()
        compose.onNodeWithText("늦게 온 30 끝").assertIsDisplayed()
    }

    @Test
    fun theFocusCountsWhatSitsBelowTheHit() {
        val todo = ReportedTodoList("todo-1", persistentListOf(ReportedTodoEntry("할 일", ReportedTodoStatus.PENDING)))
        val emptyTodo = ReportedTodoList("todo-2", persistentListOf())
        val activePlan = ActiveTodoPlan(
            planId = "plan-1",
            rootThreadId = "t-root",
            generation = 1L,
            planRevision = 1L,
            active = true,
            source = "tool",
            turnId = "turn-1",
            lastSeq = 1L,
        )
        assertEquals(ChatFocus("m2", 38), searchHitFocus(conversation(), "m2", indicatorShown = false))
        assertEquals(ChatFocus("m2", 39), searchHitFocus(conversation(), "m2", indicatorShown = true))
        assertEquals(ChatFocus("m2", 39), searchHitFocus(conversation().copy(reportedTodo = todo), "m2", indicatorShown = false))
        assertEquals(ChatFocus("m2", 39), searchHitFocus(conversation().copy(activeTodoPlan = activePlan), "m2", indicatorShown = false))
        assertEquals(ChatFocus("m2", 38), searchHitFocus(conversation().copy(reportedTodo = emptyTodo), "m2", indicatorShown = false))
        assertEquals(
            ChatFocus("m2", 41),
            searchHitFocus(conversation().copy(reportedTodo = todo), "m2", indicatorShown = true, approvalsAtEndShown = true),
        )
        assertNull(searchHitFocus(conversation(), "gone", indicatorShown = false))
        assertNull(searchHitFocus(conversation(), null, indicatorShown = false))
        assertEquals(false, searchHitMissing(conversation().copy(errorMessage = "거절"), "gone"))
    }

    @Test
    fun mixedTranscriptWithCompletionChecksCountsAllRowsBelowTheHit() {
        val checks = persistentListOf(
            CompletionCheck(id = "cc-1", state = "reported", status = "passed", afterMessageId = "m2"),
            CompletionCheck(id = "cc-2", state = "reported", status = "failed", afterMessageId = "m10"),
        )
        val returns = persistentListOf(
            AutomaticReturn(id = "ar-1", number = 1, afterMessageId = "m5"),
        )
        val mixed = conversation().copy(
            completionChecks = checks,
            automaticReturns = returns,
        )
        val transcript = sessionTranscriptRows(mixed.messages, checks, returns)
        assertEquals(
            ChatFocus("m2", 41),
            searchHitFocus(mixed, "m2", indicatorShown = false, transcript = transcript),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = mixed,
                    scope = MobileScope.MOBILE_READONLY.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    focusItemId = "m2",
                    showsCompletionChecks = true,
                )
            }
        }
        compose.waitForIdle()
        compose.onNodeWithText("알림 2 끝").assertIsDisplayed()
        compose.onNodeWithText("알림 39 끝").assertDoesNotExist()
    }
}
