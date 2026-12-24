package com.agentflow.mobile

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.CreateOncallReproPlanDraft
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OncallReproPlan
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ScheduleCalendarSnapshot
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.HealthStudioRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.ui.screens.HealthStudioScreen
import com.agentflow.mobile.ui.screens.SchedulesScreen
import com.agentflow.mobile.viewmodel.HealthStudioTab
import com.agentflow.mobile.viewmodel.HealthStudioViewModel
import com.agentflow.mobile.viewmodel.SchedulesViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

private const val SHORT = "연결이 만료됐어요. 다시 연결해 주세요."

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h3000dp-xhdpi")
class ConnectionExpiredFormTest {
    @get:Rule
    val compose = createComposeRule()

    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun assertNothingClaimsTheTextWasErased() {
        compose.onAllNodesWithText("지워졌어요", substring = true).assertCountEquals(0)
    }

    @Test
    fun schedulesKeepTypedTextAfterUnauthorized() {
        val repository = object : TestBotOperationsRepository {
            override suspend fun loadBotDetail(botId: String) =
                Result.failure<BotDetailSummary>(UnsupportedOperationException())
            override suspend fun toggleBotPaused(botId: String, paused: Boolean) =
                Result.failure<BotSummary>(UnsupportedOperationException())
            override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) =
                Result.failure<BotRoutineSummary>(UnsupportedOperationException())
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) =
                Result.failure<WorkflowRunSummary>(UnsupportedOperationException())
            override suspend fun loadTemplates() =
                Result.failure<Pair<List<BotTemplateCategory>, List<BotTemplateSummary>>>(UnsupportedOperationException())
            override suspend fun loadConnectors() =
                Result.failure<List<ConnectorHealthSummary>>(UnsupportedOperationException())
            override suspend fun loadScheduleCalendar(tzOffsetMinutes: Int) =
                Result.failure<ScheduleCalendarSnapshot>(UnauthorizedSessionException())
        }
        val viewModel = SchedulesViewModel(repository)
        viewModel.updateQuickInput("매일 9시 점검")
        viewModel.refresh()

        val bot = BotSummary(
            botId = "bot-1",
            slug = "bot-1",
            displayName = "점검 봇",
            role = "ops",
            cardState = CardState.IDLE,
            characterState = BotCharacterState.IDLE,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 1,
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                SchedulesScreen(
                    state = viewModel.state.value,
                    bots = persistentListOf(bot),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = 0L,
                    onRefresh = {},
                    onQuickInputChange = {},
                    onSelectQuickBot = {},
                    onSetQuickDeepDrill = {},
                    onParseQuickInput = {},
                    onSubmitQuickCreate = {},
                    onCreateRoutine = { _, _, _ -> },
                    onUpdateRoutine = { _, _, _, _ -> },
                    onToggleRoutinePaused = { _, _, _ -> },
                    onDeleteRoutine = { _, _ -> },
                    onRunRoutineNow = { _, _ -> },
                    onOpenBot = {},
                    onBack = {},
                    onReconnectExpired = {},
                )
            }
        }

        compose.onNodeWithTag("schedules-quick-input").assertTextContains("매일 9시 점검")
        compose.onAllNodesWithText(SHORT).assertCountEquals(1)
        compose.onNodeWithText("다시 연결").assertExists()
        assertNothingClaimsTheTextWasErased()
    }

    @Test
    fun healthStudioKeepsTypedTextAfterUnauthorized() {
        val profile = HostProfile(
            id = "host-1",
            displayName = "afdesk",
            baseUrl = "https://afdesk.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        val hosts = object : HostConnectionRepository {
            override val profiles = MutableStateFlow(listOf(profile))
            override val activeProfile = MutableStateFlow<HostProfile?>(profile)
            override val vpnState = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
            override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
                Result.failure<HostProfile>(UnsupportedOperationException())
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(true)
            override suspend fun activeBearerToken(): String = "tok"
            override suspend fun signOutActiveDevice() = Result.success(Unit)
            override suspend fun previewHost(baseUrl: String) = HostPreview()
        }
        var submitted = 0
        val repository = object : HealthStudioRepository {
            override suspend fun fetchBotSkillHealthSummary(days: Int) =
                Result.failure<com.agentflow.mobile.core.model.BotSkillHealthSummary>(UnauthorizedSessionException())
            override suspend fun fetchOncallReproRuns(limit: Int) =
                Result.failure<com.agentflow.mobile.core.model.OncallReproRunsReport>(UnauthorizedSessionException())
            override suspend fun createOncallReproPlan(draft: CreateOncallReproPlanDraft): Result<OncallReproPlan> {
                submitted += 1
                return Result.failure(UnauthorizedSessionException())
            }
            override suspend fun fetchHillClimbRuns(limit: Int) =
                Result.failure<com.agentflow.mobile.core.model.HillClimbRunsReport>(UnauthorizedSessionException())
        }
        val viewModel = HealthStudioViewModel(hosts, repository)
        viewModel.updateTitle("봇 응답 503")
        viewModel.updateIncidentSummary("응답이 503으로 실패해요")
        viewModel.submitReproPlan()
        assertEquals(1, submitted)

        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                HealthStudioScreen(
                    state = viewModel.state.value.copy(activeTab = HealthStudioTab.ONCALL_REPRO),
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
                    onReconnectExpired = {},
                )
            }
        }

        compose.onNodeWithText("봇 응답 503").assertExists()
        compose.onNodeWithText("응답이 503으로 실패해요").assertExists()
        compose.onAllNodesWithText(SHORT).assertCountEquals(1)
        compose.onNodeWithTag("oncall-repro-form-error").assertDoesNotExist()
        assertNothingClaimsTheTextWasErased()
    }
}
