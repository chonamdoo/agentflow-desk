package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.ui.components.ChatFocus
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.searchHitFocus
import com.agentflow.mobile.ui.screens.searchHitMissing
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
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

    private fun show(itemId: String?) {
        compose.setContent {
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
        compose.waitForIdle()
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
    fun theFocusCountsWhatSitsBelowTheHit() {
        assertEquals(ChatFocus("m2", 38), searchHitFocus(conversation(), "m2", indicatorShown = false))
        assertEquals(ChatFocus("m2", 39), searchHitFocus(conversation(), "m2", indicatorShown = true))
        assertNull(searchHitFocus(conversation(), "gone", indicatorShown = false))
        assertNull(searchHitFocus(conversation(), null, indicatorShown = false))
        assertEquals(false, searchHitMissing(conversation().copy(errorMessage = "거절"), "gone"))
    }
}
