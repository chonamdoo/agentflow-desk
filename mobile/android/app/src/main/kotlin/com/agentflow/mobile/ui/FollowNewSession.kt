package com.agentflow.mobile.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.navigation3.runtime.NavKey
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.viewmodel.ProjectSessionUiState

@Composable
internal fun FollowNewSession(
    state: ProjectSessionUiState,
    shownSessionId: String,
    backStack: MutableList<NavKey>,
    onMoved: () -> Unit,
) {
    val next = state.followSessionId
    LaunchedEffect(shownSessionId, next) {
        if (next != null && state.sessionId == shownSessionId &&
            backStack.replaceProjectSession(shownSessionId, next, state.projectName)
        ) {
            onMoved()
        }
    }
}

internal fun MutableList<NavKey>.replaceProjectSession(from: String, to: String, projectName: String): Boolean {
    val top = lastOrNull() as? AppDestination.ProjectSession ?: return false
    if (top.sessionId != from) return false
    this[lastIndex] = AppDestination.ProjectSession(to, projectName.ifBlank { top.projectName })
    return true
}
