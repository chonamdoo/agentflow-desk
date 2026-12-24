package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.OutboundSendPreview
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.screens.ApprovalScreen
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ApprovalScreenRenderAndMeasurementTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val nowMs = 1797077679232L

    private fun sampleApproval() = BotApprovalItem(
        approvalId = "apr-send-1",
        botId = "bot-slack",
        botDisplayName = "Slack Bot",
        runId = "run-1",
        actionId = "slack.send",
        descriptor = ActionDescriptor(
            toolName = "slack.send",
            actionClass = ActionClass.SEND,
            target = "C_TEST",
            payloadSha256 = "a".repeat(64),
            policyEpoch = 1,
            reversible = false,
            tainted = false,
        ),
        botProseNote = "README.md 변경 요약 메시지를 전송합니다.",
        createdAtEpochMs = 1797077379232L,
        expiresAtEpochMs = 1797078279232L,
        cardId = "apr:apr-send-1",
        sendPreview = OutboundSendPreview(
            connectorId = "conn-slack",
            kind = ExternalConnectorKind.SLACK,
            accountLabel = "workspace-a",
            recipientsOrTarget = persistentListOf("C_TEST"),
            bodyPreview = "로그인 화면 문구 수정 검토 요청",
            payloadSha256 = "a".repeat(64),
        ),
    )

    @Test
    fun rejectionExplainsConditionalReworkBeforeOpeningAndDispatchesOnlyOnSubmit() {
        val item = sampleApproval()
        var inbox by mutableStateOf(InboxUiState())
        val intents = mutableListOf<InboxUiIntent>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                ApprovalScreen(
                    item = item,
                    inbox = inbox,
                    nowMs = nowMs,
                    dispatch = { intent ->
                        intents += intent
                        if (intent is InboxUiIntent.UpdateRejectDraft) {
                            inbox = inbox.copy(rejectDraftById = mapOf(intent.approvalId to intent.reason))
                        }
                    },
                    onBack = {},
                )
            }
        }
        composeRule.onNodeWithText("거절을 누르면 이유를 입력할 수 있습니다. 이어갈 작업이 있으면 보낸 이유가 재작업 지시가 됩니다.")
            .performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("거절 보내기").assertDoesNotExist()
        composeRule.onNodeWithText("거절").performScrollTo().performClick()
        assertTrue(intents.isEmpty())
        composeRule.onNodeWithText("이어갈 작업이 있으면 거절 이유를 재작업 지시로 보냅니다.")
            .performScrollTo().assertIsDisplayed()
        composeRule.onNode(hasSetTextAction()).performScrollTo().performTextInput("파일명을 확인해 주세요")
        composeRule.waitForIdle()
        assertEquals("파일명을 확인해 주세요", inbox.rejectDraftById[item.approvalId])
        assertTrue(intents.none { it is InboxUiIntent.RequestDecision })
        composeRule.onNodeWithText("거절 보내기").performScrollTo().performClick()
        assertEquals(
            listOf(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT)),
            intents.filterIsInstance<InboxUiIntent.RequestDecision>(),
        )
    }

    @Test
    fun approvalPanelDisablesActionsWhenApprovalIsInTerminalConflictSet() {
        val item = sampleApproval()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = item,
                        inbox = InboxUiState(
                            readState = ApprovalScreenReadState.Authoritative,
                            terminalApprovalIds = setOf(item.approvalId),
                        ),
                        nowMs = nowMs,
                        dispatch = {},
                        onBack = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("이미 처리되었거나 만료되어 다시 실행할 수 없습니다.", substring = true)
            .performScrollTo()
            .assertIsDisplayed()
        composeRule.onNodeWithText("승인").performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithText("거절").performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithText("이어갈 작업이 있으면", substring = true).assertDoesNotExist()
    }
}
