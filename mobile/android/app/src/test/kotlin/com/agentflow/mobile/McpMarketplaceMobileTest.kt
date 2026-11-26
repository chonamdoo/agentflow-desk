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
    fun mcpInstallsLoadAndTogglePerBotInReducer() {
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

        val starting = BotLiveReducer.reduce(
            loaded,
            BotLiveUiIntent.McpToggleStarted("github"),
        ).state
        assertTrue("github" in starting.mcpBusyInstallIds)

        val updated = initial.copy(targetBotIds = listOf("bot-1", "bot-2"))
        val finished = BotLiveReducer.reduce(
            starting,
            BotLiveUiIntent.McpToggled(updated),
        ).state
        assertFalse("github" in finished.mcpBusyInstallIds)
        assertTrue(finished.mcpInstalls[0].isAttached("bot-2"))
    }
}
