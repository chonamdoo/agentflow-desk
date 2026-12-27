package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.ui.components.ChatFocus
import com.agentflow.mobile.viewmodel.ProjectSessionUiState

internal fun searchHitFocus(
    state: ProjectSessionUiState,
    itemId: String?,
    indicatorShown: Boolean,
    approvalsAtEndShown: Boolean = false,
    secretRequestsShown: Boolean = false,
    transcript: List<SessionTranscriptRow>? = null,
): ChatFocus? {
    if (itemId == null) return null
    val itemsBelow = if (transcript != null) {
        val index = transcript.indexOfFirst { it.messageIndex != null && it.key == itemId }
        if (index < 0) return null
        transcript.size - 1 - index
    } else {
        val index = state.messages.indexOfFirst { it.messageId == itemId }
        if (index < 0) return null
        state.messages.size - 1 - index
    }
    val todoShown = state.activeTodoPlan != null || state.reportedTodo?.todos?.isNotEmpty() == true
    val extraBelow = (if (todoShown) 1 else 0) +
        (if (approvalsAtEndShown) 1 else 0) +
        (if (secretRequestsShown) 1 else 0) +
        (if (indicatorShown) 1 else 0) + 1
    return ChatFocus(itemId, itemsBelow + extraBelow)
}

internal fun searchHitMissing(state: ProjectSessionUiState, itemId: String?): Boolean =
    itemId != null &&
        !state.isLoading &&
        !state.awaitingRefresh &&
        state.errorMessage == null &&
        state.messages.none { it.messageId == itemId }

@Composable
internal fun SearchWindowLine(text: String) {
    Text(
        text = text,
        style = MaterialTheme.typography.bodySmall,
        color = AgentFlowTokens.colors.fg3,
        textAlign = TextAlign.Center,
        modifier = Modifier.fillMaxWidth(),
    )
}
