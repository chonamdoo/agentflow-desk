package com.agentflow.mobile.core.designsystem.theme

enum class AgentFlowMobileDepth {
    ROOT, BOT_DIRECTORY, PROJECT_DETAIL, TASK, SHEET;

    fun showsTabs(wide: Boolean): Boolean = when (this) {
        ROOT -> true
        BOT_DIRECTORY -> wide
        PROJECT_DETAIL -> wide
        TASK -> false
        SHEET -> false
    }
}
