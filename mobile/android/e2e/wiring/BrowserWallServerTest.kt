package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.agui.AgUiEventParser
import com.agentflow.mobile.core.agui.AgUiSseClient
import com.agentflow.mobile.core.agui.AgUiStateReducer
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotBrowserActivityState
import com.agentflow.mobile.core.model.BotBrowserWallAlert
import com.agentflow.mobile.core.model.BotBrowserWallKind
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.ui.screens.BotBrowserActivityCard
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class BrowserWallServerTest : WiringServerCase() {
    @Test
    fun endingARealBrowserWallCompletesOrCancelsTheRunAndIsRefusedForReadonly() {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        val botId = call(
            "POST",
            "/api/bots",
            """{"slug":"wall-bot","displayName":"로그인 봇","kind":"specialist","role":"ops"}""",
        ).getValue("bot").jsonObject.text("botId")
        fun waitingRun(prompt: String) = call("POST", "/api/bots/$botId/runs", """{"prompt":"$prompt"}""").text("runId").also {
            sqlite("UPDATE bot_runs SET state = 'WAITING_HUMAN_WALL' WHERE run_id = '$it';")
        }
        var runId by mutableStateOf(waitingRun("로그인이 필요한 일"))
        fun runState() = sqlite("SELECT state FROM bot_runs WHERE run_id = '$runId';")

        val screenshots = MutableStateFlow<ImmutableMap<String, EvidenceViewModel.ImageState>>(persistentMapOf())
        fun wall(targetRunId: String) = BotBrowserWallAlert(
            botId = botId,
            runId = targetRunId,
            wallKind = BotBrowserWallKind.SIGN_IN,
            url = "https://example.com/login",
            origin = "https://example.com",
            siteEtld1 = "example.com",
            signal = "url:login",
            message = BotBrowserWallAlert.HEADLINE_KO,
        )
        var browserState by mutableStateOf(
            AgUiStreamState().let { initial ->
                AgUiStateReducer.reduce(
                    initial,
                    AgUiEventParser.parse(
                        """{"type":"bot.browser.wall","ts":"2026-11-27T01:00:00Z","payload":{"botId":"$botId","runId":"$runId","wallKind":"sign_in","url":"https://example.com/login","origin":"https://example.com","siteEtld1":"example.com","signal":"url:login","message":"${BotBrowserWallAlert.HEADLINE_KO}","at":"2026-11-27T01:00:00Z"}}""",
                    ),
                ).browserActivity
            },
        )
        val answers = mutableListOf<Boolean>()
        var device by mutableStateOf(staleReadonly)
        compose.setContent {
            AgentFlowTheme {
                BotBrowserActivityCard(
                    botId = botId,
                    activity = browserState,
                    dismissedWallKeys = persistentSetOf(),
                    screenshotsFlow = screenshots,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    isResolvingWall = false,
                    onLoadScreenshot = { _, _ -> },
                    onResolveWall = { action, run, _ ->
                        answers += runBlocking { device.browser.resolveWall(botId, action, run) }.isSuccess
                    },
                )
            }
        }
        compose.onNodeWithText("나중에").performClick()
        assertEquals("WAITING_HUMAN_WALL", runState())
        compose.onNodeWithTag("bot-browser-wall-postponed").performClick()
        compose.onNodeWithText("그만두기").performClick()
        await { answers == listOf(false) }
        assertEquals("WAITING_HUMAN_WALL", runState())

        compose.runOnIdle { device = owner }
        compose.onNodeWithText("그만두기").performClick()
        await { answers == listOf(false, true) }
        assertEquals("CANCELLED", runState())

        compose.runOnIdle {
            runId = waitingRun("로그인 화면까지만 볼 일")
            browserState = browserState.copy(activeWall = wall(runId))
        }
        compose.onNodeWithText("작업 끝내기").performClick()
        await { answers == listOf(false, true, true) }
        assertEquals("DONE", runState())

        assertEquals(false, runBlocking { owner.browser.resolveWall(botId, "finish", runId) }.isSuccess)
        compose.runOnIdle {
            browserState = AgUiStateReducer.reduce(
                AgUiStreamState(browserActivity = browserState),
                AgUiEventParser.parse(
                    """{"type":"bot.browser.step","ts":"2026-11-27T01:00:05Z","payload":{"botId":"$botId","runId":"$runId","stepId":"close-1","kind":"close","url":"about:blank","origin":"","status":"succeeded","summary":"human_wall_finish","at":"2026-11-27T01:00:05Z"}}""",
                ),
            ).browserActivity
        }
        compose.onNodeWithText(BotBrowserWallAlert.HEADLINE_KO).assertDoesNotExist()
    }

    @Test
    fun aWallEndedOnTheComputerLeavesThePhonesOpenState() {
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val botId = call(
            "POST",
            "/api/bots",
            """{"slug":"wall-desk-bot","displayName":"로그인 봇","kind":"specialist","role":"ops"}""",
        ).getValue("bot").jsonObject.text("botId")
        fun endedOnTheComputer(action: String): String {
            val runId = call("POST", "/api/bots/$botId/runs", """{"prompt":"로그인이 필요한 일 $action"}""").text("runId")
            sqlite("UPDATE bot_runs SET state = 'WAITING_HUMAN_WALL' WHERE run_id = '$runId';")
            call("POST", "/api/bots/$botId/browser/wall/resolve", """{"action":"$action","runId":"$runId"}""")
            return runId
        }
        val ended = listOf(endedOnTheComputer("finish"), endedOnTheComputer("abort"))

        val events = runBlocking {
            AgUiSseClient(OkHttpClient())
                .streamBot(baseUrl = phone.host.baseUrl, botId = botId, bearerToken = token, once = true)
                .toList()
        }.filterIsInstance<AgUiStreamSignal.EventReceived>()
            .map { it.event }
            .filterNot { it is AgUiEvent.StateSnapshot }

        fun wallAfter(runId: String): BotBrowserWallAlert? {
            val open = BotBrowserWallAlert(
                botId = botId,
                runId = runId,
                wallKind = BotBrowserWallKind.SIGN_IN,
                url = "https://example.com/login",
                origin = "https://example.com",
                siteEtld1 = "example.com",
                signal = "url:login",
                message = BotBrowserWallAlert.HEADLINE_KO,
            )
            val start = AgUiStreamState(browserActivity = BotBrowserActivityState(botId = botId, activeWall = open))
            return events.fold(start, AgUiStateReducer::reduce).browserActivity.activeWall
        }
        ended.forEach { assertNull(wallAfter(it)) }
        assertEquals("run-still-open", wallAfter("run-still-open")?.runId)
    }
}
