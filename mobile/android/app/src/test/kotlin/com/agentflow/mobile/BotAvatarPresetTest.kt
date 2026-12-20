package com.agentflow.mobile

import com.agentflow.mobile.core.designsystem.components.WorkingBotSubject
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.network.dto.BotDto
import com.agentflow.mobile.data.mapper.DeskMappers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class BotAvatarPresetTest {
    @Test
    fun serverPresetSurvivesMappingAndStatusChanges() {
        for (index in 0..15) {
            val seed = "preset:$index"
            val bot = DeskMappers.mapBot(BotDto(botId = "same-bot", avatarSeed = seed))
            for (stopped in listOf(false, true)) {
                val row = DeskMappers.mapThreadBots(listOf(bot), emptyList(), stopped).single()
                assertEquals(seed, row.identitySeed)
                assertEquals(index, BotIdentity.of(row.identitySeed).preset)
                assertEquals(index, WorkingBotSubject.fromSeed(row.displayName, row.identitySeed).preset)
            }
        }
    }

    @Test
    fun onlyCanonicalSeedsUseTheProfileSheet() {
        for (seed in listOf("preset:16", "preset:01", "preset:-1", "preset: 1", "preset:+1", "img:0", "bot")) {
            assertNull(BotIdentity.of(seed).preset)
        }
        val bot = DeskMappers.mapBot(BotDto(botId = "legacy"))
        assertEquals("legacy", DeskMappers.mapThreadBots(listOf(bot), emptyList(), false).single().identitySeed)
    }
}
