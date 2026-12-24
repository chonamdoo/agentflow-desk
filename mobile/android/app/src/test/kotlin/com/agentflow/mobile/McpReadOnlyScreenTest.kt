package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.McpInstallSummary
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.mvi.McpFailureSource
import com.agentflow.mobile.ui.screens.BotThreadScreen
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h900dp-xhdpi")
class McpReadOnlyScreenTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun sampleBot() = BotSummary(
        botId = "bot-1",
        slug = "alpha",
        displayName = "Alpha",
        role = "worker",
        cardState = CardState.IDLE,
        characterState = BotCharacterState.IDLE,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
        activeRunId = null,
        stateRaw = "active",
    )

    @Test
    fun botThreadRendersReadOnlyMcpAttachmentStatesWithoutToggleControls() {
        val attached = McpInstallSummary(
            installId = "github",
            titleKo = "GitHub",
            transport = "streamable-http",
            riskTier = "mutating_requires_approval",
            pinnedVersion = "1.0.0",
            enabled = true,
            targetBotIds = listOf("bot-1"),
            lastTestOk = true,
            lastToolCount = 4,
        )
        val unattachedDisabled = McpInstallSummary(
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
        val unattachedOtherBot = McpInstallSummary(
            installId = "slack",
            titleKo = "Slack",
            transport = "streamable-http",
            riskTier = "read_only",
            pinnedVersion = "1.0.0",
            enabled = true,
            targetBotIds = listOf("bot-2"),
            lastTestOk = true,
            lastToolCount = 3,
        )
        val live = BotLiveUiState(
            bot = sampleBot(),
            mcpInstalls = persistentListOf(attached, unattachedDisabled, unattachedOtherBot),
        )
        val composerFlow = MutableStateFlow(BotChatComposerState())

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(modifier = Modifier.width(360.dp).height(900.dp)) {
                    BotThreadScreen(
                        bot = sampleBot(),
                        live = live,
                        composerStateFlow = composerFlow,
                        inbox = InboxUiState(),
                        nowMs = 12_000L,
                        dispatchInbox = {},
                        formStates = persistentMapOf(),
                        onSubmitForm = { _, _ -> },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        canToggleMcp = true,
                        onOpenApproval = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onAllNodes(isToggleable()).assertCountEquals(0)
        composeRule.onNodeWithText("연결된 MCP 도구").assertIsDisplayed()
        composeRule.onNodeWithText("GitHub").assertIsDisplayed()
        composeRule.onNodeWithText("PostgreSQL").assertIsDisplayed()
        composeRule.onNodeWithText("Slack").assertIsDisplayed()
        composeRule.onAllNodesWithText("연결됨").assertCountEquals(1)
        composeRule.onAllNodesWithText("연결 안 됨").assertCountEquals(2)
        composeRule.onNodeWithText("streamable-http · 정상 · 4도구").assertIsDisplayed()
        composeRule.onNodeWithText("stdio · 비활성").assertIsDisplayed()
        composeRule.onNodeWithText("streamable-http · 이 봇에 연결 안 됨").assertIsDisplayed()
        composeRule.onAllNodesWithText("stdio · 정상 · 2도구").assertCountEquals(0)
        composeRule.onAllNodesWithText("streamable-http · 정상 · 3도구").assertCountEquals(0)
        composeRule.onNode(hasScrollToNodeAction())
            .performScrollToNode(hasText("MCP 연결은 데스크톱에서 바꿀 수 있습니다."))
        composeRule.onNodeWithText("MCP 연결은 데스크톱에서 바꿀 수 있습니다.").assertIsDisplayed()
    }

    @Test
    fun botThreadDisplaysMcpLoadFailureBanner() {
        val live = BotLiveUiState(
            bot = sampleBot(),
            mcpError = "MCP 연결 목록을 불러오지 못했습니다: HTTP 503",
            mcpErrorSource = McpFailureSource.LOAD,
        )
        val composerFlow = MutableStateFlow(BotChatComposerState())

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(900.dp)) {
                    BotThreadScreen(
                        bot = sampleBot(),
                        live = live,
                        composerStateFlow = composerFlow,
                        inbox = InboxUiState(),
                        nowMs = 12_000L,
                        dispatchInbox = {},
                        formStates = persistentMapOf(),
                        onSubmitForm = { _, _ -> },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        canToggleMcp = true,
                        onOpenApproval = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onAllNodes(isToggleable()).assertCountEquals(0)
        composeRule.onNodeWithText("MCP 연결 목록 불러오기 실패").assertIsDisplayed()
        composeRule.onNodeWithText("MCP 연결 목록을 불러오지 못했습니다: HTTP 503").assertIsDisplayed()
    }

    @Test
    fun botThreadDisplaysLoadTitleWhenRefreshFailsWithNonEmptyInstalls() {
        val attached = McpInstallSummary(
            installId = "github",
            titleKo = "GitHub",
            transport = "streamable-http",
            riskTier = "read_only",
            pinnedVersion = "1.0.0",
            enabled = true,
            targetBotIds = listOf("bot-1"),
            lastTestOk = true,
            lastToolCount = 4,
        )
        val live = BotLiveUiState(
            bot = sampleBot(),
            mcpInstalls = persistentListOf(attached),
            mcpError = "MCP 연결 목록을 불러오지 못했습니다: HTTP 503",
            mcpErrorSource = McpFailureSource.LOAD,
        )
        val composerFlow = MutableStateFlow(BotChatComposerState())

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(modifier = Modifier.width(360.dp).height(900.dp)) {
                    BotThreadScreen(
                        bot = sampleBot(),
                        live = live,
                        composerStateFlow = composerFlow,
                        inbox = InboxUiState(),
                        nowMs = 12_000L,
                        dispatchInbox = {},
                        formStates = persistentMapOf(),
                        onSubmitForm = { _, _ -> },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        canToggleMcp = true,
                        onOpenApproval = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithText("MCP 연결 목록 불러오기 실패").assertIsDisplayed()
        composeRule.onAllNodesWithText("MCP 연결 변경 실패").assertCountEquals(0)
        composeRule.onNodeWithText("MCP 연결 목록을 불러오지 못했습니다: HTTP 503").assertIsDisplayed()
        composeRule.onNodeWithText("GitHub").assertIsDisplayed()
    }

    @Test
    fun botThreadDisplaysToggleTitleWhenMcpToggleFails() {
        val attached = McpInstallSummary(
            installId = "github",
            titleKo = "GitHub",
            transport = "streamable-http",
            riskTier = "read_only",
            pinnedVersion = "1.0.0",
            enabled = true,
            targetBotIds = listOf("bot-1"),
            lastTestOk = true,
            lastToolCount = 4,
        )
        val live = BotLiveUiState(
            bot = sampleBot(),
            mcpInstalls = persistentListOf(attached),
            mcpError = "읽기 전용 기기에서는 MCP 연결을 바꿀 수 없습니다",
            mcpErrorSource = McpFailureSource.TOGGLE,
        )
        val composerFlow = MutableStateFlow(BotChatComposerState())

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(modifier = Modifier.width(360.dp).height(900.dp)) {
                    BotThreadScreen(
                        bot = sampleBot(),
                        live = live,
                        composerStateFlow = composerFlow,
                        inbox = InboxUiState(),
                        nowMs = 12_000L,
                        dispatchInbox = {},
                        formStates = persistentMapOf(),
                        onSubmitForm = { _, _ -> },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        canToggleMcp = true,
                        mcpToggleAvailable = true,
                        onOpenApproval = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithText("MCP 연결 변경 실패").assertIsDisplayed()
        composeRule.onAllNodesWithText("MCP 연결 목록 불러오기 실패").assertCountEquals(0)
        composeRule.onNodeWithText("읽기 전용 기기에서는 MCP 연결을 바꿀 수 없습니다").assertIsDisplayed()
    }

    @Test
    fun botThreadExposesSwitchesOnlyWhenMcpToggleFlagEnabled() {
        val attached = McpInstallSummary(
            installId = "github",
            titleKo = "GitHub",
            transport = "streamable-http",
            riskTier = "read_only",
            pinnedVersion = "1.0.0",
            enabled = true,
            targetBotIds = listOf("bot-1"),
            lastTestOk = true,
            lastToolCount = 4,
        )
        val live = BotLiveUiState(
            bot = sampleBot(),
            mcpInstalls = persistentListOf(attached),
        )
        val composerFlow = MutableStateFlow(BotChatComposerState())

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(modifier = Modifier.width(360.dp).height(900.dp)) {
                    BotThreadScreen(
                        bot = sampleBot(),
                        live = live,
                        composerStateFlow = composerFlow,
                        inbox = InboxUiState(),
                        nowMs = 12_000L,
                        dispatchInbox = {},
                        formStates = persistentMapOf(),
                        onSubmitForm = { _, _ -> },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        canToggleMcp = true,
                        mcpToggleAvailable = true,
                        onOpenApproval = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onAllNodes(isToggleable()).assertCountEquals(1)
    }
}
