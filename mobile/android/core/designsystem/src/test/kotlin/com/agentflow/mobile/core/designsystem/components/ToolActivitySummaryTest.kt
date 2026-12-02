package com.agentflow.mobile.core.designsystem.components

import com.agentflow.mobile.core.model.BotToolActivity
import com.agentflow.mobile.core.model.BotToolActivityKind
import org.junit.Assert.assertEquals
import org.junit.Test

class ToolActivitySummaryTest {

    @Test
    fun dropsEmptyInitDuplicatesAndAggregatesRepeatedTools() {
        val raw = listOf(
            BotToolActivity(BotToolActivityKind.TOOL, "Glob", ""),
            BotToolActivity(BotToolActivityKind.TOOL, "Grep", ""),
            BotToolActivity(BotToolActivityKind.TOOL, "Read", ""),
            BotToolActivity(BotToolActivityKind.TOOL, "Glob", "docs/*.md"),
            BotToolActivity(BotToolActivityKind.TOOL, "Glob", "server-rs/**/*.rs"),
            BotToolActivity(BotToolActivityKind.TOOL, "Grep", "TODO"),
            BotToolActivity(BotToolActivityKind.TOOL, "Read", "README.md"),
            BotToolActivity(BotToolActivityKind.TOOL, "Read", "AGENTS.md"),
            BotToolActivity(BotToolActivityKind.TOOL, "Read", "REVIEW.md"),
            BotToolActivity(BotToolActivityKind.SKILL, "qa-summary", "활성 스킬"),
        )
        val summarized = summarizeToolActivities(raw)
        assertEquals(
            listOf("도구 · Glob ×2", "도구 · Grep", "도구 · Read ×3", "스킬 · qa-summary"),
            summarized.map { it.labelKo },
        )
    }
}
