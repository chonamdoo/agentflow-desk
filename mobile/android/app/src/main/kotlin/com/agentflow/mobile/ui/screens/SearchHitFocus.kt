package com.agentflow.mobile.ui.screens

import com.agentflow.mobile.ui.components.ChatFocus
import com.agentflow.mobile.viewmodel.ProjectSessionUiState

internal fun searchHitFocus(state: ProjectSessionUiState, itemId: String?, indicatorShown: Boolean): ChatFocus? {
    if (itemId == null) return null
    val index = state.messages.indexOfFirst { it.messageId == itemId }
    if (index < 0) return null
    val messagesBelow = state.messages.size - 1 - index
    return ChatFocus(itemId, messagesBelow + (if (indicatorShown) 1 else 0) + 1)
}

internal fun searchHitMissing(state: ProjectSessionUiState, itemId: String?): Boolean =
    itemId != null &&
        !state.isLoading &&
        !state.awaitingRefresh &&
        state.errorMessage == null &&
        state.messages.none { it.messageId == itemId }
