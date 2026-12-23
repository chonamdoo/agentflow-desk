package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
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
): ImmutableList<CompletionCheck> {
    val source = LocalComposerUsage.current ?: return checks
    val scope = ComposerUsageScope(source.hostId, source.baseUrl, source.pairedAt, sessionId)
    val returned = checks.filter { it.autoTurnIds.isNotEmpty() }
    val asks = sessionId.isNotEmpty() && returned.size == 1
    var usage by remember(scope) { mutableStateOf<CompletionCheckUsage?>(null) }
    var answered by remember(scope) { mutableStateOf<List<CompletionCheck>?>(null) }
    LaunchedEffect(scope, returned) {
        if (asks) {
            usage = source.readChecks(sessionId).getOrNull()
            answered = returned
        }
    }
    val isLoading = asks && answered != returned
    return remember(checks, usage, isLoading) { checks.withUsage(usage, isLoading) }
}
