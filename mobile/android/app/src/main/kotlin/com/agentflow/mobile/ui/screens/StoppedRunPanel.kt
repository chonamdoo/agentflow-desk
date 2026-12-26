package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.BotProseCard
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState

internal const val STOPPED_RUN_NOTICE = "컴퓨터를 옮기거나 백업을 복원하면서 멈춘 실행이에요. 이어서 하려면 봇에게 다시 시켜 주세요."
internal const val STOPPED_RUN_CANCEL = "실행 취소"
internal const val STOPPED_RUN_VIEW_ONLY = "보기 전용 기기에서는 실행을 취소할 수 없어요."

@Composable
internal fun StoppedRunPanel(
    item: BotApprovalItem,
    inbox: InboxUiState,
    dispatch: (InboxUiIntent) -> Unit,
    scope: String,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val canCancel = MobileScope.isMobileOwner(scope)
    val waiting = item.approvalId in inbox.awaitingSnapshotIds
    val busy = waiting || item.approvalId in inbox.pendingApprovalIds
    val refusal = inbox.lastOutcome?.takeIf { it.approvalId == item.approvalId && !it.accepted }
    DsCard(
        modifier = modifier,
        contentPadding = 16,
        borderColorOverride = tokens.needs.copy(alpha = 0.42f),
    ) {
        Text(item.botDisplayName, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
        Text(
            STOPPED_RUN_NOTICE,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg2,
            modifier = Modifier.testTag("stopped-run-notice"),
        )
        if (item.botProseNote.isNotBlank()) {
            BotProseCard(text = item.botProseNote)
        }
        if (!canCancel) {
            NoticeBox(
                title = "실행 잠김",
                body = STOPPED_RUN_VIEW_ONLY,
                icon = DsIcons.Lock,
                tone = NoticeTone.DANGER,
            )
        }
        DangerActionButton(
            label = STOPPED_RUN_CANCEL,
            onClick = { dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT)) },
            modifier = Modifier.fillMaxWidth().testTag("stopped-run-cancel"),
            enabled = canCancel && !busy,
            icon = DsIcons.Close,
        )
        if (waiting) {
            Text(
                "응답이 접수됐습니다. 서버 상태가 반영되면 이 카드가 사라집니다.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
            )
        }
        refusal?.let {
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                StatusPill(text = it.detail, tone = StatusTone.REFUSAL)
            }
        }
    }
}
