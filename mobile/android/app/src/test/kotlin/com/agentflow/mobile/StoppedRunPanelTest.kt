package com.agentflow.mobile

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.screens.ApprovalPanel
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class StoppedRunPanelTest {
    @get:Rule
    val compose = createComposeRule()

    private val item = BotApprovalItem(
        approvalId = "needs_you:r1",
        botId = "bot-1",
        botDisplayName = "처음 보는 봇",
        runId = "r1",
        actionId = "needs_you:r1",
        descriptor = ActionDescriptor("local-llm", ActionClass.WRITE_EXTERNAL, "r1", "", 1, true, false),
        botProseNote = "",
        createdAtEpochMs = 1L,
        expiresAtEpochMs = 0L,
        stoppedRun = true,
    )
    private val sent = mutableListOf<InboxUiIntent>()

    private fun show(
        scope: MobileScope,
        estop: Boolean = false,
        inbox: InboxUiState = InboxUiState(),
        shown: BotApprovalItem = item,
    ) = compose.setContent {
        AgentFlowTheme {
            ApprovalPanel(
                item = shown,
                inbox = inbox,
                nowMs = 2L,
                dispatch = { sent += it },
                scope = scope.wire,
                estopActive = estop,
            )
        }
    }

    @Test
    fun onlyTheReasonAndCancelAreShownAndCancelStaysAvailableWhileBotsAreStopped() {
        show(MobileScope.MOBILE_STANDARD, estop = true)

        compose.onNodeWithText("컴퓨터를 옮기거나 백업을 복원하면서 멈춘 실행이에요. 이어서 하려면 봇에게 다시 시켜 주세요.").assertIsDisplayed()
        compose.onNodeWithText("승인").assertDoesNotExist()
        compose.onNodeWithText("거절").assertDoesNotExist()
        compose.onNodeWithTag("stopped-run-cancel").assertIsEnabled().performClick()
        assertEquals(listOf(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT)), sent)
    }

    @Test
    fun theCardKeepsWhatTheBotWrote() {
        show(MobileScope.MOBILE_STANDARD, shown = item.copy(botProseNote = "어느 파일을 고칠까요?"))

        compose.onNodeWithText("봇이 쓴 글 (참고용, 판단 근거 아님)").assertIsDisplayed()
        compose.onNodeWithText("어느 파일을 고칠까요?").assertIsDisplayed()
        compose.onNodeWithTag("stopped-run-cancel").assertIsEnabled()
    }

    @Test
    fun theCardSaysWhyTheServerRefused() {
        val reason = "The host is waiting to be resumed"
        show(
            MobileScope.MOBILE_STANDARD,
            inbox = InboxUiState(
                lastOutcome = ApprovalOutcome(
                    approvalId = item.approvalId,
                    accepted = false,
                    exitCode = AfExitCode.BUSY,
                    awaitingSnapshot = false,
                    detail = reason,
                ),
            ),
        )

        compose.onNodeWithText(reason).assertIsDisplayed()
        compose.onNodeWithTag("stopped-run-cancel").assertIsEnabled()
    }

    @Test
    fun aViewOnlyPhoneKeepsTheButtonAndSaysWhy() {
        show(MobileScope.MOBILE_READONLY)

        compose.onNodeWithTag("stopped-run-cancel").assertIsNotEnabled()
        compose.onNodeWithText("보기 전용 기기에서는 실행을 취소할 수 없어요.").assertIsDisplayed()
    }
}
