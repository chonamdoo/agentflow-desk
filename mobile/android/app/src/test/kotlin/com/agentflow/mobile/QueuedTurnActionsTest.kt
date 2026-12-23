package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MessageDelivery
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.QueuedTurnUi
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.QueuedTurnState
import kotlinx.collections.immutable.toImmutableList
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class QueuedTurnActionsTest {
    @get:Rule
    val compose = createComposeRule()

    private val messages = listOf(
        ProjectSessionMessage("sent", BotChatRole.USER, "보낸 말", queueId = "turn-t1"),
        ProjectSessionMessage("kept", BotChatRole.USER, "남은 말", delivery = MessageDelivery.HELD, queueId = "turn-t2"),
        ProjectSessionMessage("waiting", BotChatRole.USER, "줄 선 말", delivery = MessageDelivery.QUEUED, queueId = "turn-t3"),
        ProjectSessionMessage("dropped", BotChatRole.USER, "못 보낸 말", delivery = MessageDelivery.DROPPED, queueId = "turn-t4"),
    )
    private val calls = mutableListOf<String>()
    private var queued by mutableStateOf(QueuedTurnState())
    private var status by mutableStateOf("idle")

    private fun show(scope: MobileScope = MobileScope.MOBILE_STANDARD) = compose.setContent {
        AgentFlowTheme {
            Box(Modifier.width(360.dp).height(1400.dp)) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s1",
                        session = ProjectSessionSummary(
                            sessionId = "s1",
                            projectId = "p",
                            title = "대화",
                            status = status,
                            provider = "a-provider-from-later",
                        ),
                        messages = messages.toImmutableList(),
                    ),
                    scope = scope.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onChoiceSelected = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    queuedTurns = QueuedTurnUi(queued, { calls += "send $it" }, { calls += "delete $it" }),
                )
            }
        }
    }

    @Test
    fun onlyWaitingMessagesOfferSendAndDelete() {
        show()

        compose.onNodeWithTag("queued-send-sent").assertDoesNotExist()
        compose.onNodeWithTag("queued-send-dropped").assertDoesNotExist()
        compose.onNodeWithTag("queued-send-waiting").assertExists()
        compose.onNodeWithTag("queued-send-kept").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithTag("queued-delete-kept").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf("send turn-t2", "delete turn-t2"), calls)
    }

    @Test
    fun aReadOnlyPhoneKeepsTheButtonsAndSaysWhyTheyAreOff() {
        show(MobileScope.MOBILE_READONLY)

        compose.onNodeWithTag("queued-send-kept").assertIsNotEnabled()
        compose.onNodeWithTag("queued-delete-kept").assertIsNotEnabled()
        compose.onNodeWithTag("queued-reason-kept").assertTextEquals("보기만 권한에서는 메시지를 보낼 수 없습니다.")
    }

    @Test
    fun anArchivedConversationSaysToUnarchiveFirst() {
        status = "archived"
        show()

        compose.onNodeWithTag("queued-send-kept").assertIsNotEnabled()
        compose.onNodeWithTag("queued-reason-kept").assertTextEquals("보관한 대화에서는 보내거나 지울 수 없어요. 보관을 풀어 주세요.")
    }

    @Test
    fun aRefusalStaysUnderItsMessageAndAPendingRequestLocksEveryButton() {
        queued = QueuedTurnState(failedId = "turn-t2", failure = "이 말은 휴대폰에서 바꿀 수 없어요. 컴퓨터에서 해 주세요.")
        show()

        compose.onNodeWithTag("queued-reason-kept").assertTextEquals("이 말은 휴대폰에서 바꿀 수 없어요. 컴퓨터에서 해 주세요.")
        compose.onNodeWithTag("queued-reason-waiting").assertDoesNotExist()
        compose.onNodeWithTag("queued-send-kept").assertIsEnabled()

        compose.runOnIdle { queued = QueuedTurnState(pendingId = "turn-t2") }
        compose.onNodeWithTag("queued-send-kept").assertIsNotEnabled()
        compose.onNodeWithTag("queued-delete-waiting").assertIsNotEnabled()
    }
}
