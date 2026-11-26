package com.agentflow.mobile.core.model

/** Text of the biometric prompt. It states what is being approved, using the server's amount when there is one. */
object ApprovalPromptText {
    fun subtitle(item: BotApprovalItem, scope: ApprovalScopeChoice): String {
        val summary = item.summary
        val tool = summary?.tool?.takeIf { it.isNotBlank() } ?: item.descriptor.toolName
        val target = summary?.target?.takeIf { it.isNotBlank() } ?: item.descriptor.target
        if (scope == ApprovalScopeChoice.REJECT) return "$tool → $target 거절"
        val amount = summary?.amount?.display?.takeIf { it.isNotBlank() }
        return when {
            amount != null && item.descriptor.actionClass == ActionClass.FINANCIAL -> "$amount 결제를 승인합니다"
            amount != null -> "$amount $tool 작업을 승인합니다"
            else -> "$tool → $target 승인"
        }
    }
}
