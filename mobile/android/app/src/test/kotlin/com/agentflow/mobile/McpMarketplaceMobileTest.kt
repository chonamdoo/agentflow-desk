package com.agentflow.mobile

import com.agentflow.mobile.core.model.McpInstallSummary
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.BotLiveReducer
import com.agentflow.mobile.domain.mvi.BotLiveUiIntent
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class McpMarketplaceMobileTest {
    @Test
    fun mcpInstallsLoadReadOnlyAndDistinguishAttachmentInReducer() {
        val attached = McpInstallSummary(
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
        val otherBotOnly = McpInstallSummary(
            installId = "slack",
            titleKo = "Slack",
            transport = "streamable-http",
            riskTier = "read_only",
            pinnedVersion = "https://mcp.slack.test/",
            enabled = true,
            targetBotIds = listOf("bot-2"),
            lastTestOk = true,
            lastToolCount = 3,
        )
        val disabled = McpInstallSummary(
            installId = "postgres",
            titleKo = "PostgreSQL",
            transport = "stdio",
            riskTier = "read_only",
            pinnedVersion = "1.0.0",
            enabled = false,
            targetBotIds = listOf("bot-1"),
            lastTestOk = true,
            lastToolCount = 2,
        )
        val loaded = BotLiveReducer.reduce(
            BotLiveUiState(),
            BotLiveUiIntent.McpInstallsLoaded(listOf(attached, otherBotOnly, disabled)),
        ).state
        assertEquals(3, loaded.mcpInstalls.size)
        assertTrue(loaded.mcpInstalls[0].isAttached("bot-1"))
        assertEquals("연결됨", loaded.mcpInstalls[0].attachmentLabelKo("bot-1"))
        assertEquals(StatusTone.DONE, loaded.mcpInstalls[0].attachmentTone("bot-1"))
        assertEquals("streamable-http · 정상 · 4도구", loaded.mcpInstalls[0].botStatusDetailKo("bot-1"))

        assertFalse(loaded.mcpInstalls[1].isAttached("bot-1"))
        assertEquals("연결 안 됨", loaded.mcpInstalls[1].attachmentLabelKo("bot-1"))
        assertEquals(StatusTone.IDLE, loaded.mcpInstalls[1].attachmentTone("bot-1"))
        assertEquals("streamable-http · 이 봇에 연결 안 됨", loaded.mcpInstalls[1].botStatusDetailKo("bot-1"))

        assertFalse(loaded.mcpInstalls[2].isAttached("bot-1"))
        assertEquals("연결 안 됨", loaded.mcpInstalls[2].attachmentLabelKo("bot-1"))
        assertEquals(StatusTone.IDLE, loaded.mcpInstalls[2].attachmentTone("bot-1"))
        assertEquals("stdio · 비활성", loaded.mcpInstalls[2].botStatusDetailKo("bot-1"))

        val starting = BotLiveReducer.reduce(
            loaded,
            BotLiveUiIntent.McpToggleStarted("github"),
        ).state
        assertTrue("github" in starting.mcpBusyInstallIds)

        val updated = attached.copy(targetBotIds = listOf("bot-1", "bot-2"))
        val finished = BotLiveReducer.reduce(
            starting,
            BotLiveUiIntent.McpToggled(updated),
        ).state
        assertFalse("github" in finished.mcpBusyInstallIds)
        assertTrue(finished.mcpInstalls[0].isAttached("bot-2"))

        val failed = BotLiveReducer.reduce(
            finished,
            BotLiveUiIntent.McpFailed("불러오기 실패"),
        ).state
        assertEquals("불러오기 실패", failed.mcpError)
    }
}
