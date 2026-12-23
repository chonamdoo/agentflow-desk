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
    var usage by remember(scope) { mutableStateOf<CompletionCheckUsage?>(null) }
    LaunchedEffect(scope, returned) {
        if (sessionId.isNotEmpty() && returned.size == 1) usage = source.readChecks(sessionId).getOrNull()
    }
    return remember(checks, usage) { checks.withUsage(usage) }
}
