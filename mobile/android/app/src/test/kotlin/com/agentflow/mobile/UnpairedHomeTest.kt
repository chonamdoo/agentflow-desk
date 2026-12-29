package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.screens.BriefingScreen
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class UnpairedHomeTest {
    @get:Rule
    val compose = createComposeRule()

    private var home by mutableStateOf(HomeUiState())
    private var state by mutableStateOf(BriefingUiState())
    private var stopped by mutableStateOf(false)
    private val actions = mutableListOf<String>()

    private fun render(dark: Boolean) {
        compose.setContent {
            AgentFlowTheme(darkTheme = dark) {
                BriefingScreen(
                    home = home,
                    state = state,
                    unreadCount = 0,
                    pendingConfirmCount = 0,
                    estopActive = stopped,
                    nowMs = 0L,
                    onEdit = { state = BriefingReducer.edit(state, it) },
                    onSend = { actions.add("send") },
                    onRetry = { actions.add("retry") },
                    onOpenSettings = { actions.add("settings") },
                    onOpenNotifications = { actions.add("notifications") },
                    onOpenHalt = { actions.add("halt") },
                    onOpenPairing = { actions.add("pair") },
                    onOpenApprovals = { actions.add("approvals") },
                    onOpenBots = { actions.add("bots") },
                )
            }
        }
    }

    private fun assertGuide() {
        compose.onNodeWithText("연결 안 됨").assertIsDisplayed().assertHasNoClickAction()
        compose.onNodeWithText("작업할 Mac을 연결하세요").assertIsDisplayed()
        compose.onNodeWithText("요청은 연결한 Mac에서 실행됩니다.").assertIsDisplayed()
        compose.onNodeWithText("기기 연결").assertIsDisplayed().assertHasClickAction().assertHeightIsAtLeast(48.dp)
        compose.onAllNodesWithText("기기 연결", substring = true).assertCountEquals(1)
        compose.onNodeWithText("내 봇과 그룹").assertIsDisplayed().assertHeightIsAtLeast(48.dp)
        compose.onNodeWithTag("home-status-pill").assertDoesNotExist()
        compose.onNodeWithTag("home-welcome-header").assertDoesNotExist()
        compose.onNodeWithText("무엇을 도와드릴까요?").assertDoesNotExist()
        compose.onNodeWithTag("home-drawer-button").assertHasClickAction()
    }

    @Test
    fun onePairActionKeepsBotsAndEditableDraftWithoutSending() {
        render(dark = false)
        assertGuide()
        compose.onNodeWithText("연결한 뒤에 보낼 수 있어요.").assertIsDisplayed()
        compose.onNodeWithText("내 봇과 그룹").performClick()
        val field = compose.onNodeWithTag("composer-input")
        field.performClick().performTextInput("연결 전 메모")
        field.assertIsFocused().assertTextContains("연결 전 메모")
        compose.onNodeWithTag("composer-primary-action").assertIsNotEnabled().assertHasNoClickAction()
        compose.onNodeWithText("기기를 연결하면 작성 중인 내용이 지워져요.", substring = true).assertIsDisplayed()
        compose.onNodeWithText("기기 연결").performClick()
        compose.runOnIdle {
            assertEquals("연결 전 메모", state.input)
            assertEquals(listOf("bots", "pair"), actions)
        }
    }

    @Test
    fun haltAndConversationNeverLoseTopAction() {
        render(dark = true)
        assertGuide()
        compose.runOnIdle { stopped = true }
        compose.onNodeWithText("작업할 Mac을 연결하세요").assertDoesNotExist()
        compose.onNodeWithTag("home-status-pill").performClick()
        compose.runOnIdle {
            stopped = false
            state = state.copy(pendingPrompt = "대기 중")
        }
        compose.onNodeWithText("작업할 Mac을 연결하세요").assertDoesNotExist()
        compose.onNodeWithTag("home-status-pill").performClick()
        compose.runOnIdle { assertEquals(listOf("halt", "pair"), actions) }
    }

    @Test
    fun connectedOfflineAndExpiredHostsKeepTheirActions() {
        render(dark = true)
        val host = HostProfile(
            id = "first",
            displayName = "Studio Mac",
            baseUrl = "http://127.0.0.1:19129",
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
        )
        compose.runOnIdle { home = HomeUiState(activeHost = host) }
        compose.onNodeWithTag("home-loading-state").assertIsDisplayed()
        compose.onNodeWithText("연결 안 됨").assertDoesNotExist()
        compose.runOnIdle {
            home = home.copy(
                snapshot = DeskSnapshot(
                    serverVersion = "0.7.14",
                    generatedAt = "2026-12-13T00:00:00Z",
                    estop = EstopState(active = false),
                    bots = emptyList(),
                    approvals = emptyList(),
                    rooms = emptyList(),
                    boardCards = emptyList(),
                    notifications = emptyList(),
                    evidence = emptyList(),
                    orchestratorSessionId = "session",
                ),
            )
        }
        compose.onAllNodesWithText("무엇을 할까요?").onFirst().assertIsDisplayed()
        compose.onNodeWithText("말로 적으면 돼요. 코딩이 아니어도 괜찮아요.").assertDoesNotExist()
        compose.onNodeWithText("연결한 뒤에 보낼 수 있어요.").assertDoesNotExist()
        compose.onNodeWithTag("home-status-pill").assertDoesNotExist()
        compose.runOnIdle { home = home.copy(connectionLost = true) }
        compose.onNodeWithText("Studio Mac에 다시 연결하는 중").assertIsDisplayed()
        compose.onNodeWithText("다시 연결").assertDoesNotExist()
        compose.onNodeWithTag("home-status-pill").assertDoesNotExist()
        compose.runOnIdle { home = home.copy(failedLoads = 2) }
        compose.onNodeWithText("연결이 끊겼어요").assertIsDisplayed()
        compose.onNodeWithText("다시 연결").performClick()
        compose.runOnIdle { home = home.copy(authExpired = true) }
        compose.onNodeWithTag("host-connection-line").assertDoesNotExist()
        compose.onNodeWithTag("home-status-pill").assertDoesNotExist()
        compose.onAllNodesWithText(NaraReconnectionCopy.COMPOSER_CLEARED).assertCountEquals(1)
        compose.onAllNodesWithText(NaraReconnectionCopy.ACTION_RECONNECT).assertCountEquals(1)
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        compose.runOnIdle { stopped = true }
        compose.onNodeWithTag("home-status-pill").assertIsDisplayed()
        compose.onNodeWithText("정지 중").assertIsDisplayed()
        compose.runOnIdle {
            stopped = false
            home = HomeUiState()
        }
        assertGuide()
        compose.runOnIdle { assertEquals(listOf("retry", "pair"), actions) }
    }
}
