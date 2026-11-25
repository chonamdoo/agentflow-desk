package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.AuthoritySummaryCard
import com.agentflow.mobile.core.designsystem.components.BotProseCard
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.domain.mvi.InboxUiState

@Composable
fun InboxScreen(
    state: InboxUiState,
    onRefresh: () -> Unit,
    onDecision: (BotApprovalItem, ApprovalScopeChoice) -> Unit,
    onRejectReasonChange: (String, String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors

    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text("당신 차례", style = MaterialTheme.typography.headlineSmall, color = tokens.fg)
                    Text(
                        "고위험 · 비가역 · 만료 임박 순으로 정렬됩니다",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                }
                SecondaryActionButton(
                    label = if (state.isLoading) "조회 중…" else "새로고침",
                    enabled = !state.isLoading,
                    onClick = onRefresh,
                )
            }
        }

        state.lastOutcome?.let { outcome ->
            item {
                val tone = tokens.toneColor(outcome.exitCode.tone)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(tone.copy(alpha = 0.12f), RoundedCornerShape(12.dp))
                        .border(1.dp, tone.copy(alpha = 0.34f), RoundedCornerShape(12.dp))
                        .padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        text = "종료 코드 ${outcome.exitCode.code} · ${outcome.exitCode.labelKo}",
                        style = MaterialTheme.typography.labelLarge,
                        color = tone,
                    )
                    Text(
                        text = outcome.detail,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg2,
                    )
                }
            }
        }

        if (state.approvals.isEmpty() && !state.isLoading) {
            item {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(tokens.s1, RoundedCornerShape(16.dp))
                        .border(1.dp, tokens.line, RoundedCornerShape(16.dp))
                        .padding(24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text("대기 중인 승인 카드가 없습니다", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    Text(
                        "에이전트가 부작용 게이트에 걸리면 여기에 나타납니다.",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                }
            }
        }

        items(state.approvals, key = { it.approvalId }) { item ->
            val isPending = item.approvalId in state.pendingApprovalIds
            val awaitingSnapshot = item.approvalId in state.awaitingSnapshotIds
            val actionClass = item.descriptor.actionClass

            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s1, RoundedCornerShape(16.dp))
                    .border(
                        width = 1.dp,
                        color = if (actionClass.requiresBiometric) tokens.needs.copy(alpha = 0.45f) else tokens.line,
                        shape = RoundedCornerShape(16.dp),
                    )
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(item.botDisplayName, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                        Text(
                            "${item.approvalId} · ${item.runId}",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.fg3,
                        )
                    }
                    CardStateBadge(state = item.cardState)
                }

                AuthoritySummaryCard(
                    entries = buildList {
                        add(AuthorityEntry("tool (class)", "${item.descriptor.toolName} (${actionClass.wireName})"))
                        add(AuthorityEntry("target", item.descriptor.target))
                        item.descriptor.amountDisplay?.let { add(AuthorityEntry("amount", it)) }
                        add(AuthorityEntry("payload sha256", item.descriptor.payloadSha256))
                        add(AuthorityEntry("policy_epoch", "${item.descriptor.policyEpoch} · CAS single-use"))
                        item.descriptor.afVerb?.let { add(AuthorityEntry("af verb", it)) }
                    },
                )

                BotProseCard(text = item.botProseNote)

                if (actionClass.requiresBiometric) {
                    Text(
                        text = "생체 인증 필수 (${actionClass.wireName}) · 항상 허용 승격 불가",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.needs,
                    )
                }

                if (awaitingSnapshot) {
                    Text(
                        text = "접수됨 · 다음 스냅숏 대기 (클라이언트는 완료를 임의 생성하지 않습니다)",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.running,
                    )
                }

                OutlinedTextField(
                    value = state.rejectDraftById[item.approvalId].orEmpty(),
                    onValueChange = { onRejectReasonChange(item.approvalId, it) },
                    label = { Text("거절 시 재작업 지시 (선택)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    PrimaryActionButton(
                        label = if (actionClass.requiresBiometric) "생체 인증으로 승인" else "이번만 승인",
                        enabled = !isPending && !awaitingSnapshot,
                        onClick = { onDecision(item, ApprovalScopeChoice.ONCE) },
                        modifier = Modifier.weight(1f),
                    )
                    DangerActionButton(
                        label = "거절",
                        enabled = !isPending && !awaitingSnapshot,
                        onClick = { onDecision(item, ApprovalScopeChoice.REJECT) },
                    )
                }

                if (actionClass.allowsAlwaysPromotion) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        SecondaryActionButton(
                            label = "이 세션 동안 허용",
                            enabled = !isPending && !awaitingSnapshot,
                            onClick = { onDecision(item, ApprovalScopeChoice.SESSION) },
                            modifier = Modifier.weight(1f),
                        )
                        SecondaryActionButton(
                            label = "항상 허용 승격",
                            enabled = !isPending && !awaitingSnapshot,
                            onClick = { onDecision(item, ApprovalScopeChoice.ALWAYS) },
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
    }
}
