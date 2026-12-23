package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotDashboardMetric
import java.math.BigDecimal

@Composable
internal fun BotWatchedNumbers(
    metrics: List<BotDashboardMetric>,
    blockedReason: String?,
    busy: Boolean,
    draft: String?,
    error: String?,
    onEditDraft: (String?) -> Unit,
    onAdd: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Text("지켜보는 숫자 ${metrics.size}", style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
    metrics.forEach { metric ->
        Row(
            modifier = Modifier.fillMaxWidth().testTag("bot-watched-number-${metric.metricId}"),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(metric.label, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
                metric.diagnostic?.takeIf { it.isNotBlank() }?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                }
            }
            Text(metric.displayValue, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
        }
    }
    SecondaryActionButton(
        label = "숫자 추가",
        onClick = { onEditDraft("") },
        enabled = blockedReason == null && !busy,
        modifier = Modifier.fillMaxWidth().testTag("bot-watched-number-add"),
    )
    if (draft != null) {
        WatchedNumberSheet(draft, blockedReason, busy, error, onEditDraft, onAdd)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun WatchedNumberSheet(
    draft: String,
    blockedReason: String?,
    busy: Boolean,
    error: String?,
    onEditDraft: (String?) -> Unit,
    onAdd: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    AgentFlowModalBottomSheet(onDismissRequest = { onEditDraft(null) }) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .imePadding()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u)
                .testTag("bot-watched-number-sheet"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            Text("지켜볼 숫자 추가", style = MaterialTheme.typography.titleSmall, color = tokens.fg)
            OutlinedTextField(
                value = draft,
                onValueChange = onEditDraft,
                placeholder = { Text("예: 이번 달 신청자 수") },
                enabled = !busy && blockedReason == null,
                singleLine = true,
                modifier = Modifier.fillMaxWidth().testTag("bot-watched-number-input"),
            )
            error?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.failed) }
            blockedReason?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.fg2) }
            PrimaryActionButton(
                label = if (busy) "추가 중" else "추가",
                onClick = onAdd,
                enabled = !busy && blockedReason == null,
                modifier = Modifier.fillMaxWidth().testTag("bot-watched-number-save"),
            )
        }
    }
}

private val BotDashboardMetric.displayValue: String
    get() {
        val known = value?.takeIf { valueState == "known" && it.isFinite() } ?: return "정해지지 않음"
        val number = if (known == 0.0) "0" else BigDecimal.valueOf(known).stripTrailingZeros().toPlainString()
        return "$number $unit".trim()
    }
