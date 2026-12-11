package com.agentflow.mobile

import com.agentflow.mobile.core.model.McpInstallSummary
import com.agentflow.mobile.domain.mvi.BotLiveReducer
import com.agentflow.mobile.domain.mvi.BotLiveUiIntent
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class McpMarketplaceMobileTest {
    @Test
    fun mcpInstallsLoadReadOnlyInReducer() {
        val initial = McpInstallSummary(
            installId = "github",
            titleKo = "GitHub",
            transport = "streamable-http",
            riskTier = "mutating_requires_approval",
            pinnedVersion = "https://api.githubcopilot.com/mcp/",
            enabled = true,
            targetBotIds = listOf("bot-1"),
            lastTestOk = true,
            lastToolCount = 4,
        )
        val loaded = BotLiveReducer.reduce(
            BotLiveUiState(),
            BotLiveUiIntent.McpInstallsLoaded(listOf(initial)),
        ).state
        assertEquals(1, loaded.mcpInstalls.size)
        assertTrue(loaded.mcpInstalls[0].isAttached("bot-1"))
        assertFalse(loaded.mcpInstalls[0].isAttached("bot-2"))
        assertEquals("정상 · 4도구", loaded.mcpInstalls[0].healthLabelKo)

        val failed = BotLiveReducer.reduce(
            loaded,
            BotLiveUiIntent.McpFailed("불러오기 실패"),
        ).state
        assertEquals("불러오기 실패", failed.mcpError)
    }
}
