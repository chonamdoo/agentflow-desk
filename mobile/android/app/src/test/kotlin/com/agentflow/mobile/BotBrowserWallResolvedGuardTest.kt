package com.agentflow.mobile

import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.agui.AgUiStateReducer
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.model.BotBrowserActivityState
import com.agentflow.mobile.core.model.BotBrowserWallAlert
import com.agentflow.mobile.core.model.BotBrowserWallKind
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class BotBrowserWallResolvedGuardTest {
    private fun stateWithWall(botId: String = "bot-a", runId: String = "run-1") = AgUiStreamState(
        browserActivity = BotBrowserActivityState(
            botId = botId,
            activeWall = BotBrowserWallAlert(
                botId = botId,
                runId = runId,
                wallKind = BotBrowserWallKind.SIGN_IN,
                url = "https://example.com/login",
                origin = "https://example.com",
                siteEtld1 = "example.com",
                signal = "url:login",
                message = BotBrowserWallAlert.HEADLINE_KO,
            ),
        ),
    )

    @Test
    fun rejectsNullBlankAndNonStringBotIdWithoutClearingActiveWall() {
        val initial = stateWithWall()
        val malformed = listOf(
            buildJsonObject {
                put("botId", JsonNull)
                put("runId", JsonPrimitive("run-1"))
            },
            buildJsonObject {
                put("botId", JsonPrimitive(""))
                put("runId", JsonPrimitive("run-1"))
            },
            buildJsonObject {
                put("botId", JsonPrimitive("   "))
                put("runId", JsonPrimitive("run-1"))
            },
            buildJsonObject {
                put("botId", JsonPrimitive(123))
                put("runId", JsonPrimitive("run-1"))
            },
        )
        malformed.forEach { payload ->
            val next = AgUiStateReducer.reduce(
                initial,
                AgUiEvent.Custom(
                    name = "bot.browser.wall_resolved",
                    value = payload,
                    timestamp = 1_000L,
                ),
            )
            assertEquals("run-1", next.browserActivity.activeWall?.runId)
        }
    }

    @Test
    fun clearsActiveWallForValidTrimmedBotIdAndLegacyOmittedBotId() {
        val initial = stateWithWall()
        val clearedTrimmed = AgUiStateReducer.reduce(
            initial,
            AgUiEvent.Custom(
                name = "bot.browser.wall_resolved",
                value = buildJsonObject {
                    put("botId", JsonPrimitive("  bot-a  "))
                    put("runId", JsonPrimitive("run-1"))
                },
                timestamp = 2_000L,
            ),
        )
        assertNull(clearedTrimmed.browserActivity.activeWall)

        val clearedLegacy = AgUiStateReducer.reduce(
            initial,
            AgUiEvent.Custom(
                name = "bot.browser.wall_resolved",
                value = buildJsonObject {
                    put("runId", JsonPrimitive("run-1"))
                },
                timestamp = 3_000L,
            ),
        )
        assertNull(clearedLegacy.browserActivity.activeWall)
    }
}
