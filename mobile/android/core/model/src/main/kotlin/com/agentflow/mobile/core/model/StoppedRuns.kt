package com.agentflow.mobile.core.model

import kotlinx.serialization.Serializable

@Serializable
data class StoppedRunTarget(val botId: String, val runId: String)

val BotApprovalItem.stoppedRunTarget: StoppedRunTarget?
    get() = if (stoppedRun) StoppedRunTarget(botId, runId) else null

val BotApprovalItem.isStoppedRunWithoutRecord: Boolean
    get() = stoppedRun && approvalId.startsWith("needs_you:")
