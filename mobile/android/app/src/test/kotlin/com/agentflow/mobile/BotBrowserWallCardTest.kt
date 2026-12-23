package com.agentflow.mobile

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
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
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1200dp-xhdpi")
class BotBrowserWallCardTest {
    @get:Rule
    val compose = createComposeRule()

    private val sent = mutableListOf<Pair<String, String?>>()
    private val wall = BotBrowserWallAlert(
        botId = "bot-1",
        runId = "run-1",
        wallKind = BotBrowserWallKind.SIGN_IN,
        url = "https://example.com/login",
        origin = "https://example.com",
        siteEtld1 = "example.com",
        signal = "url:login",
        message = BotBrowserWallAlert.HEADLINE_KO,
    )
    private val screenshots = MutableStateFlow<ImmutableMap<String, EvidenceViewModel.ImageState>>(persistentMapOf())

    @Composable
    private fun Card(scope: MobileScope, shown: BotBrowserWallAlert) = AgentFlowTheme {
        BotBrowserActivityCard(
            botId = "bot-1",
            activity = BotBrowserActivityState(botId = "bot-1", activeWall = shown),
            dismissedWallKeys = persistentSetOf(),
            screenshotsFlow = screenshots,
            scope = scope.wire,
            estopActive = false,
            hostMode = HostMode.NORMAL,
            isResolvingWall = false,
            onLoadScreenshot = { _, _ -> },
            onResolveWall = { action, runId, _ -> sent += action to runId },
        )
    }

    private fun show(scope: MobileScope) = compose.setContent { Card(scope, wall) }

    @Test
    fun aNewWallThatArrivedOffScreenIsNotShownAsPostponed() {
        var shown by mutableStateOf(wall)
        var onScreen by mutableStateOf(true)
        compose.setContent {
            val holder = rememberSaveableStateHolder()
            if (onScreen) holder.SaveableStateProvider("card") { Card(MobileScope.MOBILE_STANDARD, shown) }
        }
        compose.onNodeWithText("나중에").performClick()
        compose.runOnIdle { onScreen = false }
        compose.runOnIdle { onScreen = true }
        compose.onNodeWithTag("bot-browser-wall-postponed").assertExists()

        compose.runOnIdle { onScreen = false }
        compose.runOnIdle {
            shown = wall.copy(runId = "run-2")
            onScreen = true
        }
        compose.onNodeWithTag("bot-browser-wall-postponed").assertDoesNotExist()
        compose.onNodeWithText("작업 끝내기").performClick()
        assertEquals(listOf<Pair<String, String?>>("finish" to "run-2"), sent)
    }

    @Test
    fun laterFoldsTheCardWithoutARequestAndTheRowOpensItAgain() {
        show(MobileScope.MOBILE_STANDARD)
        compose.onNodeWithText("나중에").performClick()
        compose.onNodeWithText(BotBrowserWallAlert.HEADLINE_KO).assertDoesNotExist()
        compose.onNodeWithText("확인 필요").assertExists()
        assertTrue(sent.isEmpty())

        compose.onNodeWithTag("bot-browser-wall-postponed").performClick()
        compose.onNodeWithText(BotBrowserWallAlert.HEADLINE_KO).assertExists()
        assertTrue(sent.isEmpty())
    }

    @Test
    fun theStatusStaysOnOneLineOnTheNarrowestPhone() {
        show(MobileScope.MOBILE_STANDARD)
        val heights = compose.onAllNodesWithText("확인 필요").fetchSemanticsNodes().map { it.size.height }
        assertEquals(2, heights.size)
        assertEquals(heights[1], heights[0])
    }

    @Test
    fun finishingRecordsTheRunAsDone() {
        show(MobileScope.MOBILE_STANDARD)
        compose.onNodeWithText("작업 끝내기").performClick()
        assertEquals(listOf<Pair<String, String?>>("finish" to "run-1"), sent)
    }

    @Test
    fun givingUpCancelsTheRunInsteadOfRecordingItAsDone() {
        show(MobileScope.MOBILE_STANDARD)
        compose.onNodeWithText("로그인한 뒤 이 일을 이어서 하는 기능은 없어요", substring = true).assertExists()
        compose.onNodeWithText("그만두기").performClick()
        assertEquals(listOf<Pair<String, String?>>("abort" to "run-1"), sent)
    }

    @Test
    fun aReadonlyPhoneCanFoldTheCardButNotEndTheRun() {
        show(MobileScope.MOBILE_READONLY)
        compose.onNodeWithText("작업 끝내기").assertDoesNotExist()
        compose.onNodeWithText("그만두기").assertDoesNotExist()
        compose.onNodeWithText("나중에").performClick()
        compose.onNodeWithTag("bot-browser-wall-postponed").assertExists()
        assertTrue(sent.isEmpty())
    }
}
