package com.agentflow.mobile.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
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
import com.agentflow.mobile.core.designsystem.components.CollapsibleDiagnosticsCard
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PhasedActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.ScreenList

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

    DsCard(
        modifier = modifier,
        contentPadding = 16,
        borderColorOverride = tokens.needs.copy(alpha = 0.42f),
    ) {
        AuthoritySummaryCard(
            entries = buildList {
                add(AuthorityEntry("행동", descriptor.toolName))
                item.summary?.amount?.let { add(AuthorityEntry("금액", it.display)) }
                add(AuthorityEntry("분류", descriptor.actionClass.kindLabelKo))
                add(AuthorityEntry("대상", descriptor.target))
                item.summary?.botName?.takeIf { it.isNotBlank() }?.let { add(AuthorityEntry("봇", it)) }
                add(AuthorityEntry("영향", if (descriptor.reversible) "되돌릴 수 있음" else "되돌릴 수 없음"))
                if (descriptor.tainted) {
                    add(AuthorityEntry("주의", "외부 입력이 포함돼 내용 확인이 필요합니다"))
                }
                item.summary?.createdAtEpochMs?.takeIf { it > 0 }?.let {
                    add(AuthorityEntry("요청", UiFormat.relativeAgo(nowMs, it)))
                }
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
        AnimatedVisibility(
            visible = rejecting,
            enter = fadeIn(AgentFlowMotion.springSpec()) + expandVertically(AgentFlowMotion.springSpec()),
            exit = fadeOut(AgentFlowMotion.springSpec()) + shrinkVertically(AgentFlowMotion.springSpec()),
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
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
                DangerActionButton(
                    label = "거절 보내기",
                    onClick = { dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT)) },
                    modifier = Modifier.fillMaxWidth(),
                    enabled = !busy,
                    icon = DsIcons.Close,
                )
            }
        }
        if (!rejecting) {
            DangerActionButton(
                label = "거절하고 이유 적기",
                onClick = { rejecting = true },
                modifier = Modifier.fillMaxWidth(),
                enabled = !busy,
                icon = DsIcons.Close,
            )
        }
        if (phase == ButtonPhase.WAITING_SNAPSHOT) {
            Text(
                "승인은 접수됐을 뿐입니다. 서버 상태가 반영되면 이 카드가 사라집니다.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
            )
        }
        refusal?.let {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                StatusPill(
                    text = if (it.exitCode == AfExitCode.BUSY) "잠시 바쁨 · 잠시 후 다시" else it.detail,
                    tone = StatusTone.REFUSAL,
                )
            }
        }
        CollapsibleDiagnosticsCard(
            entries = buildList {
                add(AuthorityEntry("approvalId", item.approvalId))
                if (item.runId.isNotBlank()) add(AuthorityEntry("runId", item.runId))
                add(AuthorityEntry("actionClass", descriptor.actionClass.wireName))
                add(AuthorityEntry("payloadSha256", descriptor.payloadSha256.take(16)))
                add(AuthorityEntry("policyEpoch", descriptor.policyEpoch.toString()))
                if (descriptor.tainted) add(AuthorityEntry("taint", "true"))
            },
        )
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
        item { BackHeader(onBack = onBack, label = "확인") }
        if (item == null) {
            item {
                NoticeBox(
                    title = "이 확인 요청은 더 이상 대기 중이 아닙니다",
                    body = "다른 곳에서 처리됐거나 만료됐습니다. 곧 최신 상태로 갱신됩니다.",
                )
            }
            return@ScreenList
        }
        item {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ScreenTitle("확인 요청", subtitle = "${item.botDisplayName} 봇 · ${item.descriptor.actionClass.kindLabelKo}")
                CardStateBadge(item.cardState)
            }
        }
        item { ApprovalPanel(item, inbox, nowMs, dispatch) }
        item {
            CollapsibleDiagnosticsCard(
                title = "문제 해결 정보 · 종료 코드 안내",
                subtitle = "서버 응답 코드 원문 보기",
                entries = emptyList(),
                footer = {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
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
                },
            )
        }
    }
}
