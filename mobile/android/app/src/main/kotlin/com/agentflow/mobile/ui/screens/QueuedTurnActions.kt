package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MessageDelivery
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.viewmodel.QueuedTurnState
import com.agentflow.mobile.viewmodel.QueuedTurnViewModel

data class QueuedTurnUi(
    val state: QueuedTurnState,
    val onSendNow: (queueId: String) -> Unit,
    val onDelete: (queueId: String) -> Unit,
)

@Composable
internal fun QueuedTurnViewModel.actionsUi(host: HostProfile?, sessionId: String, onSettled: () -> Unit): QueuedTurnUi? {
    val current by state.collectAsState()
    if (host == null) return null
    return QueuedTurnUi(
        state = current,
        onSendNow = { sendNow(host, sessionId, it, onSettled) },
        onDelete = { delete(host, sessionId, it, onSettled) },
    )
}

internal fun queuedTurnActions(
    message: ProjectSessionMessage,
    queued: QueuedTurnUi,
    blockedReason: String?,
    isSending: Boolean,
): @Composable () -> Unit = { QueuedTurnActions(message, queued, blockedReason, isSending) }

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun QueuedTurnActions(
    message: ProjectSessionMessage,
    queued: QueuedTurnUi,
    blockedReason: String?,
    isSending: Boolean,
) {
    val queueId = message.queueId ?: return
    val waiting = message.delivery == MessageDelivery.QUEUED || message.delivery == MessageDelivery.HELD
    val failure = queued.state.failure.takeIf { queued.state.failedId == queueId }
    if (!waiting && failure == null) return
    Column(horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        if (waiting) {
            val enabled = blockedReason == null && !isSending && queued.state.pendingId == null
            FlowRow(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.End)) {
                SecondaryActionButton(
                    label = "지우기",
                    onClick = { queued.onDelete(queueId) },
                    enabled = enabled,
                    modifier = Modifier.testTag("queued-delete-${message.messageId}"),
                )
                SecondaryActionButton(
                    label = "지금 보내기",
                    onClick = { queued.onSendNow(queueId) },
                    enabled = enabled,
                    modifier = Modifier.testTag("queued-send-${message.messageId}"),
                )
            }
        }
        (failure ?: blockedReason.takeIf { waiting })?.let {
            Text(
                text = it,
                style = MaterialTheme.typography.bodySmall,
                color = AgentFlowTokens.colors.fg3,
                modifier = Modifier.testTag("queued-reason-${message.messageId}"),
            )
        }
    }
}
