package com.agentflow.mobile

import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AfActionAnswer
import com.agentflow.mobile.core.model.AfActionChoice
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.mvi.ActionButtonState
import com.agentflow.mobile.domain.mvi.WorkActionAttempt
import com.agentflow.mobile.domain.mvi.WorkActionWait
import com.agentflow.mobile.ui.screens.workActions
import com.agentflow.mobile.ui.screens.workActionsBlockedReason
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h1200dp-xhdpi")
class WorkActionsSectionTest {
    @get:Rule
    val compose = createComposeRule()

    private val safe = AfActionChoice("안전하게", "k-safe")
    private val approve = AfActionRef(0, "approve", "승인", "k-approve")
    private val decide = AfActionRef(1, "decide", "고르기", "k-decide", question = "어느 쪽?", choices = listOf(safe))
    private val write = AfActionRef(2, "decide", "쓰기", "k-text", question = "이름은?", takesText = true)

    @Test
    fun everyWaitingActionCanBeAnsweredWithItsOwnInput() {
        val sent = mutableListOf<Pair<Int, AfActionAnswer>>()
        compose.setContent {
            AgentFlowTheme {
                LazyColumn {
                    workActions(listOf(approve, decide, write), null, null, {}) { action, answer ->
                        sent += action.index to answer
                    }
                }
            }
        }
        compose.onNodeWithText("승인").performClick()
        compose.onNodeWithText("어느 쪽?").assertIsDisplayed()
        compose.onNodeWithText("안전하게").performClick()
        compose.onNodeWithText("답변 보내기").assertIsNotEnabled()
        compose.onNodeWithTag("work-action-text-2").performTextInput("새 이름")
        compose.onNodeWithText("답변 보내기").performClick()
        assertEquals(
            listOf(0 to AfActionAnswer(), 1 to AfActionAnswer(choice = safe), 2 to AfActionAnswer(text = "새 이름")),
            sent,
        )
    }

    @Test
    fun nothingCanBePressedTwiceAndARefusalIsShown() {
        var reread = 0
        var attempt by mutableStateOf(WorkActionAttempt(approve, CardState.NEEDS_YOU))
        compose.setContent {
            AgentFlowTheme { LazyColumn { workActions(listOf(approve, decide), attempt, null, { reread++ }) { _, _ -> } } }
        }
        compose.onNodeWithText("보내는 중").assertIsNotEnabled()
        compose.onNodeWithText("안전하게").assertIsNotEnabled()

        attempt = attempt.copy(
            button = ActionButtonState.Refused("작업 상태가 바뀌었어요", AfExitCode.REFUSED), wait = WorkActionWait.CONFIRMING,
        )
        compose.onNodeWithText("작업 상태가 바뀌었어요").assertIsDisplayed()
        compose.onNodeWithText("다음 스냅샷 대기").assertIsNotEnabled()
        compose.onNodeWithText("안전하게").assertIsNotEnabled()

        attempt = attempt.copy(wait = WorkActionWait.UNCONFIRMED)
        compose.onNodeWithText("승인").assertIsNotEnabled()
        compose.onNodeWithText("작업 상태가 아직 그대로예요. 잠시 뒤 다시 확인해 주세요.").assertIsDisplayed()
        compose.onNodeWithText("다시 확인").performClick()
        assertEquals(1, reread)

        attempt = attempt.copy(wait = WorkActionWait.NONE)
        compose.onAllNodesWithText("다시 확인").assertCountEquals(0)
        compose.onNodeWithText("작업 상태가 바뀌었어요").assertIsDisplayed()
        compose.onNodeWithText("승인").assertIsEnabled()
        compose.onNodeWithText("안전하게").assertIsEnabled()
    }

    @Test
    fun aDeviceThatCannotActKeepsTheButtonsAndSaysWhy() {
        var reason by mutableStateOf(workActionsBlockedReason(MobileScope.MOBILE_READONLY.wire, offline = false))
        compose.setContent {
            AgentFlowTheme { LazyColumn { workActions(listOf(approve), null, reason, {}) { _, _ -> } } }
        }
        compose.onNodeWithText("승인").assertIsNotEnabled()
        compose.onNodeWithText("이 기기는 보기만 할 수 있어요. 실행하려면 승인·검토 권한으로 다시 연결해 주세요.").assertIsDisplayed()

        reason = workActionsBlockedReason(MobileScope.MOBILE_STANDARD.wire, offline = true)
        compose.onNodeWithText("연결이 끊겨 지금은 실행할 수 없어요. 다시 연결되면 할 수 있어요.").assertIsDisplayed()
        reason = workActionsBlockedReason(MobileScope.MOBILE_READONLY.wire, offline = false, authExpired = true)
        compose.onNodeWithText("승인").assertIsNotEnabled()
        compose.onAllNodesWithText("기기 인증이 만료됐거나 해제됐습니다. 기기를 다시 연결해 주세요.").assertCountEquals(0)
        reason = workActionsBlockedReason(MobileScope.MOBILE_STANDARD.wire, offline = false)
        compose.onNodeWithText("승인").assertIsEnabled()
    }

    @Test
    fun aNewQuestionInTheSamePlaceStartsEmpty() {
        var actions by mutableStateOf(listOf(write.copy(index = 0)))
        compose.setContent {
            AgentFlowTheme { LazyColumn { workActions(actions, null, null, {}) { _, _ -> } } }
        }
        compose.onNodeWithTag("work-action-text-0").performTextInput("새 이름")
        actions = emptyList()
        compose.waitForIdle()
        actions = listOf(write.copy(index = 0, actionKey = "k-next", question = "다음 이름은?"))
        compose.onNodeWithText("다음 이름은?").assertIsDisplayed()
        compose.onAllNodesWithText("새 이름").assertCountEquals(0)
        compose.onNodeWithText("답변 보내기").assertIsNotEnabled()
    }

    @Test
    fun anActionThisAppDoesNotKnowKeepsItsButtonAndSaysWhy() {
        val unknown = AfActionRef(0, "never-seen-op", "새 조치", null)
        val empty = AfActionRef(1, "decide", "고르기", "k-empty", question = "어느 쪽?")
        compose.setContent {
            AgentFlowTheme { LazyColumn { workActions(listOf(unknown, empty), null, null, {}) { _, _ -> } } }
        }
        compose.onNodeWithText("새 조치").assertIsNotEnabled()
        compose.onNodeWithText("고르기").assertIsNotEnabled()
        compose.onAllNodesWithText("이 앱이 모르는 조치라 보낼 수 없어요. 앱과 컴퓨터를 최신 버전으로 맞춰 주세요.").assertCountEquals(2)
    }
}
