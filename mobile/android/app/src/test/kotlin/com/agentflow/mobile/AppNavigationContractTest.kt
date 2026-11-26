package com.agentflow.mobile

import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.TopLevelTab
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Test

class AppNavigationContractTest {

    @Test
    fun serializesTypedNavigation3KeysRoundTrip() {
        val keys: List<AppDestination> = listOf(
            AppDestination.BotThread(botId = "bot-research"),
            AppDestination.EvidenceDetail(runId = "run_40a1"),
            AppDestination.Approval(approvalId = "appr-1"),
            AppDestination.Board,
            AppDestination.GlobalHalt,
        )
        keys.forEach { key ->
            val encoded = Json.encodeToString(AppDestination.serializer(), key)
            assertEquals(key, Json.decodeFromString(AppDestination.serializer(), encoded))
        }
    }

    @Test
    fun hasExactlyFourTabsInDesignOrder() {
        assertEquals(listOf("보드", "브리핑", "스레드", "증거"), TopLevelTab.entries.map { it.labelKo })
        assertEquals(
            listOf(AppDestination.Board, AppDestination.Briefing, AppDestination.Threads, AppDestination.Evidence),
            TopLevelTab.entries.map { it.destination },
        )
    }
}
