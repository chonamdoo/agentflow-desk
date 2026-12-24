package com.agentflow.mobile

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ConversationRecallBlockReason
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SubagentStopErrorKind
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.UpdatesUiState
import com.agentflow.mobile.core.model.formatSubagentStopErrorKo
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.screens.ApprovedMemoriesScreen
import com.agentflow.mobile.ui.screens.BotCatalogScreen
import com.agentflow.mobile.ui.screens.DevicesSection
import com.agentflow.mobile.ui.screens.HealthStudioScreen
import com.agentflow.mobile.ui.screens.IncidentsScreen
import com.agentflow.mobile.ui.screens.SettingsIndex
import com.agentflow.mobile.ui.screens.UpdateStatusSection
import com.agentflow.mobile.ui.screens.UsageScreen
import com.agentflow.mobile.viewmodel.ApprovedMemoriesActions
import com.agentflow.mobile.viewmodel.ApprovedMemoriesUiState
import com.agentflow.mobile.viewmodel.BotCatalogUiState
import com.agentflow.mobile.viewmodel.HealthStudioUiState
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

private const val EXPIRED_SENTENCE = "연결이 만료됐어요. 다시 연결해 주세요."
private const val RECONNECT = "다시 연결"

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1600dp-xhdpi")
class ConnectionExpiredSettingsTest {
    @get:Rule
    val compose = createComposeRule()

    private var expired by mutableStateOf(true)
    private var reconnects = 0

    private val host = HostProfile(
        id = "first",
        displayName = "Studio Mac",
        baseUrl = "http://127.0.0.1:19129",
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
    )

    private fun reconnect(): (() -> Unit)? = if (expired) ({ reconnects += 1 }) else null

    private fun show(content: @Composable () -> Unit) {
        compose.setContent { AgentFlowTheme(darkTheme = true) { content() } }
    }

    private fun assertOneLineInsteadOfCard(cardTitle: String) {
        compose.onAllNodesWithText(EXPIRED_SENTENCE).assertCountEquals(1)
        compose.onAllNodesWithText(cardTitle).assertCountEquals(0)
        compose.onNodeWithText(RECONNECT).performClick()
        assertEquals(1, reconnects)
    }

    @Test
    fun usageShowsTheLineInsteadOfTheRedCard() {
        show {
            UsageScreen(Loadable.Failed(EXPIRED_SENTENCE), 0L, {}, {}, onReconnectExpired = reconnect())
        }

        assertOneLineInsteadOfCard("사용량을 불러오지 못했습니다")

        expired = false

        compose.onAllNodesWithText("사용량을 불러오지 못했습니다").assertCountEquals(1)
    }

    @Test
    fun incidentsShowTheLineInsteadOfTheRedCard() {
        show {
            IncidentsScreen(Loadable.Failed(EXPIRED_SENTENCE), {}, {}, onReconnectExpired = reconnect())
        }

        assertOneLineInsteadOfCard("장애 초안을 불러오지 못했습니다")
    }

    @Test
    fun botTemplatesShowTheLineInsteadOfTheRedCard() {
        show {
            BotCatalogScreen(
                state = BotCatalogUiState(errorMessage = EXPIRED_SENTENCE),
                installedBots = persistentListOf(),
                scope = "mobile:readonly",
                estopActive = false,
                hostMode = com.agentflow.mobile.core.model.HostMode.NORMAL,
                onSelectCategory = {},
                onRetry = {},
                onToggleBotPaused = { _, _ -> },
                onOpenBot = {},
                onBack = {},
                onReconnectExpired = reconnect(),
            )
        }

        assertOneLineInsteadOfCard("봇 템플릿을 불러오지 못했습니다")
    }

    @Test
    fun healthStudioShowsTheLineInsteadOfTheRedCard() {
        show {
            HealthStudioScreen(
                state = HealthStudioUiState(healthSummary = Loadable.Failed(EXPIRED_SENTENCE)),
                connected = true,
                onSelectTab = {},
                onSelectWindow = {},
                onSelectBotFilter = {},
                onRefreshAll = {},
                onRetryHealth = {},
                onRetryRepro = {},
                onRetryHillClimb = {},
                onSelectReproPlan = {},
                onUpdateTitle = {},
                onUpdateIncidentSummary = {},
                onUpdateErrorLog = {},
                onUpdateSurface = {},
                onUpdateBaselineRef = {},
                onUpdateTargetRef = {},
                onUpdateAffectedRoute = {},
                onSubmitReproPlan = {},
                onOpenPairing = {},
                onBack = {},
                onReconnectExpired = reconnect(),
            )
        }

        assertOneLineInsteadOfCard("봇·스킬 상태 정보를 불러오지 못했습니다")
    }

    @Test
    fun approvedMemoriesDropTheOldSignInCard() {
        show {
            ApprovedMemoriesScreen(
                state = ApprovedMemoriesUiState(capabilitiesError = ConversationRecallBlockReason.Unauthorized),
                host = host,
                projects = emptyList(),
                writable = false,
                actions = ApprovedMemoriesActions(),
                onBack = {},
                onOpenPairing = {},
                onReconnectExpired = reconnect(),
            )
        }

        assertOneLineInsteadOfCard("기능 상태를 확인하지 못했습니다")
        compose.onAllNodesWithText("다시 로그인해야 합니다.").assertCountEquals(0)
    }

    @Test
    fun settingsFirstScreenShowsTheLine() {
        show { SettingsIndex("", {}, {}, {}, onReconnectExpired = reconnect()) }

        compose.onAllNodesWithText(EXPIRED_SENTENCE).assertCountEquals(1)
        compose.onNodeWithText(RECONNECT).performClick()
        assertEquals(1, reconnects)
    }

    @Test
    fun devicesAndUpdatesHideTheirFailureCards() {
        show {
            androidx.compose.foundation.layout.Column {
                DevicesSection(
                    Loadable.Failed(EXPIRED_SENTENCE),
                    0L,
                    {},
                    {},
                    connectionExpired = expired,
                )
                UpdateStatusSection(
                    host = host,
                    fallbackServerVersion = null,
                    updatesState = UpdatesUiState(lastActionError = EXPIRED_SENTENCE, authExpired = true),
                    onRefreshUpdates = {},
                    connectionExpired = expired,
                )
            }
        }

        compose.onAllNodesWithText("기기 목록을 불러오지 못했습니다").assertCountEquals(0)
        compose.onAllNodesWithText("원격 업데이트 차단 · 오류").assertCountEquals(0)

        expired = false

        compose.onAllNodesWithText("기기 목록을 불러오지 못했습니다").assertCountEquals(1)
        compose.onAllNodesWithText("원격 업데이트 차단 · 오류").assertCountEquals(1)
    }

    @Test
    fun subagentAndRecallUseTheShortSentence() {
        assertEquals(EXPIRED_SENTENCE, formatSubagentStopErrorKo(SubagentStopErrorKind.UNAUTHORIZED))
        assertEquals(EXPIRED_SENTENCE, ConversationRecallBlockReason.Unauthorized.userFacingMessageKo)
    }
}
