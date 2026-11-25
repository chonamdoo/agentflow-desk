package com.agentflow.mobile

import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.TopLevelTab
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class AppNavigationContractTest {

    @Test
    fun serializesTypedNavigation3KeysRoundTrip() {
        val botKey: AppDestination = AppDestination.BotLiveRun(botId = "bot-research")
        val encoded = Json.encodeToString(AppDestination.serializer(), botKey)
        val decoded = Json.decodeFromString(AppDestination.serializer(), encoded)
        assertEquals(botKey, decoded)

        val diffKey: AppDestination = AppDestination.RunDiff(sessionId = "run_40a1")
        val decodedDiff = Json.decodeFromString(
            AppDestination.serializer(),
            Json.encodeToString(AppDestination.serializer(), diffKey),
        )
        assertEquals(diffKey, decodedDiff)
    }

    @Test
    fun exposesAllFivePrimaryMobileTabs() {
        assertEquals(5, TopLevelTab.entries.size)
        assertTrue(TopLevelTab.entries.any { it.destination == AppDestination.Home })
        assertTrue(TopLevelTab.entries.any { it.destination == AppDestination.Inbox })
        assertTrue(TopLevelTab.entries.any { it.destination == AppDestination.Bots })
        assertTrue(TopLevelTab.entries.any { it.destination == AppDestination.Projects })
        assertTrue(TopLevelTab.entries.any { it.destination == AppDestination.Connection })
    }
}
