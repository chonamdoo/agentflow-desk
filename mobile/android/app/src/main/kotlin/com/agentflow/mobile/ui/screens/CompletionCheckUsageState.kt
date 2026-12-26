package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import com.agentflow.mobile.core.model.CompletionCheck
import com.agentflow.mobile.core.model.CompletionCheckUsage
import com.agentflow.mobile.core.model.withUsage
import com.agentflow.mobile.ui.components.ComposerUsageScope
import com.agentflow.mobile.ui.components.LocalComposerUsage
import kotlinx.collections.immutable.ImmutableList

@Composable
internal fun completionChecksWithUsage(
    sessionId: String,
    checks: ImmutableList<CompletionCheck>,
    reloadCount: Int,
    isPartialHistory: Boolean = false,
): ImmutableList<CompletionCheck> {
    val source = LocalComposerUsage.current ?: return checks
    val scope = ComposerUsageScope(source.hostId, source.baseUrl, source.pairedAt, sessionId)
    val returned = checks.filter { it.autoTurnIds.isNotEmpty() }
    val asks = !isPartialHistory && sessionId.isNotEmpty() && returned.size == 1
    var read by remember(scope) { mutableStateOf<Result<CompletionCheckUsage?>?>(null) }
    var answered by remember(scope) { mutableStateOf<List<CompletionCheck>?>(null) }
    var attempt by remember(scope) { mutableIntStateOf(0) }
    LaunchedEffect(scope, reloadCount) {
        if (read?.isFailure == true) {
            read = null
            answered = null
            attempt++
        }
    }
    LaunchedEffect(scope, returned, attempt, isPartialHistory) {
        if (asks) {
            read = source.readChecks(sessionId)
            answered = returned
        }
    }
    val isLoading = asks && answered != returned
    return remember(checks, read, isLoading, isPartialHistory) {
        val failure = read?.exceptionOrNull()?.let(::completionCheckUsageFailureText)
        checks.withUsage(read?.getOrNull(), isLoading, failure, isPartialHistory)
    }
}
