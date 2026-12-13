package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.ThreadBot
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.formatUserFacingNetworkError
import com.agentflow.mobile.domain.mvi.formatUserFacingUnreachableBody
import com.agentflow.mobile.ui.components.tabTopBarMinHeight
import com.agentflow.mobile.ui.screens.BoardHeader
import com.agentflow.mobile.ui.screens.BoardScreen
import com.agentflow.mobile.ui.screens.SearchInput
import com.agentflow.mobile.ui.screens.ThreadsScreen
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class FourTabShellPolishTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun topBarResponsiveHeightMatchesMobileHtmlBreakpointAndBoardHeaderDeduplicatesSettings() {
        assertEquals(62.dp, tabTopBarMinHeight(screenWidthDp = 360, screenHeightDp = 740))
        assertEquals(62.dp, tabTopBarMinHeight(screenWidthDp = 390, screenHeightDp = 740))
        assertEquals(74.dp, tabTopBarMinHeight(screenWidthDp = 390, screenHeightDp = 844))
        assertEquals(74.dp, tabTopBarMinHeight(screenWidthDp = 800, screenHeightDp = 740))

        var dark by mutableStateOf(true)
        var query by mutableStateOf("")
        composeRule.setContent {
            AgentFlowTheme(darkTheme = dark) {
                Column(modifier = Modifier.width(360.dp).height(740.dp)) {
                    BoardHeader(
                        unreadCount = 2,
                        estopActive = false,
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        title = "확인 2",
                    )
                    SearchInput(
                        label = "프로젝트 · 대화 이름 검색",
                        query = query,
                        onChange = { query = it },
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            dark = isDark
            query = ""
            composeRule.waitForIdle()

            val topBar = composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue("Top bar height >= 62dp (isDark=$isDark)", (topBar.bottom - topBar.top).value >= 61.5f)
            composeRule.onNodeWithText("확인 2").assertIsDisplayed()
            composeRule.onAllNodesWithContentDescription("설정").assertCountEquals(1)
            val settingsBounds = composeRule.onNodeWithContentDescription("설정").assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue("Settings touch target >= 44dp", (settingsBounds.right - settingsBounds.left).value >= 44f)
            assertTrue("Settings touch target height >= 44dp", (settingsBounds.bottom - settingsBounds.top).value >= 44f)

            val searchBounds = composeRule.onNodeWithContentDescription("프로젝트 · 대화 이름 검색")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            assertTrue("SearchInput height >= 48dp (isDark=$isDark)", (searchBounds.bottom - searchBounds.top).value >= 47.5f)
            composeRule.onAllNodesWithText("지우기").assertCountEquals(0)

            query = "로그인"
            composeRule.waitForIdle()
            val clearBounds = composeRule.onNodeWithText("지우기").assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue("Clear button width >= 44dp (isDark=$isDark)", (clearBounds.right - clearBounds.left).value >= 44f)
            assertTrue("Clear button height >= 44dp (isDark=$isDark)", (clearBounds.bottom - clearBounds.top).value >= 44f)
            composeRule.onNodeWithText("지우기").performClick()
            composeRule.waitForIdle()
            assertEquals("", query)
        }
    }

    @Test
    fun botsTabPrioritizesPersonalBotsAndGroupsAboveAdminCards() {
        val bots = persistentListOf(
            ThreadBot(
                botId = "bot-qa",
                displayName = "QA 봇",
                subtitle = "assistant",
                cardState = CardState.IDLE,
                characterState = BotCharacterState.IDLE,
                pendingCount = 0,
            ),
            ThreadBot(
                botId = "bot-review",
                displayName = "리뷰 봇",
                subtitle = "assistant",
                cardState = CardState.IDLE,
                characterState = BotCharacterState.IDLE,
                pendingCount = 0,
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    ThreadsScreen(
                        bots = bots,
                        rooms = persistentListOf(),
                        connected = true,
                        onOpenBot = {},
                    )
                }
            }
        }

        val topBar = composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
        val personalSection = composeRule.onNodeWithText("개인 봇").assertIsDisplayed().getUnclippedBoundsInRoot()
        val qaBot = composeRule.onNodeWithText("QA 봇").assertIsDisplayed().getUnclippedBoundsInRoot()
        val reviewBot = composeRule.onNodeWithText("리뷰 봇").assertIsDisplayed().getUnclippedBoundsInRoot()
        val groupSection = composeRule.onNodeWithText("그룹 대화").assertIsDisplayed().getUnclippedBoundsInRoot()

        assertTrue("Personal bots section sits right below top bar", personalSection.top.value >= topBar.bottom.value)
        assertTrue("QA bot appears above review bot", qaBot.top.value < reviewBot.top.value)
        assertTrue("Review bot sits well above 640dp dock zone", reviewBot.bottom.value <= 640f)
        assertTrue("Group rooms follow personal bots", groupSection.top.value >= reviewBot.bottom.value)

        composeRule.onNode(hasScrollAction()).performScrollToNode(hasText("운영 · 관리"))
        composeRule.onNodeWithText("운영 · 관리").assertIsDisplayed()
        composeRule.onNode(hasScrollAction()).performScrollToNode(hasText("예약 스케줄"))
        composeRule.onNodeWithText("예약 스케줄").assertIsDisplayed()
    }

    @Test
    fun formatsRawEnglishNetworkExceptionsIntoKoreanRecoveryCopyAndPreservesAuthAndServerErrors() {
        val expectedKo = "호스트에 연결할 수 없습니다. 데스크톱 상태를 확인한 뒤 다시 시도해 주세요."
        val rawSamples = listOf(
            "unexpected end of stream on http://127.0.0.1:19133/...",
            "Failed to connect to /127.0.0.1:19133",
            "Socket closed",
            "No route to host",
            "ECONNREFUSED",
            "EHOSTUNREACH",
            "ENETUNREACH",
            "Socket timeout while reading",
        )
        for (raw in rawSamples) {
            val formatted = formatUserFacingNetworkError(raw)
            assertEquals(expectedKo, formatted)
            assertFalse(formatted.contains(raw, ignoreCase = true))
            assertEquals(expectedKo, formatUserFacingUnreachableBody(raw))
        }

        assertEquals("권한이 부족합니다.", formatUserFacingNetworkError("권한이 부족합니다."))
        assertEquals(
            "서버 내부 오류 (500)\n데스크톱이 켜져 있는지 확인하거나 기기를 다시 연결하세요.",
            formatUserFacingUnreachableBody("서버 내부 오류 (500)"),
        )

        val host = HostProfile(
            id = "h1",
            displayName = "Studio Mac",
            baseUrl = "http://127.0.0.1:19133",
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = "mobile:standard",
        )
        val authExpired = HomeContentState.from(
            HomeUiState(activeHost = host, authExpired = true, errorMessage = "401 Unauthorized — 기기 인증 만료"),
        )
        assertTrue(authExpired is HomeContentState.AuthExpired)
        assertEquals("401 Unauthorized — 기기 인증 만료", (authExpired as HomeContentState.AuthExpired).message)

        val forbidden = HomeContentState.from(
            HomeUiState(activeHost = host, errorMessage = "403 Forbidden — 읽기 전용 권한입니다."),
        )
        assertTrue(forbidden is HomeContentState.Unreachable)
        assertEquals("403 Forbidden — 읽기 전용 권한입니다.", (forbidden as HomeContentState.Unreachable).message)

        val serverError = HomeContentState.from(
            HomeUiState(activeHost = host, errorMessage = "HTTP 500 Internal Server Error"),
        )
        assertTrue(serverError is HomeContentState.Unreachable)
        assertEquals("HTTP 500 Internal Server Error", (serverError as HomeContentState.Unreachable).message)

        val unreachable = HomeContentState.from(
            HomeUiState(activeHost = host, errorMessage = rawSamples.first()),
        )
        assertTrue(unreachable is HomeContentState.Unreachable)
        assertEquals(expectedKo, (unreachable as HomeContentState.Unreachable).message)

        val failedBriefing = BriefingReducer.failed(BriefingUiState(), rawSamples.first(), connectionLost = true)
        assertEquals(expectedKo, failedBriefing.resultMessage)
    }

    @Test
    fun boardAndThreadsScreensLocalizeRawOfflineErrorsWithoutDuplicatingGuidance() {
        val rawSocket = "unexpected end of stream on http://127.0.0.1:19133/api/snapshot"
        val expectedKo = "호스트에 연결할 수 없습니다. 데스크톱 상태를 확인한 뒤 다시 시도해 주세요."
        val host = HostProfile(
            id = "h1",
            displayName = "Studio Mac",
            baseUrl = "http://127.0.0.1:19133",
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = "mobile:standard",
        )
        val emptySnapshot = DeskSnapshot(
            serverVersion = "0.7.14",
            generatedAt = "2026-12-13T00:00:00Z",
            estop = EstopState(active = false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = "sess-orch-1",
        )
        var mode by mutableStateOf("board-offline")

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    when (mode) {
                        "board-offline" -> BoardScreen(
                            state = HomeUiState(activeHost = host, snapshot = null, errorMessage = rawSocket),
                            unreadCount = 0,
                            estopActive = false,
                            nowMs = 1_734_000_000_000L,
                            onSelectFilter = {},
                            onOpenSettings = {},
                            onOpenNotifications = {},
                            onOpenHalt = {},
                            onOpenCard = {},
                            onRetry = {},
                            onOpenPairing = {},
                        )
                        "board-stale" -> BoardScreen(
                            state = HomeUiState(activeHost = host, snapshot = emptySnapshot, errorMessage = rawSocket),
                            unreadCount = 0,
                            estopActive = false,
                            nowMs = 1_734_000_000_000L,
                            onSelectFilter = {},
                            onOpenSettings = {},
                            onOpenNotifications = {},
                            onOpenHalt = {},
                            onOpenCard = {},
                            onRetry = {},
                            onOpenPairing = {},
                        )
                        else -> ThreadsScreen(
                            bots = persistentListOf(),
                            rooms = persistentListOf(),
                            connected = true,
                            errorMessage = rawSocket,
                            onOpenBot = {},
                        )
                    }
                }
            }
        }

        for (step in listOf("board-offline", "board-stale", "threads-offline")) {
            mode = step
            composeRule.waitForIdle()
            composeRule.onNodeWithText(expectedKo).assertIsDisplayed()
            composeRule.onAllNodesWithText(rawSocket, substring = true).assertCountEquals(0)
        }
    }
}
