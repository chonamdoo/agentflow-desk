package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.AuthoritySummaryCard
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.BotProseCard
import com.agentflow.mobile.core.designsystem.components.ButtonPhase
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PhasedActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.ScreenList

/** App-drawn approval: the summary comes from the ledger descriptor; the bot's prose is shown apart, only if it exists. */
@Composable
fun ApprovalPanel(
    item: BotApprovalItem,
    inbox: InboxUiState,
    nowMs: Long,
    dispatch: (InboxUiIntent) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val descriptor = item.descriptor
    val phase = when {
        item.approvalId in inbox.pendingApprovalIds -> ButtonPhase.SUBMITTING
        item.approvalId in inbox.awaitingSnapshotIds -> ButtonPhase.WAITING_SNAPSHOT
        else -> ButtonPhase.IDLE
    }
    val busy = phase != ButtonPhase.IDLE
    var rejecting by rememberSaveable(item.approvalId) { mutableStateOf(false) }
    val refusal = inbox.lastOutcome?.takeIf { it.approvalId == item.approvalId && !it.accepted }

    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        AuthoritySummaryCard(
            entries = buildList {
                add(AuthorityEntry("작업", descriptor.toolName))
                item.summary?.amount?.let { add(AuthorityEntry("금액", it.display)) }
                add(AuthorityEntry("종류", descriptor.actionClass.wireName))
                add(AuthorityEntry("대상", descriptor.target))
                item.summary?.botName?.takeIf { it.isNotBlank() }?.let { add(AuthorityEntry("봇", it)) }
                add(AuthorityEntry("되돌리기", if (descriptor.reversible) "가능" else "불가"))
                if (descriptor.tainted) add(AuthorityEntry("taint", "있음"))
                add(AuthorityEntry("sha", descriptor.payloadSha256.take(12)))
                add(AuthorityEntry("epoch", descriptor.policyEpoch.toString()))
                item.summary?.createdAtEpochMs?.takeIf { it > 0 }?.let { add(AuthorityEntry("요청", UiFormat.relativeAgo(nowMs, it))) }
                add(AuthorityEntry("만료", UiFormat.expiresLabel(nowMs, item.expiresAtEpochMs)))
            },
        )
        if (item.botProseNote.isNotBlank()) {
            BotProseCard(text = item.botProseNote)
        }
        if (descriptor.actionClass.requiresBiometric) {
            NoticeBox(
                title = "지문 인증 필수",
                body = "승인은 이 기기에서 지문으로만 할 수 있습니다. 음성으로는 승인하지 않습니다.",
                icon = DsIcons.Fingerprint,
                tone = NoticeTone.WARN,
            )
        }
        PhasedActionButton(
            label = if (descriptor.actionClass.requiresBiometric) "지문으로 이번만 승인" else "이번만 승인",
            phase = phase,
            onClick = { dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.ONCE)) },
            modifier = Modifier.fillMaxWidth(),
            icon = if (descriptor.actionClass.requiresBiometric) DsIcons.Fingerprint else DsIcons.Check,
        )
        if (rejecting) {
            OutlinedTextField(
                value = inbox.rejectDraftById[item.approvalId].orEmpty(),
                onValueChange = { dispatch(InboxUiIntent.UpdateRejectDraft(item.approvalId, it)) },
                label = { Text("거절 이유") },
                keyboardOptions = KeyboardOptions.Default,
                modifier = Modifier.fillMaxWidth(),
            )
            Text(
                "거절 이유는 재작업 지시로 전달됩니다.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
            )
            SecondaryActionButton(
                label = "거절 보내기",
                onClick = { dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT)) },
                modifier = Modifier.fillMaxWidth(),
                enabled = !busy,
            )
        } else {
            SecondaryActionButton(
                label = "거절하고 이유 적기",
                onClick = { rejecting = true },
                modifier = Modifier.fillMaxWidth(),
                enabled = !busy,
            )
        }
        if (phase == ButtonPhase.WAITING_SNAPSHOT) {
            Text(
                "승인은 접수됐을 뿐입니다. 원장이 바뀐 다음 스냅샷이 오면 이 카드가 사라집니다.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
            )
        }
        refusal?.let {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                StatusPill(
                    text = if (it.exitCode == AfExitCode.BUSY) "busy · 잠시 후 다시" else "${it.exitCode.code} · ${it.detail}",
                    tone = StatusTone.REFUSAL,
                )
            }
        }
    }
}

@Composable
fun ApprovalScreen(
    item: BotApprovalItem?,
    inbox: InboxUiState,
    nowMs: Long,
    dispatch: (InboxUiIntent) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    ScreenList(modifier = modifier) {
        item { BackHeader(onBack = onBack, label = "보드") }
        if (item == null) {
            item {
                NoticeBox(
                    title = "이 승인은 더 이상 대기 중이 아닙니다",
                    body = "다른 곳에서 처리됐거나 만료됐습니다. 보드가 다음 스냅샷으로 갱신됩니다.",
                )
            }
            return@ScreenList
        }
        item {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ScreenTitle("승인 요청", subtitle = "${item.botDisplayName} 봇 · ${item.descriptor.toolName}")
                CardStateBadge(item.cardState)
            }
        }
        item { ApprovalPanel(item, inbox, nowMs, dispatch) }
        item { SectionLabel("종료 코드") }
        item {
            DsCard {
                AfExitCode.entries.forEach { code ->
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Text(
                            code.code.toString(),
                            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.accessibleToneTextColor(code.tone),
                            modifier = Modifier.width(28.dp),
                        )
                        Text(code.labelKo, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                    }
                }
            }
        }
    }
}
