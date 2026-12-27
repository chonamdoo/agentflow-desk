package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AutomaticReturn
import com.agentflow.mobile.core.model.CompletionCheck
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.SecretRequest
import com.agentflow.mobile.core.model.StatusTone

@Immutable
internal data class SessionTranscriptRow(
    val key: String,
    val messageIndex: Int? = null,
    val check: CompletionCheck? = null,
    val sent: AutomaticReturn? = null,
    val secret: SecretRequest? = null,
)

internal fun sessionTranscriptRows(
    messages: List<ProjectSessionMessage>,
    checks: List<CompletionCheck>,
    returns: List<AutomaticReturn>,
    settledSecrets: List<SecretRequest> = emptyList(),
    hasEarlierTurns: Boolean = false,
): List<SessionTranscriptRow> {
    val messageIds = messages.mapTo(mutableSetOf()) { it.messageId }
    val anchored = checks.map { it.afterMessageId to SessionTranscriptRow("completion-check-${it.id}", check = it) } +
        returns.map { it.afterMessageId to SessionTranscriptRow("automatic-return-${it.id}", sent = it) } +
        settledSecrets.sortedBy { it.createdAtEpochMs }.mapNotNull { request ->
            val anchor = messages.lastOrNull { it.createdAtEpochMs <= request.createdAtEpochMs }?.messageId
            if (anchor == null && hasEarlierTurns) return@mapNotNull null
            anchor to SessionTranscriptRow("secret-request-${request.requestId}", secret = request)
        }
    val byMessage = anchored.groupBy({ it.first }, { it.second })
    return buildList {
        addAll(byMessage[null].orEmpty())
        messages.forEachIndexed { index, message ->
            add(SessionTranscriptRow(message.messageId, messageIndex = index))
            addAll(byMessage[message.messageId].orEmpty())
        }
        anchored.forEach { (anchor, row) -> if (anchor != null && anchor !in messageIds) add(row) }
    }
}

@Composable
internal fun CompletionCheckTranscriptRow(row: SessionTranscriptRow, secretErrors: Map<String, String> = emptyMap()) {
    row.check?.let { CompletionCheckCard(it) }
    row.sent?.let { AutomaticReturnLine(it) }
    row.secret?.let { SettledSecretRequest(it, secretErrors[it.requestId]) }
}

@Composable
internal fun AutomaticReturnLine(sent: AutomaticReturn, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier.fillMaxWidth().testTag("automatic_return_${sent.id}"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        HorizontalDivider(Modifier.weight(1f), thickness = AgentFlowBorder.hairline, color = tokens.line)
        Text(
            automaticReturnText(sent),
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg2,
            textAlign = TextAlign.Center,
        )
        HorizontalDivider(Modifier.weight(1f), thickness = AgentFlowBorder.hairline, color = tokens.line)
    }
}

@Composable
internal fun CompletionCheckCard(check: CompletionCheck, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    val presentation = completionCheckPresentation(check)
    DsCard(
        modifier = modifier
            .testTag("completion_check_${check.id}")
            .semantics(mergeDescendants = true) {},
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            Text(
                presentation.title,
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
                modifier = Modifier.weight(1f),
            )
            StatusPill(presentation.badge, presentation.tone.statusTone())
        }
        presentation.detail?.let {
            Text(it, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        }
        presentation.failures.forEach { FailureRow(it) }
        presentation.cost.forEach { CostRow(it) }
    }
}

private fun CompletionCheckTone.statusTone(): StatusTone = when (this) {
    CompletionCheckTone.RUNNING -> StatusTone.RUNNING
    CompletionCheckTone.PASSED -> StatusTone.DONE
    CompletionCheckTone.FAILED -> StatusTone.FAILED
    CompletionCheckTone.NEUTRAL -> StatusTone.IDLE
}

@Composable
private fun FailureRow(row: CompletionCheckRow) {
    val tokens = AgentFlowTokens.colors
    HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
    Row(
        modifier = Modifier.fillMaxWidth().padding(vertical = AgentFlowSpacing.s1u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
            Text(
                row.title,
                style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg,
            )
            row.note?.let { Text(it, style = MaterialTheme.typography.labelMedium, color = tokens.fg2) }
        }
        StatusPill(row.value, StatusTone.FAILED)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun CostRow(row: CompletionCheckRow) {
    val tokens = AgentFlowTokens.colors
    HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
    FlowRow(
        modifier = Modifier.fillMaxWidth().padding(vertical = AgentFlowSpacing.s1u),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
            Text(row.title, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
            row.note?.let { Text(it, style = MaterialTheme.typography.labelMedium, color = tokens.fg2) }
        }
        Text(row.value, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
    }
}
