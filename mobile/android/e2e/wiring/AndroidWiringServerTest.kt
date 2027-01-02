package com.agentflow.mobile.e2e

import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.net.Uri
import android.view.inspector.WindowInspector
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalCursorBlinkEnabled
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.Density
import com.agentflow.mobile.core.designsystem.components.nara.NaraPmTaskRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraPmTaskRowModel
import com.agentflow.mobile.core.designsystem.components.nara.NaraThreadScheduleRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraThreadScheduleRowModel
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageFooterKind
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageFooterState
import com.agentflow.mobile.core.designsystem.components.nara.resolveNaraUsageFooterState
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.ui.screens.FailoverToastBanner
import com.agentflow.mobile.ui.screens.ProjectSessionEarlierTurnsControl
import com.agentflow.mobile.viewmodel.EarlierTurnsState
import java.time.Instant
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.R
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.designsystem.components.AgentFlowSegmentedTabs
import com.agentflow.mobile.core.designsystem.components.ChoiceStrip
import com.agentflow.mobile.core.designsystem.components.WorkingCard
import com.agentflow.mobile.core.designsystem.components.WorkingCopy
import com.agentflow.mobile.core.designsystem.components.WorkingStage
import com.agentflow.mobile.core.designsystem.components.nara.NaraModelHandoffDivider
import com.agentflow.mobile.core.designsystem.components.nara.NaraModelHandoffHop
import com.agentflow.mobile.core.designsystem.components.nara.NaraModelHandoffState
import com.agentflow.mobile.core.designsystem.components.nara.NaraModelHandoffStatus
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.TurnJumpRailDefaults
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotControlPolicy
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatModelDroppedRegistry
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.CliUpdateCheckStatus
import com.agentflow.mobile.core.model.ContextHandoffException
import com.agentflow.mobile.core.model.ContextHandoffHop
import com.agentflow.mobile.core.model.ContextHandoffRequest
import com.agentflow.mobile.core.model.ContextHandoffResult
import com.agentflow.mobile.core.model.HANDOFF_FORK_SUPPORTED_ON_MOBILE
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.DeviceCalendarOption
import com.agentflow.mobile.core.model.DeviceOverview
import com.agentflow.mobile.core.model.DevicePermissionStatus
import com.agentflow.mobile.core.model.DroppedModelsSummary
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostUpdatesOverview
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationEntryRoute
import com.agentflow.mobile.core.model.NotificationEntryRouteResolver
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.OmittedModelReasonSummary
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.PlanApprovalGuard
import com.agentflow.mobile.core.model.PersonalActionState
import com.agentflow.mobile.core.model.PersonalActionSummaryModel
import com.agentflow.mobile.core.model.PersonalContactField
import com.agentflow.mobile.core.model.PersonalWebHandoffState
import com.agentflow.mobile.core.model.PmWorkTasksException
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProviderCliToolStatus
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderDiscoveryInfo
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderFailoverSlice
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RoomProgressState
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.SESSION_CONTEXT_HANDOFF_NOTICE_CODE
import com.agentflow.mobile.core.model.ServerDeskUpdateStatus
import com.agentflow.mobile.core.model.SessionAgentCounts
import com.agentflow.mobile.core.model.SessionAgentItem
import com.agentflow.mobile.core.model.SessionAgentKind
import com.agentflow.mobile.core.model.SessionAgentStatus
import com.agentflow.mobile.core.model.SessionAgentTarget
import com.agentflow.mobile.core.model.SessionAgentsException
import com.agentflow.mobile.core.model.SessionAgentsObservation
import com.agentflow.mobile.core.model.SessionAgentsPage
import com.agentflow.mobile.core.model.SessionAgentsScope
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.ToolApprovalRiskLevel
import com.agentflow.mobile.core.model.WorkflowRunSnapshot
import com.agentflow.mobile.core.model.WorkflowRunSnapshotNode
import com.agentflow.mobile.core.model.WorkflowRunStatus
import com.agentflow.mobile.core.model.WorkflowRunStepsDetail
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.core.model.WorkflowStepDisplayState
import com.agentflow.mobile.core.model.WorkflowStepExecution
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionContextHandoff
import com.agentflow.mobile.core.model.SessionContextHandoffPolicy
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.SessionScheduleDraft
import com.agentflow.mobile.core.model.SessionScheduleItem
import com.agentflow.mobile.core.model.SessionScheduleMutationResult
import com.agentflow.mobile.core.model.SessionOverviewFormatter
import com.agentflow.mobile.core.model.SessionSchedulesSnapshot
import com.agentflow.mobile.core.model.SubagentItem
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.core.model.SubagentWaitingKind
import com.agentflow.mobile.core.model.SwarmBatch
import com.agentflow.mobile.core.model.SwarmBatchDecisionOutcome
import com.agentflow.mobile.core.model.SwarmBatchIntegration
import com.agentflow.mobile.core.model.SwarmBatchState
import com.agentflow.mobile.core.model.SwarmPlanException
import com.agentflow.mobile.core.model.SwarmPlanWarning
import com.agentflow.mobile.core.model.SwarmSlice
import com.agentflow.mobile.core.model.SwarmSliceBlocked
import com.agentflow.mobile.core.model.SwarmSlicePatch
import com.agentflow.mobile.core.model.SwarmSliceStatus
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.UpdatesUiState
import com.agentflow.mobile.core.model.EnsureProjectPmResult
import com.agentflow.mobile.core.model.PmTeamContinueReceipt
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskAnswerReceipt
import com.agentflow.mobile.core.model.WorkTaskChildItem
import com.agentflow.mobile.core.model.WorkTaskChildrenCounts
import com.agentflow.mobile.core.model.WorkTaskCompletion
import com.agentflow.mobile.core.model.WorkTaskDetailSnapshot
import com.agentflow.mobile.core.model.WorkTaskItem
import com.agentflow.mobile.core.model.WorkTaskListSnapshot
import com.agentflow.mobile.core.model.WorkTaskPmSummary
import com.agentflow.mobile.core.model.WorkTaskRequestContent
import com.agentflow.mobile.core.model.WorkTaskRequestType
import com.agentflow.mobile.core.model.WorkTaskResult
import com.agentflow.mobile.core.model.WorkTaskResultBucket
import com.agentflow.mobile.core.model.WorkTaskResultVerification
import com.agentflow.mobile.core.model.WorkTaskSkillDeliveryChannel
import com.agentflow.mobile.core.model.WorkTaskSkillDeliveryStatus
import com.agentflow.mobile.core.model.WorkTaskSkillEvidence
import com.agentflow.mobile.core.model.WorkTaskSkillEvidenceCounts
import com.agentflow.mobile.core.model.WorkTaskSkillEvidenceEntry
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.core.model.WorkTaskTeamState
import com.agentflow.mobile.core.model.WorkTaskTeamStopReason
import com.agentflow.mobile.core.model.WorkTaskTeamSummary
import com.agentflow.mobile.core.model.WorkTaskUnblockTarget
import com.agentflow.mobile.core.model.WorkTaskWaitingFor
import com.agentflow.mobile.core.model.isWorkTaskDetailResultMissing
import com.agentflow.mobile.core.model.resolveWorkTaskResultBucket
import com.agentflow.mobile.core.model.sanitizeWorkTaskEvidenceText
import com.agentflow.mobile.core.model.summarizeWorkTaskResults
import com.agentflow.mobile.core.model.workTaskScopeKey
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.CapabilityEntryDto
import com.agentflow.mobile.core.network.dto.ChatModelsResponseDto
import com.agentflow.mobile.core.network.dto.PatchBotRequestDto
import com.agentflow.mobile.core.network.dto.SessionScheduleActionRequestDto
import com.agentflow.mobile.core.network.dto.SessionSchedulesResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.core.network.vpn.AndroidVpnTransportMonitor
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.mapper.SessionOverviewMapper
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.data.repository.HostConnectionRepositoryImpl
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
import com.agentflow.mobile.data.repository.SessionOverviewRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveReducer
import com.agentflow.mobile.domain.mvi.BotLiveUiIntent
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.NotificationReadStore
import com.agentflow.mobile.domain.repository.PersonalAssistResult
import com.agentflow.mobile.domain.repository.PmWorkTasksRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SessionOverviewRepository
import com.agentflow.mobile.domain.repository.SwarmBatchRepository
import com.agentflow.mobile.domain.subagent.SubagentControlCoordinator
import com.agentflow.mobile.domain.subagent.SubagentStopBeginResult
import com.agentflow.mobile.domain.subagent.SubagentUiState
import com.agentflow.mobile.domain.usecase.ConnectRemoteHostUseCase
import com.agentflow.mobile.domain.usecase.LoadHomeDashboardUseCase
import com.agentflow.mobile.domain.usecase.OrderApprovalsNarrowFirstUseCase
import com.agentflow.mobile.personal.CalendarBusyReadResult
import com.agentflow.mobile.personal.DeviceCalendarBusyProvider
import com.agentflow.mobile.personal.DeviceSelectedContactReader
import com.agentflow.mobile.personal.SelectedContactReadResult
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.ProjectStart
import com.agentflow.mobile.navigation.SettingsStart
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.ui.components.AndroidSpeechBackend
import com.agentflow.mobile.ui.components.ChatAttachmentSheet
import com.agentflow.mobile.ui.components.ChatModelPickerContent
import com.agentflow.mobile.ui.components.FavoriteModelsSource
import com.agentflow.mobile.ui.components.HostResourcesSheetBody
import com.agentflow.mobile.ui.components.HostResourcesUiState
import com.agentflow.mobile.ui.components.LocalFavoriteModels
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.components.LocalProviderDiscovery
import com.agentflow.mobile.ui.components.NaraResponsiveNavPane
import com.agentflow.mobile.ui.components.SessionAgentsSheetBody
import com.agentflow.mobile.ui.components.SessionOverviewBindings
import com.agentflow.mobile.ui.components.SessionSchedulesSheet
import com.agentflow.mobile.ui.components.speechServiceStatusRes
import com.agentflow.mobile.ui.resolveHostOnline
import com.agentflow.mobile.ui.resolveSettingsReachable
import com.agentflow.mobile.ui.shouldSyncPmActiveSession
import com.agentflow.mobile.ui.screens.AccountFailoverSectionPanel
import com.agentflow.mobile.ui.screens.AccountFields
import com.agentflow.mobile.ui.screens.AccountManagementEntry
import com.agentflow.mobile.ui.screens.AppReleaseUpdateScreen
import com.agentflow.mobile.ui.screens.BotCatalogScreen
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.ui.screens.ImageEnginePickerFields
import com.agentflow.mobile.ui.screens.NotificationsScreen
import com.agentflow.mobile.ui.screens.PersonalAssistantScreen
import com.agentflow.mobile.ui.screens.PmTeamSummaryStrip
import com.agentflow.mobile.ui.screens.PmWorkTaskDetailHeaderCard
import com.agentflow.mobile.ui.screens.PmWorkTasksBackBar
import com.agentflow.mobile.ui.screens.PmWorkTasksListContent
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.ProjectSubagentsSection
import com.agentflow.mobile.ui.screens.ProjectTab
import com.agentflow.mobile.ui.screens.ProviderCliUpdatesReadOnlySection
import com.agentflow.mobile.ui.screens.RegisteredHostsCard
import com.agentflow.mobile.ui.screens.RoomMembersEditSheet
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.ui.screens.SessionMessageRow
import com.agentflow.mobile.ui.screens.SessionToolApprovalsSection
import com.agentflow.mobile.ui.screens.SettingsScreen
import com.agentflow.mobile.ui.screens.SwarmPlanSection
import com.agentflow.mobile.ui.screens.UpdateStatusSection
import com.agentflow.mobile.ui.screens.WorkflowRunCard
import com.agentflow.mobile.ui.screens.WorkflowRunReplaySection
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.ui.screens.buildRoomProgressWorkingCard
import com.agentflow.mobile.ui.screens.roomMemberState
import com.agentflow.mobile.update.AppReleaseUpdateUiState
import com.agentflow.mobile.viewmodel.BotCatalogUiState
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import com.agentflow.mobile.viewmodel.HomeViewModel
import com.agentflow.mobile.viewmodel.NotificationsViewModel
import com.agentflow.mobile.viewmodel.PersonalAssistantViewModel
import com.agentflow.mobile.viewmodel.PmWorkTasksUiState
import com.agentflow.mobile.viewmodel.PmWorkTasksViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionSubagentActions
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import com.agentflow.mobile.viewmodel.SessionOverviewViewModel
import com.agentflow.mobile.viewmodel.SessionParityUiState
import com.agentflow.mobile.viewmodel.SessionParityViewModel
import com.agentflow.mobile.viewmodel.SwarmPlanActions
import com.agentflow.mobile.viewmodel.SwarmPlanUiState
import com.agentflow.mobile.viewmodel.SwarmPlanViewModel
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.security.Security
import java.util.Locale
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.toPersistentList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import retrofit2.Response

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class AndroidWiringServerTest : WiringServerCase() {
    private fun seedPersonalConnection() = sqlite(
        """
            INSERT INTO personal_assist_install_owner(singleton, account_id) VALUES (1, 'owner-2559') ON CONFLICT(singleton) DO NOTHING;
            INSERT INTO personal_connections(id, owner, binding, connector, account, status)
              SELECT 'pc-2559', account_id, binding_id, 'slack-2559', 'team-2559', 'active' FROM personal_assist_install_owner;
            INSERT INTO personal_connection_display(connection_id) VALUES ('pc-2559');
            INSERT INTO bot_conversations(conversation_id, bot_id, title, created_at, updated_at) VALUES ('conv-2559', 'bot-a', '개인 대화', 1, 1);
        """.trimIndent(),
    )

    @Test
    fun aRealSessionQuestionIsRefusedForReadonlyThenAnsweredOnceFromTheScreen() {
        val sessionId = createSession("배포")
        call("POST", "/api/sessions/$sessionId/messages", """{"text":"배포해 줘"}""")
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        fun load(): ProjectSessionDetail = runBlocking { owner.sessions.loadSession(sessionId).getOrThrow() }

        var detail by mutableStateOf(load())
        await {
            detail = load()
            detail.messages.any { it.userQuestion != null }
        }
        assertTrue(detail.messages.single { it.userQuestion != null }.userQuestion!!.isPending)

        val refusedVm = SessionParityViewModel(staleReadonly.parity).apply { bind(staleReadonly.host, sessionId) }
        val ownerVm = SessionParityViewModel(owner.parity).apply { bind(owner.host, sessionId) }
        var vm by mutableStateOf(refusedVm)
        compose.setContent {
            val parity by vm.state.collectAsState()
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(sessionId = sessionId, session = detail.session, messages = detail.messages),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    isOffline = false,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    parityState = parity,
                    onAnswerQuestion = { requestId, values -> vm.answerQuestion(requestId, values) {} },
                )
            }
        }
        compose.onNodeWithTag("session-question-option-req-1-q0_o1").performScrollTo().performClick()
        compose.onNodeWithTag("session-question-submit-req-1").assertIsDisplayed().performClick()
        await { refusedVm.state.value.questionErrors["req-1"] != null }
        val refusal = refusedVm.state.value.questionErrors.getValue("req-1")
        compose.onNodeWithText(refusal, substring = true).assertIsDisplayed()
        assertTrue(load().messages.single { it.userQuestion != null }.userQuestion!!.isPending)
        assertTrue(!File(root, "replies.log").exists())

        compose.runOnIdle { vm = ownerVm }
        compose.onNodeWithTag("session-question-submit-req-1").assertIsDisplayed().performClick()
        await { "req-1" in ownerVm.state.value.answeredRequestIds }
        waitForFile("replies.log")
        val delivered = File(root, "replies.log").readLines().single()
        assertTrue(delivered, "\"어디에 배포할까요?\":\"운영\"" in delivered)

        await {
            detail = load()
            detail.messages.single { it.userQuestion != null }.userQuestion!!.isPending.not()
        }
        compose.waitForIdle()
        compose.onAllNodesWithTag("session-question-submit-req-1").assertCountEquals(0)
        compose.onNode(hasText("운영", substring = true)).performScrollTo().assertIsDisplayed()
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun onlyTheRespondingBotOfARealRoomCanBeStoppedFromTheScreen() {
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"claude","account":"default","model":"claude-test-model"}]}}""",
        )
        listOf("bot-a" to "점검 봇", "bot-b" to "정리 봇").forEach { (id, name) ->
            call(
                "POST",
                "/api/bots",
                """{"botId":"$id","slug":"$id","displayName":"$name","role":"reviewer","agentHarness":"claude","model":"claude-test-model"}""",
            )
        }
        call("POST", "/api/bots/rooms", """{"roomId":"room-1","name":"점검 방","mode":"standup","memberBotIds":["bot-a","bot-b"]}""")
        sqlite(
            """
                INSERT INTO bot_conversations(conversation_id, bot_id, title, created_at, updated_at)
                  VALUES ('conv-b3-bot-b', 'bot-b', '정리 봇 대화', 1000, 2000);
                INSERT INTO bot_chat_messages(message_id, conversation_id, bot_id, seq, role, content, created_at)
                  VALUES
                    ('m-b3-1', 'conv-b3-bot-b', 'bot-b', 1, 'user', '이번 주 점검 결과 알려 줘', 1001),
                    ('m-b3-2', 'conv-b3-bot-b', 'bot-b', 2, 'assistant', '점검 항목 2건을 모두 확인했어요.', 1002),
                    ('m-b3-3', 'conv-b3-bot-b', 'bot-b', 3, 'user', '배포 일정도 정리해 줘', 1003);
            """.trimIndent(),
        )
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val owner = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(readonlyToken, MobileScope.MOBILE_STANDARD.wire)
        val ownerRegistry = ActiveHostRegistry().apply {
            update(owner.host.baseUrl, ownerToken, owner.host.id, owner.host.pairedAtEpochMs)
        }
        val ownerRetrofit = NetworkModule.provideRetrofit(
            NetworkModule.provideOkHttpClient(DynamicHostInterceptor(ownerRegistry)),
            json,
        )
        val ownerApi = NetworkModule.provideApiService(ownerRetrofit)
        val ownerWorkspaceRepo = WorkspaceRepository(
            InMemoryHostRepository(listOf(owner.host), ownerToken),
            ownerRegistry,
            NetworkModule.provideWorkspaceApi(ownerRetrofit),
            SessionExpiry(),
        ) { error("unused") }
        val ownerWorkspaceVm = WorkspaceViewModel(ownerWorkspaceRepo, DevicePrefs(RuntimeEnvironment.getApplication()))
        val readonlyRegistry = ActiveHostRegistry().apply {
            update(staleReadonly.host.baseUrl, readonlyToken, staleReadonly.host.id, staleReadonly.host.pairedAtEpochMs)
        }
        val readonlyApi = NetworkModule.provideApiService(
            NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(readonlyRegistry)), json),
        )
        val botMessagesResp = runBlocking { ownerApi.getBotMessages("bot-b") }
        assertTrue(botMessagesResp.isSuccessful)
        val botThreadBody = requireNotNull(botMessagesResp.body())
        val botConvId = requireNotNull(botThreadBody.conversationId)
        val botChatMessages = botThreadBody.messages
            .map { DeskMappers.mapBotChatMessage(it, botConvId) }
            .toPersistentList()
        assertEquals(3, botChatMessages.size)
        val vm = RoomThreadViewModel(owner.rooms)
        val evidenceDir = (System.getenv("AF_EVIDENCE_DIR") ?: System.getProperty("af.evidence.dir"))
            ?.takeIf { it.isNotBlank() }
            ?.let(::File)
        var darkThemeMode by mutableStateOf(false)
        var batch3Surface by mutableStateOf("room")
        var activeBotForHeader by mutableStateOf<BotSummary?>(null)
        var botHeaderMessages by mutableStateOf(botChatMessages)
        var botHeaderScope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
        var botHeaderGrantedScope by mutableStateOf<String?>(MobileScope.MOBILE_STANDARD.wire)
        var botHeaderConnected by mutableStateOf(true)
        var botSendAttempts by mutableStateOf(0)
        val botComposerFlow = MutableStateFlow(BotChatComposerState(input = "오프라인 초안"))
        var emptyProjectsSnapshot by mutableStateOf<DeskSnapshot?>(null)
        var emptyGuideOnline by mutableStateOf(true)
        var emptyGuideScope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
        var navAddProjectClicks by mutableStateOf(0)
        var openAddProjectPending by mutableStateOf(false)
        var startWithoutProjectClicks by mutableStateOf(0)

        fun captureBatch3Pair(baseName: String) {
            val outDir = evidenceDir ?: return
            outDir.mkdirs()
            listOf(false to "light", true to "dark").forEach { (dark, suffix) ->
                compose.runOnIdle { darkThemeMode = dark }
                compose.waitForIdle()
                val bitmap = compose.runOnIdle {
                    val views = WindowInspector.getGlobalWindowViews().filter { it.width > 0 && it.height > 0 }
                    val rootView = views.first()
                    val rootLoc = IntArray(2)
                    rootView.getLocationOnScreen(rootLoc)
                    Bitmap.createBitmap(rootView.width, rootView.height, Bitmap.Config.ARGB_8888).also { bmp ->
                        val canvas = Canvas(bmp)
                        views.forEach { view ->
                            val loc = IntArray(2)
                            view.getLocationOnScreen(loc)
                            canvas.save()
                            canvas.translate((loc[0] - rootLoc[0]).toFloat(), (loc[1] - rootLoc[1]).toFloat())
                            view.draw(canvas)
                            canvas.restore()
                        }
                    }
                }
                FileOutputStream(File(outDir, "$baseName-$suffix.png")).use { out ->
                    bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
                }
            }
            compose.runOnIdle { darkThemeMode = false }
            compose.waitForIdle()
        }

        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme(darkTheme = darkThemeMode) {
                CompositionLocalProvider(LocalCursorBlinkEnabled provides false) {
                    Surface(
                        modifier = Modifier.fillMaxSize(),
                        color = AgentFlowTokens.colors.bg,
                    ) {
                        when (batch3Surface) {
                            "bot" -> {
                                val managedBot = activeBotForHeader
                                val streamState = AgUiStreamState(
                                    connectionStatus = if (botHeaderConnected) {
                                        AgUiConnectionStatus.LIVE
                                    } else {
                                        AgUiConnectionStatus.FAILED
                                    },
                                )
                                BotThreadScreen(
                                    bot = managedBot,
                                    live = BotLiveUiState(
                                        bot = managedBot,
                                        conversationId = botConvId,
                                        chatMessages = botHeaderMessages,
                                        isLiveAttached = botHeaderConnected,
                                        streamState = streamState,
                                    ),
                                    composerStateFlow = botComposerFlow,
                                    inbox = InboxUiState(),
                                    nowMs = System.currentTimeMillis(),
                                    dispatchInbox = {},
                                    formStates = persistentMapOf(),
                                    onSubmitForm = { _, _ -> },
                                    onEditChatInput = { next -> botComposerFlow.value = botComposerFlow.value.copy(input = next) },
                                    onSendChatMessage = { botSendAttempts += 1 },
                                    onLoadModels = { Result.success(emptyList()) },
                                    onSelectModel = {},
                                    onOpenApproval = {},
                                    onBack = {},
                                    scope = botHeaderScope,
                                    grantedScope = botHeaderGrantedScope,
                                    estopActive = false,
                                    hostMode = HostMode.NORMAL,
                                    onToggleBotPaused = { paused ->
                                        val targetBot = checkNotNull(managedBot)
                                        val resp = runBlocking {
                                            ownerApi.patchBot(
                                                targetBot.botId,
                                                PatchBotRequestDto(state = if (paused) "paused" else "active"),
                                            )
                                        }
                                        assertTrue(resp.isSuccessful)
                                        activeBotForHeader = runBlocking {
                                            owner.snapshots.fetchSnapshot().getOrThrow().bots.first { it.botId == targetBot.botId }
                                        }
                                    },
                                    onDeleteBot = {
                                        val targetBot = checkNotNull(managedBot)
                                        val resp = runBlocking { ownerApi.deleteBot(targetBot.botId) }
                                        assertTrue(resp.isSuccessful)
                                        activeBotForHeader = runBlocking {
                                            owner.snapshots.fetchSnapshot().getOrThrow().bots.firstOrNull { it.botId == targetBot.botId }
                                        }
                                    },
                                )
                            }
                            "nav_empty_project" -> {
                                val snap = emptyProjectsSnapshot
                                if (snap != null) {
                                    Column(modifier = Modifier.fillMaxSize()) {
                                        NaraResponsiveNavPane(
                                            activeKey = AppDestination.Projects(),
                                            pendingConfirmCount = 0,
                                            unreadCount = 0,
                                            projects = snap.projects,
                                            projectlessSessions = snap.projectlessSessions,
                                            onSelectTab = {},
                                            onOpenDestination = {},
                                            onOpenSession = { _, _ -> },
                                            onOpenUsage = {},
                                            onCloseDrawer = {},
                                            onAddProject = {
                                                navAddProjectClicks += 1
                                                if (MobileScope.isMobileOwner(emptyGuideScope) && emptyGuideOnline) {
                                                    openAddProjectPending = true
                                                }
                                            },
                                            modifier = Modifier.height(620.dp),
                                        )
                                        HorizontalDivider(
                                            thickness = AgentFlowBorder.hairline,
                                            color = AgentFlowTokens.colors.line,
                                        )
                                        WorkspaceScreen(
                                            host = owner.host.copy(scope = emptyGuideScope),
                                            snapshot = snap,
                                            splitProjects = false,
                                            selected = null,
                                            onSelectProject = {},
                                            online = emptyGuideOnline,
                                            scope = emptyGuideScope,
                                            workspace = ownerWorkspaceVm,
                                            onRefresh = {},
                                            onSearch = {},
                                            onRequest = {},
                                            onSession = { _, _ -> },
                                            onEvidence = {},
                                            onModels = { Result.success(emptyList()) },
                                            onBack = {},
                                            onOpenDrawer = {},
                                            onAllWork = {},
                                            lastReadEpochMs = 0L,
                                            openAddProjectPending = openAddProjectPending,
                                            onConsumeOpenAddProject = { openAddProjectPending = false },
                                            onStartWithoutProject = { startWithoutProjectClicks += 1 },
                                            modifier = Modifier.weight(1f),
                                        )
                                    }
                                }
                            }
                            else -> {
                                RoomThreadScreen(
                                    state = state,
                                    installedBots = persistentListOf(),
                                    scope = MobileScope.MOBILE_STANDARD.wire,
                                    estopActive = false,
                                    hostMode = HostMode.NORMAL,
                                    nowMs = System.currentTimeMillis(),
                                    onEditInput = {},
                                    onInsertMention = {},
                                    onSendMessage = {},
                                    onRetryDelivery = {},
                                    onDiscardDelivery = {},
                                    onUpdateRoom = { _, _, _ -> },
                                    onStopRoom = { vm.stopRoom() },
                                    onStopBot = { vm.stopRoom(botId = it) },
                                    onRetry = {},
                                    onBack = {},
                                )
                            }
                        }
                    }
                }
            }
        }
        compose.runOnIdle { vm.openRoom("room-1") }
        await { vm.state.value.room != null }
        call("POST", "/api/bots/rooms/room-1/messages", """{"content":"ROOM_WAIT 점검해 줘"}""")
        waitForFile("room.started")
        await { vm.state.value.activeProgress?.botId == "bot-a" }

        val readonlyRefusal = runBlocking { staleReadonly.rooms.stopRoom("room-1", null, "bot-a") }
        val wrongBotRefusal = runBlocking { owner.rooms.stopRoom("room-1", null, "bot-b") }
        assertTrue(readonlyRefusal.isFailure)
        assertEquals("현재 응답 중인 봇이 아니어서 멈출 수 없습니다.", wrongBotRefusal.exceptionOrNull()?.message)
        assertTrue(!runBlocking { owner.rooms.getRoom("room-1").getOrThrow() }.isHalted)

        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(WorkingCopy.ACTION_STOP))
        compose.onNodeWithText(WorkingCopy.ACTION_STOP).performClick()
        compose.onNodeWithText("이 봇 멈추기").performClick()
        await { vm.state.value.room?.isHalted == true }
        assertTrue(runBlocking { owner.rooms.getRoom("room-1").getOrThrow() }.isHalted)
        compose.waitForIdle()
        compose.onAllNodesWithText("이 봇 멈추기").assertCountEquals(0)

        assertTrue(
            BotControlPolicy.canToggleBotState(
                scope = MobileScope.MOBILE_STANDARD.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                currentlyPaused = false,
            ),
        )
        assertFalse(
            BotControlPolicy.canToggleBotState(
                scope = MobileScope.MOBILE_READONLY.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                currentlyPaused = false,
            ),
        )
        assertTrue(
            BotControlPolicy.canDeleteBot(
                scope = MobileScope.MOBILE_STANDARD.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
            ),
        )
        assertFalse(
            BotControlPolicy.canDeleteBot(
                scope = MobileScope.MOBILE_READONLY.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
            ),
        )
        val readonlyBotPatch = runBlocking {
            readonlyApi.patchBot("bot-b", PatchBotRequestDto(state = "paused"))
        }
        assertFalse(readonlyBotPatch.isSuccessful)
        val liveEmptySnapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }
        assertTrue(liveEmptySnapshot.projects.isEmpty())
        val initialBotB = liveEmptySnapshot.bots.first { it.botId == "bot-b" }
        assertFalse(initialBotB.isPaused)

        compose.runOnIdle {
            activeBotForHeader = initialBotB
            botHeaderScope = MobileScope.MOBILE_STANDARD.wire
            botHeaderGrantedScope = MobileScope.MOBILE_STANDARD.wire
            botHeaderConnected = true
            batch3Surface = "bot"
        }
        compose.waitForIdle()
        compose.onNodeWithTag("bot-search-open-btn").assertIsDisplayed()
        compose.onNodeWithTag("bot-header-more-btn").assertIsDisplayed()
        compose.onAllNodesWithText("봇 삭제").assertCountEquals(0)
        compose.onAllNodesWithText("전체 봇 정지").assertCountEquals(0)
        compose.onAllNodesWithText("전체 봇 멈춤").assertCountEquals(0)
        compose.onAllNodesWithText("정리 봇").assertCountEquals(1)
        compose.onAllNodesWithText("쉬는 중").assertCountEquals(1)
        captureBatch3Pair("batch3-bot-header-normal")
        val normalBodyTop = compose.onNodeWithTag("bot-thread-body").fetchSemanticsNode().boundsInRoot.top

        compose.onNode(
            SemanticsMatcher("answer menu opener") { node ->
                val action = node.config.getOrNull(SemanticsActions.OnLongClick)
                action?.label == "답변 메뉴 열기"
            },
        ).performSemanticsAction(SemanticsActions.OnLongClick)
        compose.waitForIdle()
        compose.onNodeWithTag("answer-context-menu").assertIsDisplayed()
        compose.onAllNodesWithText("답변 메뉴").assertCountEquals(0)
        compose.onNodeWithTag("answer-menu-item-msg-copy").assertIsDisplayed().performClick()
        compose.waitForIdle()
        compose.onAllNodesWithTag("answer-context-menu").assertCountEquals(0)

        compose.onNodeWithTag("bot-search-open-btn").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("bot-search-bar").assertIsDisplayed()
        compose.onNodeWithTag("bot-search-input").assertIsFocused()
        val searchBodyTop = compose.onNodeWithTag("bot-thread-body").fetchSemanticsNode().boundsInRoot.top
        assertTrue(
            "Expected body shift <= 1px, normal=$normalBodyTop search=$searchBodyTop",
            kotlin.math.abs(searchBodyTop - normalBodyTop) <= 1f,
        )
        compose.onNodeWithTag("bot-search-prev").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithTag("bot-search-next").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithTag("bot-search-input").performTextReplacement("없는내용")
        compose.onNodeWithText("0건").assertIsDisplayed()
        compose.onNodeWithTag("bot-search-prev").assertIsNotEnabled()
        compose.onNodeWithTag("bot-search-next").assertIsNotEnabled()
        compose.onNodeWithTag("bot-search-input").performTextReplacement("점검")
        compose.onNodeWithText("2건").assertIsDisplayed()
        compose.onNodeWithTag("bot-search-prev").assertIsEnabled()
        compose.onNodeWithTag("bot-search-next").assertIsEnabled()
        compose.onNodeWithTag("bot-search-next").performClick()
        compose.onNodeWithText("1 / 2").assertIsDisplayed()
        captureBatch3Pair("batch3-bot-header-search")
        compose.onNodeWithTag("bot-search-next").performClick()
        compose.onNodeWithText("2 / 2").assertIsDisplayed()
        compose.onNodeWithTag("bot-search-prev").performClick()
        compose.onNodeWithText("1 / 2").assertIsDisplayed()
        compose.onNodeWithTag("bot-search-close").performClick()
        compose.waitForIdle()
        compose.onAllNodesWithTag("bot-search-bar").assertCountEquals(0)
        compose.onNodeWithTag("bot-search-open-btn").assertIsFocused()
        val closedBodyTop = compose.onNodeWithTag("bot-thread-body").fetchSemanticsNode().boundsInRoot.top
        assertTrue(
            "Expected closed body shift <= 1px, normal=$normalBodyTop closed=$closedBodyTop",
            kotlin.math.abs(closedBodyTop - normalBodyTop) <= 1f,
        )
        assertEquals("오프라인 초안", botComposerFlow.value.input)

        val bulkInserts = (4..40).joinToString(",") { seq ->
            "('m-b3-$seq','conv-b3-bot-b','bot-b',$seq,'user','진행 보고 $seq',${1000 + seq})"
        }
        sqlite(
            "INSERT INTO bot_chat_messages(message_id, conversation_id, bot_id, seq, role, content, created_at) VALUES $bulkInserts;",
        )
        val longThreadResp = runBlocking { ownerApi.getBotMessages("bot-b") }
        assertTrue(longThreadResp.isSuccessful)
        val longMessages = requireNotNull(longThreadResp.body()).messages
            .map { DeskMappers.mapBotChatMessage(it, botConvId) }
            .toPersistentList()
        assertEquals(40, longMessages.size)
        compose.runOnIdle { botHeaderMessages = longMessages }
        compose.waitForIdle()
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("진행 보고 40"))
        compose.waitForIdle()
        compose.onNodeWithText("진행 보고 40").assertIsDisplayed()
        compose.onNodeWithTag("bot-search-open-btn").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("bot-search-input").assertIsFocused()
        compose.onNodeWithTag("bot-search-input").performTextReplacement("점검")
        compose.waitForIdle()
        compose.onNodeWithText("2건").assertIsDisplayed()
        compose.onAllNodesWithText("진행 보고 40").assertCountEquals(0)
        compose.onNodeWithTag("bot-search-close").performClick()
        compose.waitForIdle()
        compose.onAllNodesWithTag("bot-search-bar").assertCountEquals(0)
        compose.onNodeWithTag("bot-search-open-btn").assertIsFocused()
        compose.onNodeWithText("진행 보고 40").assertIsDisplayed()

        compose.onNodeWithTag("bot-search-open-btn").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("bot-search-input").assertIsFocused()
        compose.onNodeWithTag("bot-search-input").performTextReplacement("점검")
        compose.waitForIdle()
        compose.onNodeWithTag("bot-search-next").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("1 / 2").assertIsDisplayed()
        compose.onNodeWithTag("bot-search-close").performClick()
        compose.waitForIdle()
        compose.onAllNodesWithTag("bot-search-bar").assertCountEquals(0)
        compose.onNodeWithTag("bot-search-open-btn").assertIsFocused()
        compose.onNodeWithText("이번 주 점검 결과 알려 줘").assertIsDisplayed()
        compose.onAllNodesWithText("진행 보고 40").assertCountEquals(0)

        compose.onNodeWithTag("bot-search-open-btn").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("bot-search-input").assertIsFocused()
        compose.onNodeWithTag("bot-search-close").performClick()
        compose.waitForIdle()
        compose.onAllNodesWithTag("bot-search-bar").assertCountEquals(0)
        compose.onNodeWithTag("bot-search-open-btn").assertIsFocused()
        compose.onNodeWithText("이번 주 점검 결과 알려 줘").assertIsDisplayed()
        compose.onAllNodesWithText("진행 보고 40").assertCountEquals(0)
        compose.runOnIdle { botHeaderMessages = botChatMessages }
        compose.waitForIdle()

        compose.runOnIdle { botHeaderConnected = false }
        compose.waitForIdle()
        compose.onNodeWithTag("conversation-disconnected-note").assertIsDisplayed()
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        assertEquals(0, botSendAttempts)
        assertEquals("오프라인 초안", botComposerFlow.value.input)
        compose.runOnIdle { botHeaderConnected = true }
        compose.waitForIdle()

        compose.runOnIdle {
            botHeaderScope = MobileScope.MOBILE_READONLY.wire
            botHeaderGrantedScope = MobileScope.MOBILE_STANDARD.wire
        }
        compose.waitForIdle()
        compose.onNodeWithTag("bot-header-more-btn").performClick()
        compose.onNodeWithTag("bot-header-more-menu").assertIsDisplayed()
        compose.onNodeWithTag("bot-menu-settings").assertIsDisplayed().assertIsEnabled()
        compose.onNodeWithTag("bot-menu-toggle-pause").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithTag("bot-menu-delete").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithTag("bot-menu-settings").performClick()
        compose.onNodeWithTag("bot-settings-screen").assertIsDisplayed()
        compose.onNodeWithTag("bot-settings-sheet").assertIsDisplayed()
        compose.onNodeWithTag("bot-settings-toggle-pause").performScrollTo().assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithTag("bot-settings-delete").performScrollTo().assertIsDisplayed().assertIsNotEnabled()
        compose.onNode(hasAnyAncestor(hasTestTag("bot-settings-screen")) and hasContentDescription("뒤로")).performClick()
        compose.waitForIdle()

        compose.runOnIdle {
            botHeaderScope = MobileScope.MOBILE_STANDARD.wire
            botHeaderGrantedScope = null
        }
        compose.waitForIdle()
        compose.onNodeWithTag("bot-header-more-btn").performClick()
        compose.onNodeWithTag("bot-header-more-menu").assertIsDisplayed()
        compose.onNodeWithTag("bot-menu-toggle-pause").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithTag("bot-menu-delete").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithTag("bot-menu-settings").performClick()
        compose.onNodeWithTag("bot-settings-sheet").assertIsDisplayed()
        compose.onNodeWithTag("bot-settings-toggle-pause").performScrollTo().assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithTag("bot-settings-delete").performScrollTo().assertIsDisplayed().assertIsNotEnabled()
        compose.onNode(hasAnyAncestor(hasTestTag("bot-settings-screen")) and hasContentDescription("뒤로")).performClick()
        compose.waitForIdle()

        compose.runOnIdle {
            botHeaderScope = MobileScope.MOBILE_READONLY.wire
            botHeaderGrantedScope = MobileScope.MOBILE_READONLY.wire
        }
        compose.waitForIdle()
        compose.onNodeWithTag("bot-header-more-btn").performClick()
        compose.onNodeWithTag("bot-header-more-menu").assertIsDisplayed()
        compose.onNodeWithTag("bot-menu-settings").assertIsDisplayed().assertIsEnabled()
        compose.onNodeWithTag("bot-menu-toggle-pause").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithTag("bot-menu-delete").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithTag("bot-menu-settings").performClick()
        compose.onNodeWithTag("bot-settings-sheet").assertIsDisplayed()
        compose.onNode(hasAnyAncestor(hasTestTag("bot-settings-screen")) and hasContentDescription("뒤로")).performClick()
        compose.waitForIdle()

        compose.runOnIdle {
            botHeaderScope = MobileScope.MOBILE_STANDARD.wire
            botHeaderGrantedScope = MobileScope.MOBILE_STANDARD.wire
        }
        compose.waitForIdle()
        compose.onNodeWithTag("bot-header-more-btn").performClick()
        compose.onNodeWithTag("bot-header-more-menu").assertIsDisplayed()
        compose.onNodeWithText("봇 설정").assertIsDisplayed()
        compose.onNodeWithText("봇 일시 정지").assertIsDisplayed()
        compose.onNodeWithText("봇 삭제").assertIsDisplayed()
        captureBatch3Pair("batch3-bot-header-menu")
        compose.onNodeWithTag("bot-menu-settings").performClick()
        compose.onNodeWithTag("bot-settings-sheet").assertIsDisplayed()
        captureBatch3Pair("batch3-bot-settings-sheet")
        compose.onNodeWithTag("bot-settings-toggle-pause").performScrollTo().assertIsDisplayed().assertIsEnabled().performClick()
        compose.waitForIdle()
        compose.onNodeWithText("이 봇 멈추기").assertIsDisplayed()
        compose.onNodeWithText("정리 봇에만 적용합니다. 다른 봇과 예약 설정은 그대로 유지됩니다.").assertIsDisplayed()
        captureBatch3Pair("batch3-bot-pause-confirm")
        compose.onNodeWithText("취소").performClick()
        compose.waitForIdle()
        compose.onAllNodesWithText("이 봇 멈추기").assertCountEquals(0)
        assertFalse(requireNotNull(activeBotForHeader).isPaused)
        assertFalse(runBlocking { owner.snapshots.fetchSnapshot().getOrThrow().bots.first { it.botId == "bot-b" }.isPaused })

        compose.onNodeWithTag("bot-header-more-btn").performClick()
        compose.onNodeWithTag("bot-menu-settings").performClick()
        compose.onNodeWithTag("bot-settings-sheet").assertIsDisplayed()
        compose.onNodeWithTag("bot-settings-toggle-pause").performScrollTo().assertIsDisplayed().assertIsEnabled().performClick()
        compose.waitForIdle()
        compose.onNodeWithText("이 봇 멈추기").assertIsDisplayed()
        compose.onNodeWithText("멈추기").performClick()
        await { activeBotForHeader?.isPaused == true }
        assertTrue(runBlocking { owner.snapshots.fetchSnapshot().getOrThrow().bots.first { it.botId == "bot-b" }.isPaused })

        compose.onNodeWithTag("bot-header-more-btn").performClick()
        compose.onNodeWithTag("bot-menu-settings").performClick()
        compose.onNodeWithTag("bot-settings-sheet").assertIsDisplayed()
        compose.onNodeWithText("봇 재개").assertIsDisplayed()
        compose.onNodeWithTag("bot-settings-toggle-pause").performScrollTo().performClick()
        await { activeBotForHeader?.isPaused == false }
        compose.onAllNodesWithText("이 봇 멈추기").assertCountEquals(0)
        assertFalse(runBlocking { owner.snapshots.fetchSnapshot().getOrThrow().bots.first { it.botId == "bot-b" }.isPaused })
        val settingsAppCtx = RuntimeEnvironment.getApplication()
        compose.onNodeWithTag("bot-settings-delete").performScrollTo().assertIsDisplayed().assertIsEnabled().performClick()
        compose.onNodeWithText(settingsAppCtx.getString(R.string.bot_delete_confirm_title)).assertIsDisplayed()
        compose.onNodeWithText(settingsAppCtx.getString(R.string.bot_delete_cancel_action)).performClick()
        compose.waitForIdle()

        compose.onNodeWithTag("bot-header-more-btn").performClick()
        compose.onNodeWithTag("bot-menu-toggle-pause").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("이 봇 멈추기").assertIsDisplayed()
        compose.onNodeWithText("취소").performClick()
        compose.waitForIdle()
        compose.onAllNodesWithText("이 봇 멈추기").assertCountEquals(0)
        assertFalse(requireNotNull(activeBotForHeader).isPaused)
        assertFalse(runBlocking { owner.snapshots.fetchSnapshot().getOrThrow().bots.first { it.botId == "bot-b" }.isPaused })

        compose.onNodeWithTag("bot-header-more-btn").performClick()
        compose.onNodeWithTag("bot-menu-toggle-pause").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("이 봇 멈추기").assertIsDisplayed()
        compose.onNodeWithText("멈추기").performClick()
        await { activeBotForHeader?.isPaused == true }
        assertTrue(runBlocking { owner.snapshots.fetchSnapshot().getOrThrow().bots.first { it.botId == "bot-b" }.isPaused })

        compose.onNodeWithTag("bot-header-more-btn").performClick()
        compose.onNodeWithText("봇 재개").assertIsDisplayed()
        compose.onNodeWithTag("bot-menu-toggle-pause").performClick()
        await { activeBotForHeader?.isPaused == false }
        compose.onAllNodesWithText("이 봇 멈추기").assertCountEquals(0)
        assertFalse(runBlocking { owner.snapshots.fetchSnapshot().getOrThrow().bots.first { it.botId == "bot-b" }.isPaused })

        val appCtx = RuntimeEnvironment.getApplication()
        val koCtx = appCtx.createConfigurationContext(
            Configuration(appCtx.resources.configuration).apply { setLocale(Locale.KOREAN) },
        )
        assertEquals("봇을 삭제할까요?", koCtx.getString(R.string.bot_delete_confirm_title))
        assertEquals("삭제", koCtx.getString(R.string.bot_delete_confirm_action))
        compose.onNodeWithTag("bot-header-more-btn").performClick()
        compose.onNodeWithTag("bot-menu-delete").performClick()
        compose.onNodeWithText(appCtx.getString(R.string.bot_delete_confirm_title)).assertIsDisplayed()
        compose.onNodeWithText(appCtx.getString(R.string.bot_delete_confirm_action)).performClick()
        await { activeBotForHeader == null }
        assertTrue(runBlocking { owner.snapshots.fetchSnapshot().getOrThrow().bots.none { it.botId == "bot-b" } })

        compose.runOnIdle {
            emptyProjectsSnapshot = liveEmptySnapshot
            emptyGuideOnline = true
            emptyGuideScope = MobileScope.MOBILE_STANDARD.wire
            batch3Surface = "nav_empty_project"
        }
        compose.waitForIdle()
        compose.onNodeWithTag("nav-pane-projects-row").assertIsDisplayed()
        compose.onNodeWithTag("nav-pane-add-project-btn").assertIsDisplayed()
        compose.onNodeWithTag("first-project-empty-guide").assertIsDisplayed()
        compose.onNodeWithText("첫 프로젝트를 추가하세요").assertIsDisplayed()
        compose.onNodeWithTag("first-project-add-btn").assertIsDisplayed()
        compose.onNodeWithTag("first-project-new-chat-btn").assertIsDisplayed()
        captureBatch3Pair("batch3-nav-empty-project")

        compose.onNodeWithTag("first-project-new-chat-btn").performClick()
        assertEquals(1, startWithoutProjectClicks)
        compose.onNodeWithTag("nav-pane-add-project-btn").performClick()
        assertEquals(1, navAddProjectClicks)
        compose.onNodeWithTag("local-project-path-input").assertIsDisplayed()
        compose.onNodeWithContentDescription("닫기").performClick()
        compose.waitForIdle()

        compose.runOnIdle { emptyGuideScope = MobileScope.MOBILE_READONLY.wire }
        compose.waitForIdle()
        compose.onNodeWithText("보기만 권한에서는 프로젝트를 추가할 수 없어요.").assertIsDisplayed()
        compose.onAllNodesWithTag("first-project-add-btn").assertCountEquals(0)
        compose.onAllNodesWithTag("first-project-new-chat-btn").assertCountEquals(0)

        compose.runOnIdle {
            emptyGuideScope = MobileScope.MOBILE_STANDARD.wire
            emptyGuideOnline = false
        }
        compose.waitForIdle()
        compose.onNodeWithText("컴퓨터가 연결되면 첫 프로젝트를 추가할 수 있어요.").assertIsDisplayed()
        compose.onAllNodesWithTag("first-project-add-btn").assertCountEquals(0)
    }

    @Test
    fun aRealServerWithoutThePersonalActionSwitchRefusesTheResultCheck() {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val refused = runBlocking { owner.personal.reconcilePersonalAction("pa-missing") }
        assertEquals("personal_assist.action", (refused as PersonalAssistResult.CapabilityUnavailable).capability)
    }

    @Test
    fun aRealPersonalActionRunsOnceFromTheScreenAndItsUnknownResultCanBeChecked() {
        call(
            "POST",
            "/api/bots",
            """{"botId":"bot-a","slug":"bot-a","displayName":"비서 봇","role":"ops","agentHarness":"claude","model":"claude-test-model"}""",
        )
        call(
            "POST",
            "/api/connectors",
            """{"id":"slack-2559","kind":"slack","label":"팀 메신저","transportMode":"webhook","state":"connected","config":{"apiBaseUrl":"https://connector.invalid/api"},"secrets":{"botToken":"synthetic-2559"}}""",
        )
        seedPersonalConnection()
        val scope = """"connectionId":"pc-2559","botId":"bot-a","conversationId":"conv-2559","actionKind":"channel.send""""
        call("PUT", "/api/personal-connections/action-permission", """{$scope,"allow":true}""")
        val actionId = call(
            "POST",
            "/api/personal-connections/actions/propose",
            """{$scope,"deviceScope":"owner_devices","payload":{"channelId":"C_OPS","text":"점검을 마쳤습니다"}}""",
        ).getValue("action").jsonObject.text("actionId")
        call("POST", "/api/personal-connections/actions/$actionId/request-approval", "{}")

        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        val vm = PersonalAssistantViewModel(owner.personal, NoCalendar, NoContacts)
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                PersonalAssistantScreen(
                    state = state,
                    onRefresh = vm::refreshAll,
                    onCalendarPermissionResult = {},
                    onToggleCalendar = {},
                    onPrepareCalendarPreview = {},
                    onPrepareContactPreview = { _, _ -> },
                    onConfirmShareConsent = {},
                    onCancelConsentPreview = {},
                    onDenyDeviceQuery = {},
                    onRequestBiometricForAction = {},
                    onRejectAction = {},
                    onExecuteAction = vm::executeAction,
                    onReconcileAction = vm::reconcileAction,
                    onWebHandoffSessionInputChange = {},
                    onRefreshWebHandoffStatus = {},
                    onBack = {},
                )
            }
        }
        fun stored(): PersonalActionSummaryModel =
            (runBlocking { owner.personal.getPersonalAction(actionId) } as PersonalAssistResult.Success).value
        fun tap(tag: String) {
            compose.onNodeWithTag("personal_assistant_screen").performScrollToNode(hasTestTag(tag))
            compose.onNodeWithTag(tag).performClick()
        }

        compose.runOnIdle { vm.refreshAll() }
        await { vm.state.value.actions.any { it.actionId == actionId } }
        compose.waitForIdle()
        assertTrue(vm.state.value.capabilities.verified)
        assertFalse(vm.state.value.capabilities.webHandoff)
        compose.onAllNodesWithTag("personal_web_handoff_card").assertCountEquals(0)
        compose.onAllNodesWithText("웹 로그인 인계 상태").assertCountEquals(0)
        compose.onAllNodesWithText("소유자 컴퓨터 화면에서 계속").assertCountEquals(0)
        compose.runOnIdle { vm.refreshWebHandoffStatus("ws-e2e-check") }
        compose.waitForIdle()
        assertEquals(PersonalWebHandoffState.UNAVAILABLE, vm.state.value.webHandoffStatus.state)
        compose.runOnIdle { vm.approveActionAfterBiometric(vm.state.value.actions.single()) }
        await { vm.state.value.actions.single().effectiveState == PersonalActionState.APPROVED_AWAITING_EXECUTE }
        val approved = stored()
        val refused = runBlocking { staleReadonly.personal.executePersonalAction(approved) }
        assertTrue(refused.toString(), refused is PersonalAssistResult.Forbidden || refused is PersonalAssistResult.OwnerHostRequired)
        assertEquals(PersonalActionState.APPROVED_AWAITING_EXECUTE, stored().effectiveState)

        tap("personal_execute_action_$actionId")
        await { vm.state.value.actions.single().effectiveState == PersonalActionState.OUTCOME_UNCERTAIN }
        assertEquals(PersonalActionState.OUTCOME_UNCERTAIN, stored().effectiveState)
        compose.onAllNodesWithTag("personal_execute_action_$actionId").assertCountEquals(0)

        await { actionId !in vm.state.value.busyActionIds }
        tap("personal_reconcile_action_$actionId")
        await { vm.state.value.error == "아직 외부 결과를 확정하지 못했습니다. 잠시 후 다시 확인해 주세요." }
        assertEquals(PersonalActionState.OUTCOME_UNCERTAIN, stored().effectiveState)
        val attempts = call("GET", "/api/personal-connections/actions/$actionId/audit").toString()
        assertEquals(attempts, 1, Regex("\"dispatch_attempted\"").findAll(attempts).count())
    }

    @Test
    fun aRealNotificationOpensItsSessionFromTheScreen() {
        val sessionId = createSession("배포")
        call("POST", "/api/sessions/$sessionId/messages", """{"text":"배포해 줘"}""")
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        fun load(): DeskSnapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }
        var snapshot by mutableStateOf(load())
        await {
            snapshot = load()
            snapshot.notifications.any { it.sessionId == sessionId }
        }
        val entry = snapshot.notifications.first { it.sessionId == sessionId }
        val opened = mutableListOf<NotificationEntryRoute>()
        compose.setContent {
            AgentFlowTheme {
                NotificationsScreen(
                    entries = snapshot.notifications,
                    connected = true,
                    filter = NotificationFilter.ALL,
                    lastReadEpochMs = 0L,
                    nowMs = System.currentTimeMillis(),
                    onSelectFilter = {},
                    onMarkAllRead = {},
                    routeFor = { NotificationEntryRouteResolver.resolve(it, snapshot) },
                    onOpenRoute = { opened += it },
                    onBack = {},
                )
            }
        }
        compose.onNode(hasText(entry.title, substring = true) and hasClickAction()).performScrollTo().performClick()
        val route = compose.runOnIdle { opened.single() } as NotificationEntryRoute.ProjectSession
        assertEquals(sessionId, route.sessionId)
        assertEquals("배포", runBlocking { owner.sessions.loadSession(route.sessionId).getOrThrow() }.session.title)
    }

    @Test
    fun switchingAndRemovingRealComputersMovesRequestsAndForgetsTheToken() {
        Security.addProvider(SoftwareAndroidKeyStore)
        val context = RuntimeEnvironment.getApplication()
        val first = desks.first()
        val second = startDesk()
        val firstSession = createSession("첫째 컴퓨터 작업", first)
        val secondSession = createSession("둘째 컴퓨터 작업", second)
        val registry = ActiveHostRegistry()
        val api = NetworkModule.provideApiService(
            NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json),
        )
        val store = EncryptedHostProfileStore(context, KeystoreTokenCipher(), json)
        val hosts = HostConnectionRepositoryImpl(
            store,
            registry,
            NetworkModule.provideUnauthenticatedApiService(NetworkModule.provideUnauthenticatedOkHttpClient(), json),
            AndroidVpnTransportMonitor(context),
            api,
            object : BiometricKeyProvider {
                override fun publicKeyBase64(): String? = null
            },
            json,
            SessionExpiry(),
        )
        val sessions = ProjectSessionRepositoryImpl(hosts, api)
        fun title(sessionId: String) = runBlocking { sessions.loadSession(sessionId) }.getOrNull()?.session?.title
        fun pair(desk: LiveDesk): HostProfile {
            val issued = call("POST", "/api/network/mobile-pair", """{"scope":"${MobileScope.MOBILE_STANDARD.wire}","allowLoopback":true}""", desk = desk)
            val payload = PairingPayload(
                primaryBaseUrl = desk.baseUrl,
                tailscaleHost = null,
                lanHost = null,
                pairingCodeOrToken = issued.text("code"),
                environmentId = issued.text("environmentId"),
                scope = MobileScope.MOBILE_STANDARD.wire,
                serverVersion = null,
                agUiTemplate = "/api/ag-ui/bots/{botId}/stream",
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                isExchangeCode = true,
            )
            return runBlocking { hosts.pairFromPayload(payload, "wiring").getOrThrow() }
        }
        val firstHost = pair(first)
        val secondHost = pair(second)
        assertEquals("둘째 컴퓨터 작업", title(secondSession))
        assertEquals(null, title(firstSession))

        val vm = ConnectionViewModel(hosts, ConnectRemoteHostUseCase(hosts))
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                RegisteredHostsCard(
                    hosts = state.profiles,
                    activeHostId = state.activeProfile?.id,
                    busy = state.isBusy,
                    onSwitchHost = vm::switchHost,
                    onRemoveHost = vm::removeHost,
                )
            }
        }
        await { vm.state.value.profiles.size == 2 && !vm.state.value.isBusy }
        compose.onNodeWithTag("settings-host-switch-${firstHost.id}").performClick()
        await { vm.state.value.activeProfile?.id == firstHost.id && !vm.state.value.isBusy }
        assertEquals("첫째 컴퓨터 작업", title(firstSession))
        assertEquals(null, title(secondSession))

        compose.onNodeWithTag("settings-host-remove-${secondHost.id}").performClick()
        compose.onNodeWithText("지우기").performClick()
        await { vm.state.value.profiles.map { it.id } == listOf(firstHost.id) && !vm.state.value.isBusy }
        assertEquals(null, runBlocking { store.readToken(secondHost.id) })
        assertEquals("첫째 컴퓨터 작업", title(firstSession))

        compose.onNodeWithTag("settings-host-remove-${firstHost.id}").performClick()
        compose.onNodeWithText("지우기").performClick()
        await { vm.state.value.profiles.isEmpty() && vm.state.value.activeProfile == null && !vm.state.value.isBusy }
        assertEquals(null, runBlocking { store.readToken(firstHost.id) })
        assertEquals(null, title(firstSession))
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun remoteSessionChangesAndArchiveUpdateWithoutRefreshAndInboxResolvePersistsOnServer() {
        val sessionId = createSession("처음 제목")
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"claude","account":"default","model":"claude-remote-model"}]}}""",
        )
        sqlite(
            "INSERT INTO inbox_items(id,kind,status,title,created_at,updated_at,notify) VALUES " +
                "('ib-3375','info','open','원격 확인 알림','2026-12-25T00:00:00Z','2026-12-25T00:00:00Z','inbox')," +
                "('ib-3375-q','question','open','질문 알림','2026-12-25T00:01:00Z','2026-12-25T00:01:00Z','needs_you')," +
                "('ib-3375-a','approval','open','승인 알림','2026-12-25T00:02:00Z','2026-12-25T00:02:00Z','needs_you')," +
                "('ib-3375-c','conflict','open','충돌 알림','2026-12-25T00:03:00Z','2026-12-25T00:03:00Z','needs_you');",
        )
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val owner = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val registry = ActiveHostRegistry().apply {
            update(owner.host.baseUrl, token, owner.host.id, owner.host.pairedAtEpochMs)
        }
        val hostsRepo = InMemoryHostRepository(listOf(owner.host), token)
        val sessionExpiry = SessionExpiry()
        val scheduleHttpCalls = AtomicInteger(0)
        val overviewHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)).newBuilder()
            .addNetworkInterceptor { chain ->
                val path = chain.request().url.encodedPath
                if ("/schedules" in path || "/schedule-drafts" in path) {
                    scheduleHttpCalls.incrementAndGet()
                }
                chain.proceed(chain.request())
            }
            .build()
        val overviewRetrofit = NetworkModule.provideRetrofit(overviewHttp, json)
        val overviewApi = NetworkModule.provideApiService(overviewRetrofit)
        val workspaceApi = NetworkModule.provideWorkspaceApi(overviewRetrofit)
        val workspace = WorkspaceRepository(hostsRepo, registry, workspaceApi, sessionExpiry) { error("unused") }
        val overviewRepo = SessionOverviewRepositoryImpl(hostsRepo, overviewApi, workspace, registry, sessionExpiry)
        val overviewVm = SessionOverviewViewModel(overviewRepo)
        val baseRealtime = DeskRealtimeRepositoryImpl(
            hostsRepo,
            DeskRealtimeClient(overviewHttp),
            registry,
            sessionExpiry,
        )
        val wsConnected = AtomicBoolean(false)
        val realtime = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = baseRealtime.observeEvents()
            override fun observeSessionEvents(): Flow<DeskRealtimeEvent> =
                baseRealtime.observeSessionEvents().onEach { event ->
                    if (event is DeskRealtimeEvent.Reconnected) wsConnected.set(true)
                }
        }
        val conversation = ProjectSessionViewModel(
            repository = owner.sessions,
            realtimeRepository = realtime,
            activePollIntervalMs = 600_000L,
            idlePollIntervalMs = 600_000L,
        )
        val readStore = object : NotificationReadStore {
            private val cursor = MutableStateFlow(0L)
            override val lastReadEpochMs: StateFlow<Long> = cursor
            override fun markAllRead(nowEpochMs: Long) {
                cursor.value = nowEpochMs
            }
        }
        val notificationsVm = NotificationsViewModel(readStore, owner.snapshots)
        val snapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }
        assertTrue(snapshot.notifications.any { it.id == "ib-3375" && it.isOpen })
        assertTrue(snapshot.sessionSchedulesAvailable)
        var screenMode by mutableStateOf("session")
        var darkThemeMode by mutableStateOf(false)
        var stopOnlySnapshotOverride by mutableStateOf<SessionSchedulesSnapshot?>(null)
        var rejectedReloadVmOverride by mutableStateOf<SessionOverviewViewModel?>(null)
        var batch2ModelOptionsOverride by mutableStateOf<List<ChatModelOption>>(emptyList())
        var batch2DroppedSummaryOverride by mutableStateOf(DroppedModelsSummary.EMPTY)
        var batch2LiveHostOverride by mutableStateOf(owner.host)
        var batch2LiveHostOnline by mutableStateOf(true)
        var batch2LiveSettingsReachable by mutableStateOf(true)
        var batch2ReadOnlyCliOnline by mutableStateOf(false)
        var inboxResolved by mutableStateOf(false)
        val evidenceDir = (System.getenv("AF_EVIDENCE_DIR") ?: System.getProperty("af.evidence.dir"))
            ?.takeIf { it.isNotBlank() }
            ?.let(::File)
        val p1EvidenceDir = (System.getenv("AF_P1_EVIDENCE_DIR") ?: System.getProperty("af.p1.evidence.dir"))
            ?.takeIf { it.isNotBlank() }
            ?.let(::File)
        var p1UsageFooterState by mutableStateOf(resolveNaraUsageFooterState(listOf(0, 48)))
        var p1UpdateNoticeLabel by mutableStateOf<String?>("확인된 새 CLI 업데이트 있음")
        var p1HasCliUpdate by mutableStateOf(true)
        var p1EarlierTurnsState by mutableStateOf(EarlierTurnsState.IDLE)
        var p1OpenedLiveAgentTargets by mutableStateOf<List<SessionAgentTarget>>(emptyList())

        val workspaceVm = WorkspaceViewModel(workspace, DevicePrefs(RuntimeEnvironment.getApplication()))
        val offlineUpdatesOverview = HostUpdatesOverview(
            serverUpdate = ServerDeskUpdateStatus(
                currentVersion = "0.9.0",
                latestVersion = "0.9.0",
                checkConfigured = true,
                checkEnabled = true,
            ),
            providerCliTools = persistentListOf(
                ProviderCliToolStatus(
                    provider = ProviderId("claude"),
                    providerName = "Claude",
                    installState = CliInstallState.READY,
                    installed = true,
                    currentVersion = "1.0.0",
                    latestVersion = "1.0.0",
                    checkStatus = CliUpdateCheckStatus.UP_TO_DATE,
                ),
            ),
        )

        fun captureThemePairTo(outDir: File?, baseName: String) {
            val targetDir = outDir ?: return
            targetDir.mkdirs()
            listOf(false to "light", true to "dark").forEach { (dark, suffix) ->
                compose.runOnIdle { darkThemeMode = dark }
                compose.waitForIdle()
                val bitmap = compose.runOnIdle {
                    val views = WindowInspector.getGlobalWindowViews().filter { it.width > 0 && it.height > 0 }
                    val rootView = views.first()
                    val rootLoc = IntArray(2)
                    rootView.getLocationOnScreen(rootLoc)
                    Bitmap.createBitmap(rootView.width, rootView.height, Bitmap.Config.ARGB_8888).also { bmp ->
                        val canvas = Canvas(bmp)
                        views.forEach { view ->
                            val loc = IntArray(2)
                            view.getLocationOnScreen(loc)
                            canvas.save()
                            canvas.translate((loc[0] - rootLoc[0]).toFloat(), (loc[1] - rootLoc[1]).toFloat())
                            view.draw(canvas)
                            canvas.restore()
                        }
                    }
                }
                FileOutputStream(File(targetDir, "$baseName-$suffix.png")).use { out ->
                    bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
                }
            }
            compose.runOnIdle { darkThemeMode = false }
            compose.waitForIdle()
        }

        fun captureThemePair(baseName: String) = captureThemePairTo(evidenceDir, baseName)

        fun captureP1Pair(baseName: String) = captureThemePairTo(p1EvidenceDir, "$baseName-360dp")

        try {
            compose.setContent {
                AgentFlowTheme(darkTheme = darkThemeMode) {
                    CompositionLocalProvider(LocalCursorBlinkEnabled provides false) {
                        when (screenMode) {
                            "inbox" -> {
                                val notifState by notificationsVm.state.collectAsState()
                                val lastRead by notificationsVm.lastReadEpochMs.collectAsState()
                                NotificationsScreen(
                                    entries = snapshot.notifications,
                                    connected = true,
                                    filter = notifState.filter,
                                    lastReadEpochMs = lastRead,
                                    nowMs = System.currentTimeMillis(),
                                    onSelectFilter = notificationsVm::selectFilter,
                                    onMarkAllRead = notificationsVm::markAllRead,
                                    routeFor = { null },
                                    onOpenRoute = {},
                                    onBack = {},
                                    writable = true,
                                    busyIds = notifState.busyIds,
                                    actionError = notifState.actionError,
                                    onResolve = { id, status ->
                                        notificationsVm.resolveItem(id, status) { inboxResolved = true }
                                    },
                                )
                            }
                            "overview_disabled" -> {
                                val ovState by overviewVm.state.collectAsState()
                                HostResourcesSheetBody(
                                    state = HostResourcesUiState(sheetOpen = true),
                                    currentProjectId = null,
                                    overview = SessionOverviewBindings(
                                        data = ovState.data,
                                        onOpenSchedules = null,
                                    ),
                                )
                            }
                            "schedules_sheet" -> {
                                val ovState by overviewVm.state.collectAsState()
                                SessionSchedulesSheet(
                                    snapshot = ovState.data.schedules,
                                    busyId = ovState.scheduleBusyId,
                                    errorMessage = ovState.scheduleError,
                                    errorTitle = ovState.scheduleErrorTitle,
                                    isLoading = ovState.schedulesLoading,
                                    loadError = ovState.schedulesLoadError ?: ovState.data.schedulesLoadError,
                                    reloadFailedAfterWrite = ovState.scheduleReloadFailed,
                                    onRetryLoad = overviewVm::refreshSchedules,
                                    onConfirmDraft = overviewVm::confirmScheduleDraft,
                                    onCancelDraft = overviewVm::cancelScheduleDraft,
                                    onPauseSchedule = overviewVm::pauseSchedule,
                                    onResumeSchedule = overviewVm::resumeSchedule,
                                    onRunScheduleNow = overviewVm::runScheduleNow,
                                    onDeleteSchedule = overviewVm::deleteSchedule,
                                    onDismiss = overviewVm::closeSchedulesSheet,
                                )
                            }
                            "schedules_stop_only" -> {
                                val customSnapshot = stopOnlySnapshotOverride ?: SessionSchedulesSnapshot()
                                SessionSchedulesSheet(
                                    snapshot = customSnapshot,
                                    busyId = null,
                                    errorMessage = null,
                                    onConfirmDraft = {},
                                    onCancelDraft = {},
                                    onPauseSchedule = {},
                                    onResumeSchedule = {},
                                    onRunScheduleNow = {},
                                    onDeleteSchedule = {},
                                    onDismiss = {},
                                )
                            }
                            "batch2_model_picker" -> {
                                val snackbar = remember { SnackbarHostState() }
                                val favoritesSource = remember {
                                    FavoriteModelsSource(models = emptySet(), onToggle = {})
                                }
                                CompositionLocalProvider(LocalFavoriteModels provides favoritesSource) {
                                    Surface(
                                        modifier = Modifier.fillMaxSize(),
                                        color = AgentFlowTokens.colors.bg,
                                    ) {
                                        ChatModelPickerContent(
                                            result = Result.success(batch2ModelOptionsOverride),
                                            selected = batch2ModelOptionsOverride.firstOrNull(),
                                            currentModel = batch2ModelOptionsOverride.firstOrNull()?.model,
                                            permission = null,
                                            refresh = null,
                                            retryEnabled = false,
                                            snackbar = snackbar,
                                            onRetry = {},
                                            onSelectModel = {},
                                            onSelectEffort = {},
                                            onBack = {},
                                            currentProvider = batch2ModelOptionsOverride.firstOrNull()?.provider,
                                            currentAccountId = batch2ModelOptionsOverride.firstOrNull()?.accountId,
                                            showServiceTier = true,
                                            droppedModels = batch2DroppedSummaryOverride,
                                        )
                                    }
                                }
                            }
                            "batch2_accounts" -> {
                                Surface(
                                    modifier = Modifier.fillMaxSize(),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    Column(
                                        modifier = Modifier
                                            .fillMaxSize()
                                            .verticalScroll(rememberScrollState())
                                            .padding(AgentFlowSpacing.s4u),
                                    ) {
                                        AccountFailoverSectionPanel(
                                            stateProvider = {
                                                AccountFailoverUiState(
                                                    slices = persistentListOf(
                                                        ProviderFailoverSlice(
                                                            provider = ProviderId("local-cli"),
                                                            providerName = "로컬 CLI",
                                                            usesLogin = false,
                                                            autoRotateSupported = false,
                                                        ),
                                                    ),
                                                )
                                            },
                                            onRetryLoad = {},
                                            hostName = owner.host.displayName,
                                            management = AccountManagementEntry(
                                                onManage = { _, _ -> },
                                                onAdd = {},
                                            ),
                                        )
                                    }
                                }
                            }
                            "batch2_updates_offline" -> {
                                Surface(
                                    modifier = Modifier.fillMaxSize(),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    Column(
                                        modifier = Modifier
                                            .fillMaxSize()
                                            .verticalScroll(rememberScrollState())
                                            .padding(AgentFlowSpacing.s4u),
                                    ) {
                                        UpdateStatusSection(
                                            host = owner.host,
                                            fallbackServerVersion = "0.9.0",
                                            updatesState = UpdatesUiState(
                                                overview = offlineUpdatesOverview,
                                                activeScope = owner.host.scope,
                                            ),
                                            onRefreshUpdates = {},
                                            isOnline = false,
                                        )
                                    }
                                }
                            }
                            "batch2_updates_cli_mobile" -> {
                                Surface(
                                    modifier = Modifier.fillMaxSize(),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    Column(
                                        modifier = Modifier
                                            .fillMaxSize()
                                            .verticalScroll(rememberScrollState())
                                            .padding(AgentFlowSpacing.s4u),
                                    ) {
                                        ProviderCliUpdatesReadOnlySection(
                                            host = owner.host,
                                            updatesState = UpdatesUiState(
                                                overview = offlineUpdatesOverview,
                                                activeScope = owner.host.scope,
                                            ),
                                            onRefreshUpdates = {},
                                            showRefreshButton = true,
                                            isOnline = false,
                                        )
                                    }
                                }
                            }
                            "batch2_updates_cli_mobile_readonly" -> {
                                Surface(
                                    modifier = Modifier.fillMaxSize(),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    Column(
                                        modifier = Modifier
                                            .fillMaxSize()
                                            .verticalScroll(rememberScrollState())
                                            .padding(AgentFlowSpacing.s4u),
                                    ) {
                                        ProviderCliUpdatesReadOnlySection(
                                            host = owner.host.copy(scope = MobileScope.MOBILE_READONLY.wire),
                                            updatesState = UpdatesUiState(
                                                overview = offlineUpdatesOverview,
                                                activeScope = MobileScope.MOBILE_READONLY.wire,
                                            ),
                                            onRefreshUpdates = {},
                                            showRefreshButton = true,
                                            isOnline = batch2ReadOnlyCliOnline,
                                        )
                                    }
                                }
                            }
                            "batch2_live_disconnect_settings" -> {
                                Surface(
                                    modifier = Modifier.fillMaxSize(),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    SettingsScreen(
                                        host = batch2LiveHostOverride,
                                        serverVersion = snapshot.serverVersion,
                                        reachable = batch2LiveSettingsReachable,
                                        prefs = DevicePrefsState(),
                                        onNotifications = {},
                                        onReadAloud = {},
                                        onQuietHours = {},
                                        onQuietRange = { _, _ -> },
                                        onDisplayMode = {},
                                        onFollowUps = {},
                                        onProjects = {},
                                        onSchedules = {},
                                        onBots = {},
                                        writable = true,
                                        workspace = workspaceVm,
                                        onOpenScope = {},
                                        onOpenUsage = {},
                                        onOpenIncidents = {},
                                        onOpenReference = {},
                                        onOpenPairing = {},
                                        onSignOut = {},
                                        devices = Loadable.Loaded(DeviceOverview(emptyList(), apnsEnabled = false, fcmEnabled = false)),
                                        nowMs = System.currentTimeMillis(),
                                        onLoadDevices = {},
                                        onRevokeCurrentDevice = {},
                                        onRegisterBiometric = {},
                                        onBack = {},
                                        updatesState = UpdatesUiState(
                                            overview = offlineUpdatesOverview,
                                            activeScope = batch2LiveHostOverride.scope,
                                        ),
                                        onRefreshUpdates = {},
                                    )
                                }
                            }
                            "batch2_live_disconnect_app_updates" -> {
                                Surface(
                                    modifier = Modifier.fillMaxSize(),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    AppReleaseUpdateScreen(
                                        state = AppReleaseUpdateUiState(),
                                        onCheckForUpdates = {},
                                        onToggleReleaseNotes = {},
                                        onOpenGuideSheet = {},
                                        onCloseGuideSheet = {},
                                        onToggleDefer = {},
                                        onToggleAlerts = {},
                                        onBack = {},
                                        host = batch2LiveHostOverride,
                                        updatesState = UpdatesUiState(
                                            overview = offlineUpdatesOverview,
                                            activeScope = batch2LiveHostOverride.scope,
                                        ),
                                        onRefreshUpdates = {},
                                        isOnline = batch2LiveHostOnline,
                                    )
                                }
                            }
                            "batch2_updates_cli_ssh" -> {
                                Surface(
                                    modifier = Modifier.fillMaxSize(),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    Column(
                                        modifier = Modifier
                                            .fillMaxSize()
                                            .verticalScroll(rememberScrollState())
                                            .padding(AgentFlowSpacing.s4u),
                                    ) {
                                        ProviderCliUpdatesReadOnlySection(
                                            host = owner.host.copy(scope = "ssh-attach"),
                                            updatesState = UpdatesUiState(
                                                overview = offlineUpdatesOverview,
                                                activeScope = "ssh-attach",
                                            ),
                                            onRefreshUpdates = {},
                                            showRefreshButton = true,
                                            isOnline = false,
                                        )
                                    }
                                }
                            }
                            "batch2_settings_unsupported" -> {
                                Surface(
                                    modifier = Modifier.fillMaxSize(),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    Column(
                                        modifier = Modifier
                                            .fillMaxSize()
                                            .verticalScroll(rememberScrollState())
                                            .padding(AgentFlowSpacing.s4u),
                                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                                    ) {
                                        AccountFields(
                                            providers = listOf(
                                                ProviderEntry(ProviderId("login-cli"), "로그인 CLI", usesLogin = true),
                                                ProviderEntry(ProviderId("local-cli"), "로컬 CLI", usesLogin = false),
                                            ),
                                            provider = "login-cli",
                                            name = "work",
                                            busy = false,
                                            onProvider = {},
                                            onName = {},
                                        )
                                        ImageEnginePickerFields(
                                            engines = listOf(
                                                ImageEngine(id = "local-img", label = "로컬 이미지", available = true, active = true),
                                                ImageEngine(id = "imagen", label = "Imagen", available = false, active = false),
                                            ),
                                            selected = "auto",
                                            writable = true,
                                            busy = false,
                                            onSelect = {},
                                        )
                                    }
                                }
                            }
                            "batch2_attachment_sidechat_unsupported" -> {
                                Surface(
                                    modifier = Modifier.fillMaxSize(),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    ChatAttachmentSheet(
                                        onDismiss = {},
                                        onTakePhoto = {},
                                        onPickPhoto = {},
                                        onPickFile = {},
                                        showSideChat = true,
                                        sideChatEnabled = false,
                                        sideChatSubtitle = "현재 대화에서는 잠깐 물어보기를 지원하지 않아요.",
                                        onOpenSideChat = null,
                                    )
                                }
                            }
                            "batch2_settings_voice" -> {
                                Surface(
                                    modifier = Modifier.fillMaxSize(),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    SettingsScreen(
                                        host = owner.host,
                                        serverVersion = snapshot.serverVersion,
                                        reachable = false,
                                        prefs = DevicePrefsState(),
                                        onNotifications = {},
                                        onReadAloud = {},
                                        onQuietHours = {},
                                        onQuietRange = { _, _ -> },
                                        onDisplayMode = {},
                                        onFollowUps = {},
                                        onProjects = {},
                                        onSchedules = {},
                                        onBots = {},
                                        writable = true,
                                        workspace = workspaceVm,
                                        onOpenScope = {},
                                        onOpenUsage = {},
                                        onOpenIncidents = {},
                                        onOpenReference = {},
                                        onOpenPairing = {},
                                        onSignOut = {},
                                        devices = Loadable.Loaded(DeviceOverview(emptyList(), apnsEnabled = false, fcmEnabled = false)),
                                        nowMs = System.currentTimeMillis(),
                                        onLoadDevices = {},
                                        onRevokeCurrentDevice = {},
                                        onRegisterBiometric = {},
                                        onBack = {},
                                        updatesState = UpdatesUiState(
                                            overview = offlineUpdatesOverview,
                                            activeScope = owner.host.scope,
                                        ),
                                        onRefreshUpdates = {},
                                    )
                                }
                            }
                            "p1_approval_toast" -> {
                                val p1Approval = SessionToolApproval(
                                    approvalId = "p1-u20-approval-1",
                                    sessionId = sessionId,
                                    turnId = "turn-p1-1",
                                    provider = "claude",
                                    requestId = "req-p1-1",
                                    toolName = "Bash",
                                    toolInput = json.parseToJsonElement("""{"command":"echo ok\u202Erm -rf /tmp/demo"}"""),
                                    riskLevel = ToolApprovalRiskLevel.HIGH,
                                    mobileApprovable = true,
                                    actionHash = "a".repeat(64),
                                    status = "pending",
                                    decision = null,
                                    decisionReason = null,
                                    decidedBy = null,
                                    createdAt = "2027-01-02T00:00:00Z",
                                    expiresAt = "2099-01-01T00:00:00Z",
                                    decidedAt = null,
                                    consumedAt = null,
                                    securityWarning = "고위험 셸 명령이 포함돼 있어요.",
                                )
                                Surface(
                                    modifier = Modifier.fillMaxSize().testTag("p1-surface-root"),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    Column(
                                        modifier = Modifier.fillMaxSize().padding(AgentFlowSpacing.s3u),
                                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                                    ) {
                                        FailoverToastBanner(
                                            event = DeskRealtimeEvent.ProviderFailover(
                                                scope = "session",
                                                reason = "rate_limit",
                                                fromProvider = "claude",
                                                fromAccountLabel = "주 계정",
                                                toProvider = "claude",
                                                toAccountLabel = "예비 계정",
                                                resetsAt = null,
                                                targetId = sessionId,
                                                projectId = null,
                                                title = "계정을 자동으로 바꿨어요",
                                                body = "주 계정 한도 도달로 예비 계정으로 전환했어요.",
                                                timestampEpochMs = System.currentTimeMillis(),
                                            ),
                                            providers = snapshot.providers,
                                            onOpenSettings = {},
                                            onDismiss = {},
                                        )
                                        Column(
                                            modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()),
                                        ) {
                                            SessionToolApprovalsSection(
                                                state = SessionParityUiState(
                                                    sessionId = sessionId,
                                                    toolApprovals = persistentListOf(p1Approval),
                                                ),
                                                scope = MobileScope.MOBILE_STANDARD.wire,
                                                nowMs = System.currentTimeMillis(),
                                                onRefresh = {},
                                                onDecide = { _, _ -> },
                                            )
                                        }
                                    }
                                }
                            }
                            "p1_nav_drawer" -> {
                                val pinnedProject = RegisteredProject(
                                    projectId = "proj-p1-1",
                                    name = "모바일 디자인 방어",
                                    sessions = persistentListOf(
                                        ProjectSessionSummary(
                                            sessionId = "sess-pinned-1",
                                            projectId = "proj-p1-1",
                                            title = "아주 긴 고정 스레드 제목이 우측 여백을 넘치지 않는지 검증하는 대화",
                                            status = "idle",
                                            pinnedAt = "2027-01-02T00:00:00Z",
                                        ),
                                    ),
                                )
                                Surface(
                                    modifier = Modifier.fillMaxSize().testTag("p1-surface-root"),
                                    color = AgentFlowTokens.colors.s1,
                                ) {
                                    NaraResponsiveNavPane(
                                        activeKey = AppDestination.Home,
                                        pendingConfirmCount = 2,
                                        unreadCount = 1,
                                        projects = listOf(pinnedProject),
                                        onSelectTab = {},
                                        onOpenDestination = {},
                                        onOpenSession = { _, _ -> },
                                        onOpenUsage = {},
                                        onCloseDrawer = {},
                                        onToggleSessionPin = { _, _ -> },
                                        pinEnabled = true,
                                        updateNoticeLabel = p1UpdateNoticeLabel,
                                        hasCliUpdate = p1HasCliUpdate,
                                        usageFooterState = p1UsageFooterState,
                                    )
                                }
                            }
                            "p1_earlier_turns" -> {
                                val sampleEarlierMessages = listOf(
                                    ProjectSessionMessage(
                                        messageId = "p1-ctx-user-1",
                                        role = BotChatRole.USER,
                                        content = "이전 배포 체크리스트 결과를 요약해 줘.",
                                    ),
                                    ProjectSessionMessage(
                                        messageId = "p1-ctx-assistant-1",
                                        role = BotChatRole.ASSISTANT,
                                        content = "최근 20턴을 먼저 표시하고 있어요. 위 버튼으로 이전 14개 턴을 이어서 불러올 수 있어요.",
                                    ),
                                )
                                Surface(
                                    modifier = Modifier.fillMaxSize().testTag("p1-surface-root"),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    Column(
                                        modifier = Modifier.fillMaxSize().padding(AgentFlowSpacing.s4u),
                                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                                    ) {
                                        ProjectSessionEarlierTurnsControl(
                                            hasEarlierTurns = p1EarlierTurnsState != EarlierTurnsState.START_REACHED,
                                            earlierTurnsCount = 14,
                                            earlierTurnsState = p1EarlierTurnsState,
                                            errorMessage = if (p1EarlierTurnsState == EarlierTurnsState.FAILED) "네트워크 시간 초과" else null,
                                            disabled = false,
                                            hasSearchWindow = false,
                                            onLoadEarlierTurns = {},
                                        )
                                        sampleEarlierMessages.forEach { msg ->
                                            SessionMessageRow(
                                                message = msg,
                                                onChoiceSubmit = null,
                                            )
                                        }
                                    }
                                }
                            }
                            "p1_live_agent_detail" -> {
                                val runningStartedAt = Instant.now().minusSeconds(135).toString()
                                val activeAgentPage = SessionAgentsPage(
                                    scope = SessionAgentsScope.ACTIVE,
                                    observation = SessionAgentsObservation.OBSERVED,
                                    counts = SessionAgentCounts(running = 1, active = 1, total = 1),
                                    items = listOf(
                                        SessionAgentItem(
                                            key = "p1-live-agent-1",
                                            kind = SessionAgentKind.TEAMMATE,
                                            status = SessionAgentStatus.RUNNING,
                                            title = "안드로이드 회귀 검증 에이전트",
                                            role = "verifier",
                                            provider = "claude",
                                            model = "claude-sonnet-4-5",
                                            startedAt = runningStartedAt,
                                            detail = "320dp 레이아웃 기하 검증 중",
                                            target = SessionAgentTarget.Task(sessionId = sessionId, taskId = "p1-task-1"),
                                        ),
                                    ),
                                )
                                Surface(
                                    modifier = Modifier.fillMaxSize().testTag("p1-surface-root"),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    Column(
                                        modifier = Modifier
                                            .fillMaxSize()
                                            .verticalScroll(rememberScrollState())
                                            .padding(AgentFlowSpacing.s3u),
                                    ) {
                                        SessionAgentsSheetBody(
                                            scope = SessionAgentsScope.ACTIVE,
                                            page = activeAgentPage,
                                            items = activeAgentPage.items,
                                            isLoading = false,
                                            isLoadingMore = false,
                                            errorMessage = null,
                                            staleReloadNotice = null,
                                            onSelectScope = {},
                                            onLoadMore = {},
                                            onRetry = {},
                                            onOpenTarget = { target ->
                                                p1OpenedLiveAgentTargets = p1OpenedLiveAgentTargets + target
                                            },
                                        )
                                    }
                                }
                            }
                            "p1_settings_devices_s1" -> {
                                val dupHosts = listOf(
                                    owner.host.copy(id = "host1a2b3c", displayName = "서울 Mac"),
                                    owner.host.copy(id = "host9z8y7x", displayName = "서울 Mac", baseUrl = "http://10.0.0.2:4180"),
                                )
                                Surface(
                                    modifier = Modifier.fillMaxSize().testTag("p1-surface-root"),
                                    color = AgentFlowTokens.colors.bg,
                                ) {
                                    SettingsScreen(
                                        host = dupHosts.first(),
                                        hosts = dupHosts,
                                        serverVersion = snapshot.serverVersion,
                                        reachable = true,
                                        prefs = DevicePrefsState(),
                                        onNotifications = {},
                                        onReadAloud = {},
                                        onQuietHours = {},
                                        onQuietRange = { _, _ -> },
                                        onDisplayMode = {},
                                        onFollowUps = {},
                                        onProjects = {},
                                        onSchedules = {},
                                        onBots = {},
                                        writable = true,
                                        workspace = workspaceVm,
                                        onOpenScope = {},
                                        onOpenUsage = {},
                                        onOpenIncidents = {},
                                        onOpenReference = {},
                                        onOpenPairing = {},
                                        onSignOut = {},
                                        devices = Loadable.Loaded(DeviceOverview(emptyList(), apnsEnabled = false, fcmEnabled = false)),
                                        nowMs = System.currentTimeMillis(),
                                        onLoadDevices = {},
                                        onRevokeCurrentDevice = {},
                                        onRegisterBiometric = {},
                                        onBack = {},
                                        updatesState = UpdatesUiState(
                                            overview = offlineUpdatesOverview,
                                            activeScope = dupHosts.first().scope,
                                        ),
                                        onRefreshUpdates = {},
                                        remoteEncryptedAvailable = false,
                                        remoteEncryptedReason = "서버가 remote.encrypted 기능을 아직 켜지 않았어요.",
                                        hostMode = HostMode.NORMAL,
                                        authExpired = false,
                                        connectionGeneration = 1L,
                                    )
                                }
                            }
                            "schedules_rejected_reload_failed" -> {
                                val targetVm = rejectedReloadVmOverride ?: overviewVm
                                val ovState by targetVm.state.collectAsState()
                                SessionSchedulesSheet(
                                    snapshot = ovState.data.schedules,
                                    busyId = ovState.scheduleBusyId,
                                    errorMessage = ovState.scheduleError,
                                    errorTitle = ovState.scheduleErrorTitle,
                                    isLoading = ovState.schedulesLoading,
                                    loadError = ovState.schedulesLoadError ?: ovState.data.schedulesLoadError,
                                    reloadFailedAfterWrite = ovState.scheduleReloadFailed,
                                    onRetryLoad = targetVm::refreshSchedules,
                                    onConfirmDraft = targetVm::confirmScheduleDraft,
                                    onCancelDraft = targetVm::cancelScheduleDraft,
                                    onPauseSchedule = targetVm::pauseSchedule,
                                    onResumeSchedule = targetVm::resumeSchedule,
                                    onRunScheduleNow = targetVm::runScheduleNow,
                                    onDeleteSchedule = targetVm::deleteSchedule,
                                    onDismiss = targetVm::closeSchedulesSheet,
                                )
                            }
                            else -> {
                                val sessionState by conversation.state.collectAsState()
                                ProjectSessionScreen(
                                    state = sessionState,
                                    scope = owner.host.scope,
                                    estopActive = false,
                                    hostMode = HostMode.NORMAL,
                                    onEditInput = conversation::editInput,
                                    onSendMessage = conversation::sendMessage,
                                    onLoadModels = { Result.success(emptyList()) },
                                    onSelectModel = conversation::selectModel,
                                    onRetry = {},
                                    onBack = {},
                                )
                            }
                        }
                    }
                }
            }

            compose.runOnIdle { conversation.openSession(sessionId) }
            await {
                wsConnected.get() &&
                    conversation.state.value.session?.title == "처음 제목" &&
                    !conversation.state.value.isLoading
            }
            compose.runOnIdle {
                conversation.selectModel(
                    ChatModelOption(
                        accountId = "default",
                        provider = "claude",
                        model = "claude-local-pick",
                        label = "local",
                    ),
                )
                conversation.editInput("보낼 초안")
            }

            call("PATCH", "/api/sessions/$sessionId", """{"title":"원격에서 바꾼 제목","model":"claude-remote-model"}""")
            await {
                conversation.state.value.session?.title == "원격에서 바꾼 제목" &&
                    conversation.state.value.session?.model == "claude-remote-model" &&
                    conversation.state.value.selectedModel == null
            }
            compose.onAllNodesWithText("원격에서 바꾼 제목")[0].assertIsDisplayed()
            compose.onAllNodesWithText("claude-remote-model")[0].assertIsDisplayed()
            assertEquals("보낼 초안", conversation.state.value.inputText)
            assertNull(conversation.state.value.modelHandoffState)
            assertFalse(TurnJumpRailDefaults.SHOW_ON_MOBILE)
            compose.onAllNodesWithTag("nara-turn-jump-rail").assertCountEquals(0)
            compose.onAllNodesWithTag("project-session-pin-toggle").assertCountEquals(0)

            assertFalse(SessionOverviewMapper.isSessionSchedulesAvailable(null))
            assertFalse(
                SessionOverviewMapper.isSessionSchedulesAvailable(
                    CapabilitiesSnapshotDto(
                        schema = 1,
                        items = mapOf("sessions.schedules" to CapabilityEntryDto(state = "unavailable", reason = "disabled")),
                    ),
                ),
            )
            assertFalse(
                SessionOverviewMapper.isSessionSchedulesAvailable(
                    CapabilitiesSnapshotDto(
                        schema = 2,
                        items = mapOf("sessions.schedules" to CapabilityEntryDto(state = "available")),
                    ),
                ),
            )
            scheduleHttpCalls.set(0)
            compose.runOnIdle {
                overviewVm.bindSession(owner.host, sessionId, schedulesAvailable = false)
                overviewVm.openSchedulesSheet()
                screenMode = "overview_disabled"
            }
            await { !overviewVm.state.value.isLoading }
            compose.runOnIdle { overviewVm.refresh() }
            await { !overviewVm.state.value.isLoading }
            assertFalse(overviewVm.state.value.schedulesSheetOpen)
            assertEquals(0, scheduleHttpCalls.get())
            compose.onAllNodesWithTag("overview-schedules-row").assertCountEquals(0)

            val missingLoadResult = runBlocking { overviewRepo.loadSchedules(owner.host, "missing-session-r2") }
            assertTrue(missingLoadResult.isFailure)
            compose.runOnIdle {
                overviewVm.bindSession(owner.host, "missing-session-r2", schedulesAvailable = true)
                overviewVm.openSchedulesSheet()
                screenMode = "schedules_sheet"
            }
            await { !overviewVm.state.value.schedulesLoading && overviewVm.state.value.schedulesLoadError != null }
            compose.onNodeWithTag("overview-schedules-load-error").assertIsDisplayed()
            compose.onNodeWithTag("overview-schedules-retry").assertIsDisplayed()
            compose.onAllNodesWithText("이 스레드에 예약된 자동화가 없어요.").assertCountEquals(0)
            captureThemePair("schedules-load-error")

            compose.runOnIdle {
                overviewVm.bindSession(owner.host, sessionId, schedulesAvailable = true)
            }
            await { !overviewVm.state.value.isLoading && overviewVm.state.value.schedulesLoadError == null }
            assertTrue(overviewVm.state.value.data.schedules.drafts.isEmpty() && overviewVm.state.value.data.schedules.schedules.isEmpty())
            assertEquals("없음", SessionOverviewFormatter.formatSchedulesSummary(overviewVm.state.value.data.schedules))

            call(
                "POST",
                "/api/sessions/$sessionId/schedule-drafts",
                """{"requestId":"and-e2e-needs-input","title":"시각 미정 예약","promptMd":"주기 확인","scheduleText":"매일","timezone":"Asia/Seoul"}""",
            )
            compose.runOnIdle { overviewVm.openSchedulesSheet() }
            await { !overviewVm.state.value.schedulesLoading && overviewVm.state.value.data.schedules.drafts.size == 1 }
            val needsInputDraft = overviewVm.state.value.data.schedules.drafts.single()
            assertEquals("needs_input", needsInputDraft.state)
            assertTrue(needsInputDraft.questions.any { it.reason == "missing_time" })
            assertFalse(needsInputDraft.isReady)
            compose.onNodeWithTag("schedule-draft-questions-${needsInputDraft.id}").assertIsDisplayed()
            compose.onAllNodesWithTag("schedule-draft-confirm-${needsInputDraft.id}").assertCountEquals(0)
            captureThemePair("schedules-needs-input")
            compose.onNodeWithTag("schedule-draft-cancel-${needsInputDraft.id}").performScrollTo().performClick()
            await { overviewVm.state.value.scheduleBusyId == null && overviewVm.state.value.data.schedules.drafts.isEmpty() }

            call(
                "POST",
                "/api/sessions/$sessionId/schedule-drafts",
                """{"requestId":"and-e2e-draft-1","title":"검색 점검","promptMd":"검색 상태를 점검해 줘","scheduleText":"매일 오전 9시","timezone":"Asia/Seoul"}""",
            )
            compose.runOnIdle {
                overviewVm.closeSchedulesSheet()
                overviewVm.openSchedulesSheet()
            }
            await { !overviewVm.state.value.schedulesLoading && overviewVm.state.value.data.schedules.drafts.size == 1 }
            val createdDraft = overviewVm.state.value.data.schedules.drafts.single()
            assertEquals("검색 점검", createdDraft.title)
            assertEquals("매일 09:00", createdDraft.cadenceSummary)
            assertEquals("Asia/Seoul", createdDraft.timezone)
            assertEquals(3, createdDraft.nextRunsMs.size)
            assertTrue(createdDraft.autonomy.isNotBlank())
            assertTrue(createdDraft.revision.isNotBlank())
            assertTrue(createdDraft.isReady)
            assertEquals("초안 1", SessionOverviewFormatter.formatSchedulesSummary(overviewVm.state.value.data.schedules))
            assertFalse(createdDraft.copy(autonomy = "").isReady)
            assertFalse(createdDraft.copy(revision = "").isReady)
            assertFalse(createdDraft.copy(nextRunsMs = createdDraft.nextRunsMs.take(2)).isReady)
            assertFalse(createdDraft.copy(timezone = "Invalid/Timezone").isReady)
            assertTrue(runBlocking { overviewRepo.confirmScheduleDraft(owner.host, sessionId, createdDraft.copy(autonomy = "")) }.isFailure)
            assertTrue(runBlocking { overviewRepo.confirmScheduleDraft(owner.host, sessionId, createdDraft.copy(nextRunsMs = createdDraft.nextRunsMs.take(2))) }.isFailure)
            assertEquals(
                "사용자 지정 반복",
                SessionOverviewMapper.describeSchedule(json.parseToJsonElement("""{"scheduleMode":"custom","cron":"*/15 2 * * *","timezone":"Asia/Seoul"}""")).first,
            )
            assertEquals(
                "사용자 지정 반복",
                SessionOverviewMapper.describeSchedule(json.parseToJsonElement("""{"scheduleMode":"custom","cron":"*/45 * * * *","timezone":"Asia/Seoul"}""")).first,
            )
            assertEquals(
                "사용자 지정 반복",
                SessionOverviewMapper.describeSchedule(json.parseToJsonElement("""{"scheduleMode":"custom","cron":"0 */5 * * *","timezone":"Asia/Seoul"}""")).first,
            )
            assertEquals(
                "평일 15분마다",
                SessionOverviewMapper.describeSchedule(json.parseToJsonElement("""{"scheduleMode":"custom","cron":"*/15 * * * 1-5","timezone":"Asia/Seoul"}""")).first,
            )
            assertEquals(
                "6시간마다",
                SessionOverviewMapper.describeSchedule(json.parseToJsonElement("""{"scheduleMode":"custom","cron":"0 */6 * * *","timezone":"Asia/Seoul"}""")).first,
            )
            assertEquals(
                "매주 월·수·금 14:00",
                SessionOverviewMapper.describeSchedule(json.parseToJsonElement("""{"scheduleMode":"weekly","daysOfWeek":["1","3","5"],"timeOfDay":"14:00","timezone":"Asia/Seoul"}""")).first,
            )
            assertEquals(
                "매월 15일 08:30",
                SessionOverviewMapper.describeSchedule(json.parseToJsonElement("""{"scheduleMode":"monthly","dayOfMonth":15,"timeOfDay":"08:30","timezone":"Asia/Seoul"}""")).first,
            )
            assertEquals(
                "30분마다",
                SessionOverviewMapper.describeSchedule(json.parseToJsonElement("""{"scheduleMode":"interval","intervalMinutes":30,"timezone":"Asia/Seoul"}""")).first,
            )
            assertEquals(
                "2시간마다",
                SessionOverviewMapper.describeSchedule(json.parseToJsonElement("""{"scheduleMode":"interval","intervalHours":2,"timezone":"Asia/Seoul"}""")).first,
            )
            val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
            val readonlyDevice = Device(readonlyToken, MobileScope.MOBILE_READONLY.wire)
            val readonlyRegistry = ActiveHostRegistry().apply {
                update(readonlyDevice.host.baseUrl, readonlyToken, readonlyDevice.host.id, readonlyDevice.host.pairedAtEpochMs)
            }
            val readonlyHosts = InMemoryHostRepository(listOf(readonlyDevice.host), readonlyToken)
            val readonlyExpiry = SessionExpiry()
            val readonlyWriteStatuses = mutableListOf<Int>()
            val readonlyClient = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(readonlyRegistry))
                .newBuilder()
                .addInterceptor { chain ->
                    val req = chain.request()
                    val resp = chain.proceed(req)
                    if (req.method != "GET") readonlyWriteStatuses += resp.code
                    resp
                }
                .build()
            val readonlyRetrofit = NetworkModule.provideRetrofit(readonlyClient, json)
            val readonlyApi = NetworkModule.provideApiService(readonlyRetrofit)
            val readonlyWorkspace = WorkspaceRepository(
                readonlyHosts,
                readonlyRegistry,
                NetworkModule.provideWorkspaceApi(readonlyRetrofit),
                readonlyExpiry,
            ) { error("unused") }
            val readonlyOverviewRepo = SessionOverviewRepositoryImpl(
                readonlyHosts,
                readonlyApi,
                readonlyWorkspace,
                readonlyRegistry,
                readonlyExpiry,
            )
            val readonlyList = runBlocking { readonlyOverviewRepo.loadSchedules(readonlyDevice.host, sessionId).getOrThrow() }
            assertFalse(readonlyList.canManage)
            assertEquals(1, readonlyList.drafts.size)
            val readonlyConfirm = runBlocking {
                readonlyOverviewRepo.confirmScheduleDraft(readonlyDevice.host, sessionId, createdDraft)
            }
            assertTrue(readonlyConfirm.isFailure)
            assertEquals(listOf(403), readonlyWriteStatuses)
            assertEquals(1, call("GET", "/api/sessions/$sessionId/schedules").getValue("drafts").jsonArray.size)
            compose.onNodeWithTag("schedule-draft-autonomy-${createdDraft.id}").assertIsDisplayed()
            compose.onNodeWithText(createdDraft.autonomy, substring = true).assertIsDisplayed()
            compose.onNodeWithText("매일 09:00", substring = true).assertIsDisplayed()
            captureThemePair("schedules-draft")

            call(
                "PATCH",
                "/api/sessions/$sessionId/schedule-drafts/${createdDraft.id}",
                """{"requestId":"and-e2e-patch-1","expectedRevision":"${createdDraft.revision}","title":"검색 점검 v2"}""",
            )
            compose.onNodeWithTag("schedule-draft-confirm-${createdDraft.id}").performScrollTo().performClick()
            await {
                overviewVm.state.value.scheduleBusyId == null &&
                    overviewVm.state.value.data.schedules.drafts.singleOrNull()?.title == "검색 점검 v2"
            }
            val refreshedDraft = overviewVm.state.value.data.schedules.drafts.single()
            assertTrue(refreshedDraft.revision != createdDraft.revision)
            compose.onNodeWithTag("overview-schedules-error").assertIsDisplayed()

            compose.onNodeWithTag("schedule-draft-confirm-${refreshedDraft.id}").performScrollTo().performClick()
            await {
                overviewVm.state.value.scheduleBusyId == null &&
                    overviewVm.state.value.data.schedules.drafts.isEmpty() &&
                    overviewVm.state.value.data.schedules.schedules.size == 1
            }
            val activeSchedule = overviewVm.state.value.data.schedules.schedules.single()
            assertTrue(activeSchedule.isActive)
            assertTrue("delete" in activeSchedule.allowedActions)
            assertEquals("1개 활성", SessionOverviewFormatter.formatSchedulesSummary(overviewVm.state.value.data.schedules))

            val readonlyActiveList = runBlocking { readonlyOverviewRepo.loadSchedules(readonlyDevice.host, sessionId).getOrThrow() }
            assertFalse(readonlyActiveList.canManage)
            assertTrue(readonlyActiveList.schedules.single().allowedActions.isEmpty())
            val readonlyDelete = runBlocking {
                readonlyOverviewRepo.deleteSchedule(readonlyDevice.host, sessionId, activeSchedule)
            }
            assertTrue(readonlyDelete.isFailure)
            assertEquals(listOf(403, 403), readonlyWriteStatuses)
            assertEquals(1, call("GET", "/api/sessions/$sessionId/schedules").getValue("schedules").jsonArray.size)

            call("PATCH", "/api/settings", """{"automations":{"enabled":false}}""")
            compose.onNodeWithTag("schedule-run-${activeSchedule.id}").performScrollTo().performClick()
            await {
                overviewVm.state.value.scheduleBusyId == null &&
                    overviewVm.state.value.scheduleError == "전체 자동화가 일시중지 상태라 지금 실행하지 않았어요."
            }
            compose.onNodeWithTag("overview-schedules-error").assertIsDisplayed()
            compose.onNodeWithText("전체 자동화가 일시중지 상태라 지금 실행하지 않았어요.", substring = true).assertIsDisplayed()
            captureThemePair("schedules-active-rejected")

            var failReloadAfterRejectedRun = false
            val rejectedReloadApi = object : AgentFlowApiService by overviewApi {
                override suspend fun getSessionSchedules(
                    host: HostBinding,
                    sessionId: String,
                ): Response<SessionSchedulesResponseDto> {
                    if (failReloadAfterRejectedRun) {
                        failReloadAfterRejectedRun = false
                        throw IOException("Failed to connect to http://127.0.0.1:4321/api/sessions")
                    }
                    return overviewApi.getSessionSchedules(host, sessionId)
                }
            }
            val rejectedReloadVm = SessionOverviewViewModel(
                SessionOverviewRepositoryImpl(hostsRepo, rejectedReloadApi, workspace, registry, sessionExpiry),
            )
            compose.runOnIdle {
                rejectedReloadVmOverride = rejectedReloadVm
                rejectedReloadVm.bindSession(owner.host, sessionId, schedulesAvailable = true)
            }
            await { !rejectedReloadVm.state.value.isLoading && rejectedReloadVm.state.value.data.schedules.schedules.size == 1 }
            failReloadAfterRejectedRun = true
            compose.runOnIdle {
                screenMode = "schedules_rejected_reload_failed"
                rejectedReloadVm.runScheduleNow(rejectedReloadVm.state.value.data.schedules.schedules.single())
            }
            await {
                rejectedReloadVm.state.value.scheduleBusyId == null &&
                    rejectedReloadVm.state.value.scheduleError != null &&
                    rejectedReloadVm.state.value.schedulesLoadError != null
            }
            assertEquals("전체 자동화가 일시중지 상태라 지금 실행하지 않았어요.", rejectedReloadVm.state.value.scheduleError)
            assertFalse(rejectedReloadVm.state.value.scheduleReloadFailed)
            assertFalse("http://" in rejectedReloadVm.state.value.schedulesLoadError.orEmpty())
            assertFalse("Failed to connect" in rejectedReloadVm.state.value.schedulesLoadError.orEmpty())
            compose.onNodeWithTag("overview-schedules-error").assertIsDisplayed()
            compose.onNodeWithText("지금 실행하지 못했어요", substring = true).assertIsDisplayed()
            compose.onNodeWithTag("overview-schedules-load-error").assertIsDisplayed()
            compose.onNodeWithTag("overview-schedules-retry").assertIsDisplayed()
            compose.onAllNodesWithText("요청은 반영됐지만", substring = true).assertCountEquals(0)
            compose.runOnIdle { screenMode = "schedules_sheet" }
            compose.waitForIdle()
            call("PATCH", "/api/settings", """{"automations":{"enabled":true}}""")

            compose.onNodeWithTag("schedule-pause-${activeSchedule.id}").performScrollTo().performClick()
            await {
                overviewVm.state.value.scheduleBusyId == null &&
                    overviewVm.state.value.data.schedules.schedules.singleOrNull()?.isPaused == true
            }
            assertEquals("1개 일시정지", SessionOverviewFormatter.formatSchedulesSummary(overviewVm.state.value.data.schedules))

            compose.onNodeWithTag("schedule-resume-${activeSchedule.id}").performScrollTo().performClick()
            await {
                overviewVm.state.value.scheduleBusyId == null &&
                    overviewVm.state.value.data.schedules.schedules.singleOrNull()?.isActive == true
            }

            val resumedSchedule = overviewVm.state.value.data.schedules.schedules.single()
            val seenPauseRequestIds = mutableListOf<String>()
            var failNextPause = true
            var failNextScheduleReload = false
            val flakyScheduleApi = object : AgentFlowApiService by overviewApi {
                override suspend fun pauseSessionSchedule(
                    host: HostBinding,
                    sessionId: String,
                    scheduleId: String,
                    request: SessionScheduleActionRequestDto,
                ): Response<JsonObject> {
                    seenPauseRequestIds += request.requestId
                    if (failNextPause) {
                        failNextPause = false
                        throw IOException("transient timeout")
                    }
                    return overviewApi.pauseSessionSchedule(host, sessionId, scheduleId, request)
                }

                override suspend fun getSessionSchedules(
                    host: HostBinding,
                    sessionId: String,
                ): Response<SessionSchedulesResponseDto> {
                    if (failNextScheduleReload) {
                        failNextScheduleReload = false
                        throw IOException("reload failed")
                    }
                    return overviewApi.getSessionSchedules(host, sessionId)
                }
            }
            val flakyOverviewRepo = SessionOverviewRepositoryImpl(hostsRepo, flakyScheduleApi, workspace, registry, sessionExpiry)
            val firstPauseAttempt = runBlocking { flakyOverviewRepo.pauseSchedule(owner.host, sessionId, resumedSchedule) }
            assertTrue(firstPauseAttempt.isFailure)
            assertFalse("transient timeout" in firstPauseAttempt.exceptionOrNull()?.message.orEmpty())
            failNextScheduleReload = true
            val secondPauseAttempt = runBlocking { flakyOverviewRepo.pauseSchedule(owner.host, sessionId, resumedSchedule) }
            assertTrue(secondPauseAttempt.isSuccess)
            assertEquals(2, seenPauseRequestIds.size)
            assertEquals(seenPauseRequestIds[0], seenPauseRequestIds[1])
            val partialOutcome = secondPauseAttempt.getOrThrow()
            assertTrue(partialOutcome.reloadFailed)
            assertNull(partialOutcome.snapshot)
            compose.runOnIdle { overviewVm.refreshSchedules() }
            await {
                !overviewVm.state.value.schedulesLoading &&
                    overviewVm.state.value.data.schedules.schedules.singleOrNull()?.isPaused == true
            }
            val pausedAfterRetry = overviewVm.state.value.data.schedules.schedules.single()
            compose.onNodeWithTag("schedule-resume-${pausedAfterRetry.id}").performScrollTo().performClick()
            await {
                overviewVm.state.value.scheduleBusyId == null &&
                    overviewVm.state.value.data.schedules.schedules.singleOrNull()?.isActive == true
            }

            compose.runOnIdle {
                stopOnlySnapshotOverride = overviewVm.state.value.data.schedules.copy(
                    canManage = false,
                    schedules = overviewVm.state.value.data.schedules.schedules.map {
                        it.copy(allowedActions = setOf("pause", "delete"))
                    },
                )
                screenMode = "schedules_stop_only"
            }
            compose.waitForIdle()
            compose.onNodeWithText("일시정지·삭제만 가능해요", substring = true).assertIsDisplayed()
            compose.onNodeWithTag("schedule-delete-${activeSchedule.id}").assertIsDisplayed()

            val staleOverviewStarted = CompletableDeferred<Unit>()
            val releaseStaleOverview = CompletableDeferred<Unit>()
            val holdNextSchedulesGet = AtomicBoolean(false)
            val raceScheduleApi = object : AgentFlowApiService by overviewApi {
                override suspend fun getSessionSchedules(
                    host: HostBinding,
                    sessionId: String,
                ): Response<SessionSchedulesResponseDto> {
                    if (holdNextSchedulesGet.compareAndSet(true, false)) {
                        val staleResponse = overviewApi.getSessionSchedules(host, sessionId)
                        staleOverviewStarted.complete(Unit)
                        releaseStaleOverview.await()
                        return staleResponse
                    }
                    return overviewApi.getSessionSchedules(host, sessionId)
                }
            }
            val raceVm = SessionOverviewViewModel(
                SessionOverviewRepositoryImpl(hostsRepo, raceScheduleApi, workspace, registry, sessionExpiry),
            )
            compose.runOnIdle {
                rejectedReloadVmOverride = raceVm
                screenMode = "schedules_rejected_reload_failed"
                raceVm.bindSession(owner.host, sessionId, schedulesAvailable = true)
            }
            await { !raceVm.state.value.isLoading && raceVm.state.value.data.schedules.schedules.size == 1 }
            holdNextSchedulesGet.set(true)
            compose.runOnIdle { raceVm.refresh() }
            await { staleOverviewStarted.isCompleted }
            val scheduleToDelete = raceVm.state.value.data.schedules.schedules.single()
            compose.onNodeWithTag("schedule-summary-${scheduleToDelete.id}").performScrollTo().performClick()
            compose.waitForIdle()
            compose.onNodeWithTag("schedule-delete-${scheduleToDelete.id}").performScrollTo().performClick()
            compose.waitForIdle()
            compose.onNodeWithTag("schedule-delete-confirm-${scheduleToDelete.id}").assertIsDisplayed()
            compose.onNodeWithText("예약 삭제").performClick()
            await {
                raceVm.state.value.scheduleBusyId == null &&
                    raceVm.state.value.data.schedules.schedules.isEmpty()
            }
            releaseStaleOverview.complete(Unit)
            await { !raceVm.state.value.isLoading }
            assertTrue(raceVm.state.value.data.schedules.schedules.isEmpty())
            compose.runOnIdle {
                screenMode = "schedules_sheet"
                overviewVm.refreshSchedules()
            }
            await {
                !overviewVm.state.value.schedulesLoading &&
                    overviewVm.state.value.data.schedules.schedules.isEmpty()
            }
            val serverSchedulesAfterDelete = call("GET", "/api/sessions/$sessionId/schedules").getValue("schedules").jsonArray
            assertTrue(serverSchedulesAfterDelete.isEmpty())

            val runningRoom = RoomSummary(
                roomId = "room-m9",
                name = "방",
                mode = "standup",
                memberCount = 2,
                turnSeq = 1,
                maxHops = 5,
                chainStatus = "running",
                members = listOf("bot-c", "bot-e"),
                turnOwner = "bot-c",
            )
            val cancelledBot = BotSummary(
                botId = "bot-c",
                slug = "bot-c",
                displayName = "봇C",
                role = "reviewer",
                cardState = CardState.CANCELLED,
                characterState = BotCharacterState.CANCELLED,
                hueSlot = AgentHueSlot.SLOT_1,
                policyEpoch = 1,
                stateRaw = "cancelled",
            )
            val estoppedBot = cancelledBot.copy(
                botId = "bot-e",
                characterState = BotCharacterState.ESTOPPED,
                stateRaw = "estopped",
            )
            assertEquals(BotCharacterState.CANCELLED, roomMemberState("bot-c", cancelledBot, runningRoom))
            assertEquals(
                BotCharacterState.ESTOPPED,
                roomMemberState("bot-e", estoppedBot, runningRoom.copy(turnOwner = "bot-e")),
            )

            compose.runOnIdle {
                overviewVm.closeSchedulesSheet()
                screenMode = "session"
            }
            compose.waitForIdle()

            val chatModelsResp = runBlocking { overviewApi.getSessionChatModels(sessionId) }
            assertTrue(chatModelsResp.isSuccessful)
            val chatModelsBody = requireNotNull(chatModelsResp.body())
            assertEquals(chatModelsBody.dropped, ChatModelDroppedRegistry.resolveFor(chatModelsBody.models))
            try {
                listOf("[]", "\"bad\"", "{}", """{"models":"bad"}""", """{"models":{}}""", """{"models":null}""").forEach { malformed ->
                    val failed = runCatching {
                        json.decodeFromString(ChatModelsResponseDto.serializer(), malformed)
                    }.exceptionOrNull()
                    assertTrue("Expected SerializationException for $malformed", failed is SerializationException)
                }

                assertFalse(resolveHostOnline(connected = true, authExpired = false, connectionLost = true, isHostOffline = false))
                assertFalse(resolveHostOnline(connected = true, authExpired = false, connectionLost = false, isHostOffline = true))
                assertFalse(resolveHostOnline(connected = true, authExpired = true, connectionLost = false, isHostOffline = false))
                assertTrue(resolveHostOnline(connected = true, authExpired = false, connectionLost = false, isHostOffline = false))
                assertFalse(
                    resolveSettingsReachable(
                        hostOnline = false,
                        snapshotLoaded = true,
                        homeErrorMessage = null,
                        lastProbeHostUrl = owner.host.baseUrl,
                        activeHostUrl = owner.host.baseUrl,
                        lastProbeReachable = true,
                    ),
                )
                assertFalse(
                    resolveSettingsReachable(
                        hostOnline = true,
                        snapshotLoaded = true,
                        homeErrorMessage = null,
                        lastProbeHostUrl = owner.host.baseUrl,
                        activeHostUrl = owner.host.baseUrl,
                        lastProbeReachable = false,
                    ),
                )
                assertTrue(
                    resolveSettingsReachable(
                        hostOnline = true,
                        snapshotLoaded = true,
                        homeErrorMessage = null,
                        lastProbeHostUrl = owner.host.baseUrl,
                        activeHostUrl = owner.host.baseUrl,
                        lastProbeReachable = true,
                    ),
                )

                val appContext = RuntimeEnvironment.getApplication()
                assertEquals(R.string.voice_speech_service_available, speechServiceStatusRes(AndroidSpeechBackend.NETWORK_SERVICE))
                assertEquals(R.string.voice_speech_service_available, speechServiceStatusRes(AndroidSpeechBackend.ON_DEVICE_SERVICE))
                assertEquals(R.string.voice_speech_service_available, speechServiceStatusRes(AndroidSpeechBackend.INTENT_ACTIVITY))
                assertEquals(R.string.voice_speech_service_unavailable, speechServiceStatusRes(AndroidSpeechBackend.UNAVAILABLE))
                val koContext = appContext.createConfigurationContext(
                    Configuration(appContext.resources.configuration).apply { setLocale(Locale.KOREAN) },
                )
                val enContext = appContext.createConfigurationContext(
                    Configuration(appContext.resources.configuration).apply { setLocale(Locale.ENGLISH) },
                )
                val speechAvailableKo = koContext.getString(R.string.voice_speech_service_available)
                val speechUnavailableKo = koContext.getString(R.string.voice_speech_service_unavailable)
                val speechAvailableEn = enContext.getString(R.string.voice_speech_service_available)
                val speechUnavailableEn = enContext.getString(R.string.voice_speech_service_unavailable)
                assertEquals(
                    "기기 음성 인식 서비스 확인됨 (한국어 지원 여부는 기기 음성 설정에서 확인)",
                    speechAvailableKo,
                )
                assertFalse(speechAvailableKo.contains("한국어 음성 인식 지원"))
                assertTrue(speechUnavailableKo.contains("음성 인식 서비스를 찾지 못했어요"))
                assertTrue(speechAvailableEn.contains("check device voice settings for Korean support"))
                assertTrue(speechUnavailableEn.contains("No speech recognition service"))

                val multiAccountDropped = json.decodeFromString(
                    ChatModelsResponseDto.serializer(),
                    """{"models":[{"accountId":"acct-1","provider":"provider-a","model":"same-model"},{"accountId":"acct-2","provider":"provider-a","model":"same-model"},{"accountId":"acct-2","provider":"provider-a","model":"same-model"}]}""",
                )
                assertEquals(2, multiAccountDropped.dropped.count)
                assertEquals(2, multiAccountDropped.dropped.countForProvider("provider-a"))
                assertEquals(0, multiAccountDropped.dropped.countForProvider("provider-b"))

                val guessedAliasesIgnored = json.decodeFromString(
                    ChatModelsResponseDto.serializer(),
                    """{"models":[{"id":"model-x","modelId":"model-y","providerId":"provider-a","reason":"버전 미지원","error":"err","message":"msg"}]}""",
                )
                assertEquals(1, guessedAliasesIgnored.dropped.count)
                assertTrue(guessedAliasesIgnored.dropped.byProvider.isEmpty())
                assertEquals("", guessedAliasesIgnored.dropped.entries.single().id)
                assertNull(guessedAliasesIgnored.dropped.entries.single().provider)
                assertEquals(DroppedModelsSummary.UNREADABLE_REASON_KO, guessedAliasesIgnored.dropped.entries.single().reason)
                assertEquals(0, guessedAliasesIgnored.dropped.countForProvider("provider-a"))
                assertEquals(1, guessedAliasesIgnored.dropped.countForProvider(null))
                assertEquals(DroppedModelsSummary.EMPTY, ChatModelDroppedRegistry.resolveFor(emptyList()))

                val partialDecoded = json.decodeFromString(
                    ChatModelsResponseDto.serializer(),
                    """{"models":[{"accountId":"acct-1","provider":"provider-a","model":"model-ok","label":"Model OK"},{"accountId":"acct-1","provider":"provider-a","model":"model-omitted","reason":"버전 미지원"},{"bad":true}]}""",
                )
                assertEquals(1, partialDecoded.models.size)
                assertEquals(2, partialDecoded.dropped.count)
                assertEquals(1, partialDecoded.dropped.countForProvider("provider-a"))
                assertEquals(0, partialDecoded.dropped.countForProvider("provider-b"))
                assertEquals(2, partialDecoded.dropped.countForProvider(null))
                assertEquals(partialDecoded.dropped, ChatModelDroppedRegistry.resolveFor(partialDecoded.models))
                assertEquals(DroppedModelsSummary.EMPTY, ChatModelDroppedRegistry.resolveFor(ArrayList(partialDecoded.models)))
                assertEquals(
                    "목록에서 빠진 모델 1개 · 응답 형식을 읽지 못했어요",
                    partialDecoded.dropped.noticeLineKo("provider-a"),
                )
                assertNull(partialDecoded.dropped.noticeLineKo("provider-b"))
                assertEquals(
                    "목록에서 빠진 모델 1개 · 제공자 미확인 1개 · 응답 형식을 읽지 못했어요",
                    partialDecoded.dropped.pickerNoticeLineKo("provider-a"),
                )
                assertEquals(
                    "제공자를 확인할 수 없는 모델 1개를 표시하지 못했어요 · 응답 형식을 읽지 못했어요",
                    partialDecoded.dropped.pickerNoticeLineKo("provider-b"),
                )

                val unattributedOnlyPartial = json.decodeFromString(
                    ChatModelsResponseDto.serializer(),
                    """{"models":[{"accountId":"acct-1","provider":"provider-a","model":"model-ok","label":"Model OK"},{"bad":true}]}""",
                )
                assertEquals(1, unattributedOnlyPartial.models.size)
                assertEquals(1, unattributedOnlyPartial.dropped.count)
                assertEquals(0, unattributedOnlyPartial.dropped.countForProvider("provider-a"))
                assertEquals(1, unattributedOnlyPartial.dropped.unattributedCount)
                assertEquals(
                    "제공자를 확인할 수 없는 모델 1개를 표시하지 못했어요 · 응답 형식을 읽지 못했어요",
                    unattributedOnlyPartial.dropped.pickerNoticeLineKo("provider-a"),
                )

                compose.runOnIdle {
                    batch2ModelOptionsOverride = unattributedOnlyPartial.models
                    batch2DroppedSummaryOverride = unattributedOnlyPartial.dropped
                    screenMode = "batch2_model_picker"
                }
                compose.waitForIdle()
                compose.onAllNodesWithTag("model-picker-dropped-models-notice").assertCountEquals(1)
                compose.onNodeWithText("제공자를 확인할 수 없는 모델 1개를 표시하지 못했어요 · 응답 형식을 읽지 못했어요").assertIsDisplayed()

                compose.runOnIdle {
                    batch2ModelOptionsOverride = partialDecoded.models
                    batch2DroppedSummaryOverride = partialDecoded.dropped
                    screenMode = "batch2_model_picker"
                }
                compose.waitForIdle()
                compose.onNodeWithTag("model-picker-dropped-models-notice").assertIsDisplayed()
                compose.onAllNodesWithTag("model-picker-speed").assertCountEquals(0)
                captureThemePair("batch2-model-picker-dropped")

                compose.onNodeWithTag("model-picker-tab-favorites").performClick()
                compose.waitForIdle()
                compose.onNodeWithText("별표를 누르면 여기에 모여요").assertIsDisplayed()

                val allDroppedNoReason = json.decodeFromString(
                    ChatModelsResponseDto.serializer(),
                    """{"models":[{"bad":true}]}""",
                )
                assertTrue(allDroppedNoReason.models.isEmpty())
                assertEquals(1, allDroppedNoReason.dropped.count)
                assertEquals(DroppedModelsSummary.UNREADABLE_REASON_KO, allDroppedNoReason.dropped.reasonForProvider(null))
                assertEquals(
                    "서버가 보낸 모델 1개를 표시하지 못했어요 · 응답 형식을 읽지 못했어요",
                    allDroppedNoReason.dropped.allDroppedMessageKo(),
                )
                assertEquals(allDroppedNoReason.dropped, ChatModelDroppedRegistry.resolveFor(allDroppedNoReason.models))
                assertEquals(DroppedModelsSummary.EMPTY, ChatModelDroppedRegistry.resolveFor(emptyList()))

                compose.runOnIdle {
                    batch2ModelOptionsOverride = allDroppedNoReason.models
                    batch2DroppedSummaryOverride = allDroppedNoReason.dropped
                    screenMode = "batch2_model_picker"
                }
                compose.waitForIdle()
                compose.onNodeWithTag("model-picker-dropped-models-notice").assertIsDisplayed()
                compose.onAllNodesWithText("별표를 누르면 여기에 모여요").assertCountEquals(0)
                captureThemePair("batch2-model-picker-all-dropped")

                compose.runOnIdle { screenMode = "batch2_accounts" }
                compose.waitForIdle()
                compose.onNodeWithTag("account-rotation-unsupported-local-cli").assertIsDisplayed().assertIsNotEnabled()
                compose.onNodeWithTag("connected-account-add-unsupported-local-cli").performScrollTo().assertIsDisplayed().assertIsNotEnabled()
                captureThemePair("batch2-accounts-unsupported")

                compose.runOnIdle { screenMode = "batch2_updates_offline" }
                compose.waitForIdle()
                compose.onNodeWithTag("update-server-offline-notice").performScrollTo().assertIsDisplayed()
                compose.onNodeWithTag("update-refresh-check-btn").performScrollTo().assertIsDisplayed().assertIsNotEnabled()
                compose.onAllNodesWithTag("provider-cli-offline-notice").assertCountEquals(0)
                compose.onNodeWithText("오프라인 (확인 불가)").performScrollTo().assertIsDisplayed()
                captureThemePair("batch2-updates-offline")

                compose.runOnIdle { screenMode = "batch2_updates_cli_mobile" }
                compose.waitForIdle()
                compose.onNodeWithTag("provider-cli-offline-notice").assertIsDisplayed()
                compose.onAllNodesWithTag("provider-cli-readonly-refresh-btn").assertCountEquals(0)

                compose.runOnIdle {
                    batch2ReadOnlyCliOnline = false
                    screenMode = "batch2_updates_cli_mobile_readonly"
                }
                compose.waitForIdle()
                compose.onNodeWithTag("provider-cli-offline-notice").assertIsDisplayed()
                compose.onAllNodesWithTag("provider-cli-readonly-refresh-btn").assertCountEquals(0)

                compose.runOnIdle { batch2ReadOnlyCliOnline = true }
                compose.waitForIdle()
                compose.onAllNodesWithTag("provider-cli-readonly-refresh-btn").assertCountEquals(0)

                compose.runOnIdle { screenMode = "batch2_updates_cli_ssh" }
                compose.waitForIdle()
                compose.onNodeWithTag("provider-cli-offline-notice").assertIsDisplayed()
                compose.onNodeWithTag("provider-cli-readonly-refresh-btn").performScrollTo().assertIsDisplayed().assertIsNotEnabled()

                val slowFailStarted = CompletableDeferred<Unit>()
                val slowFailGate = CompletableDeferred<Unit>()
                val slowFailReturned = CompletableDeferred<Unit>()
                val snapRaceStarted = CompletableDeferred<Unit>()
                val snapRaceGate = CompletableDeferred<Unit>()
                val snapRaceReturned = CompletableDeferred<Unit>()
                val probeCallCount = AtomicInteger(0)
                val probeRaceRepo = object : HostConnectionRepository by hostsRepo {
                    override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult {
                        return when (probeCallCount.incrementAndGet()) {
                            1 -> HostProbeResult(reachable = true, serverVersion = "0.9.0", latencyMs = 1L)
                            2 -> withContext(NonCancellable) {
                                slowFailStarted.complete(Unit)
                                slowFailGate.await()
                                slowFailReturned.complete(Unit)
                                HostProbeResult(reachable = false, errorMessage = "delayed disconnect")
                            }
                            3 -> HostProbeResult(reachable = true, serverVersion = "0.9.0", latencyMs = 5L)
                            4 -> withContext(NonCancellable) {
                                snapRaceStarted.complete(Unit)
                                snapRaceGate.await()
                                snapRaceReturned.complete(Unit)
                                HostProbeResult(reachable = false, errorMessage = "late failure after healthy snapshot")
                            }
                            else -> HostProbeResult(reachable = false, errorMessage = "offline")
                        }
                    }
                }
                val raceConnVm = ConnectionViewModel(probeRaceRepo, ConnectRemoteHostUseCase(probeRaceRepo))
                await { raceConnVm.state.value.lastProbe?.reachable == true && raceConnVm.state.value.lastProbe?.latencyMs == 1L }
                raceConnVm.probeActiveHost()
                runBlocking { slowFailStarted.await() }
                raceConnVm.probeActiveHost()
                await { raceConnVm.state.value.lastProbe?.reachable == true && raceConnVm.state.value.lastProbe?.latencyMs == 5L }
                slowFailGate.complete(Unit)
                runBlocking { slowFailReturned.await() }
                compose.waitForIdle()
                assertEquals(true, raceConnVm.state.value.lastProbe?.reachable)
                raceConnVm.probeActiveHost()
                runBlocking { snapRaceStarted.await() }
                raceConnVm.clearFailedProbeForOnlineHost(owner.host.baseUrl)
                snapRaceGate.complete(Unit)
                runBlocking { snapRaceReturned.await() }
                compose.waitForIdle()
                assertEquals(true, raceConnVm.state.value.lastProbe?.reachable)
                assertTrue(
                    resolveSettingsReachable(
                        hostOnline = true,
                        snapshotLoaded = true,
                        homeErrorMessage = null,
                        lastProbeHostUrl = raceConnVm.state.value.lastProbeHostUrl,
                        activeHostUrl = owner.host.baseUrl,
                        lastProbeReachable = raceConnVm.state.value.lastProbe?.reachable,
                    ),
                )
                raceConnVm.probeActiveHost()
                await { raceConnVm.state.value.lastProbe?.reachable == false }
                raceConnVm.clearFailedProbeForOnlineHost(owner.host.baseUrl)
                assertNull(raceConnVm.state.value.lastProbe)
                assertTrue(
                    resolveSettingsReachable(
                        hostOnline = true,
                        snapshotLoaded = true,
                        homeErrorMessage = null,
                        lastProbeHostUrl = raceConnVm.state.value.lastProbeHostUrl,
                        activeHostUrl = owner.host.baseUrl,
                        lastProbeReachable = raceConnVm.state.value.lastProbe?.reachable,
                    ),
                )

                Security.removeProvider(SoftwareAndroidKeyStore.name)
                Security.addProvider(SoftwareAndroidKeyStore)
                val liveDisconnectDesk = startDesk()
                val liveDisconnectRegistry = ActiveHostRegistry()
                val liveDisconnectUnauthApi = NetworkModule.provideUnauthenticatedApiService(
                    NetworkModule.provideUnauthenticatedOkHttpClient(),
                    json,
                )
                val liveDisconnectApi = NetworkModule.provideApiService(
                    NetworkModule.provideRetrofit(
                        NetworkModule.provideOkHttpClient(DynamicHostInterceptor(liveDisconnectRegistry)),
                        json,
                    ),
                )
                val liveDisconnectStore = EncryptedHostProfileStore(appContext, KeystoreTokenCipher(), json)
                val liveDisconnectHostsRepo = HostConnectionRepositoryImpl(
                    liveDisconnectStore,
                    liveDisconnectRegistry,
                    liveDisconnectUnauthApi,
                    AndroidVpnTransportMonitor(appContext),
                    liveDisconnectApi,
                    object : BiometricKeyProvider {
                        override fun publicKeyBase64(): String? = null
                    },
                    json,
                    SessionExpiry(),
                )
                val issuedDisconnectPair = call(
                    "POST",
                    "/api/network/mobile-pair",
                    """{"scope":"${MobileScope.MOBILE_STANDARD.wire}","allowLoopback":true}""",
                    desk = liveDisconnectDesk,
                )
                val liveDisconnectHost = runBlocking {
                    liveDisconnectHostsRepo.pairFromPayload(
                        PairingPayload(
                            primaryBaseUrl = liveDisconnectDesk.baseUrl,
                            tailscaleHost = null,
                            lanHost = null,
                            pairingCodeOrToken = issuedDisconnectPair.text("code"),
                            environmentId = issuedDisconnectPair.text("environmentId"),
                            scope = MobileScope.MOBILE_STANDARD.wire,
                            serverVersion = null,
                            agUiTemplate = "/api/ag-ui/bots/{botId}/stream",
                            transportKind = TailscaleTransportKind.LAN_FALLBACK,
                            isExchangeCode = true,
                        ),
                        "wiring-disconnect",
                    ).getOrThrow()
                }
                val liveDisconnectSnapshots = DeskSnapshotRepositoryImpl(liveDisconnectHostsRepo, liveDisconnectApi)
                val liveDisconnectConnVm = ConnectionViewModel(
                    liveDisconnectHostsRepo,
                    ConnectRemoteHostUseCase(liveDisconnectHostsRepo),
                )
                val liveDisconnectHomeVm = HomeViewModel(
                    loadHomeDashboard = LoadHomeDashboardUseCase(
                        liveDisconnectSnapshots,
                        OrderApprovalsNarrowFirstUseCase(),
                    ),
                    hostRepository = liveDisconnectHostsRepo,
                    sessionExpiry = SessionExpiry(),
                    onSnapshotAlerts = {},
                    onClearAlerts = {},
                    onSyncPush = {},
                    pollIntervalMs = 60_000L,
                )
                await {
                    liveDisconnectConnVm.state.value.lastProbeHostUrl == liveDisconnectHost.baseUrl &&
                        liveDisconnectConnVm.state.value.lastProbe?.reachable == true
                }
                liveDisconnectHomeVm.refresh()
                await {
                    val st = liveDisconnectHomeVm.state.value
                    st.snapshot != null && !st.connectionLost && !st.isHostOffline
                }
                val onlineHomeState = liveDisconnectHomeVm.state.value
                val onlineHostFlag = resolveHostOnline(
                    connected = onlineHomeState.activeHost != null,
                    authExpired = onlineHomeState.authExpired,
                    connectionLost = onlineHomeState.connectionLost,
                    isHostOffline = onlineHomeState.isHostOffline,
                )
                val onlineReachableFlag = resolveSettingsReachable(
                    hostOnline = onlineHostFlag,
                    snapshotLoaded = onlineHomeState.snapshot != null,
                    homeErrorMessage = onlineHomeState.errorMessage,
                    lastProbeHostUrl = liveDisconnectConnVm.state.value.lastProbeHostUrl,
                    activeHostUrl = liveDisconnectHost.baseUrl,
                    lastProbeReachable = liveDisconnectConnVm.state.value.lastProbe?.reachable,
                )
                assertTrue(onlineHostFlag)
                assertTrue(onlineReachableFlag)

                compose.runOnIdle {
                    batch2LiveHostOverride = liveDisconnectHost
                    batch2LiveHostOnline = onlineHostFlag
                    batch2LiveSettingsReachable = onlineReachableFlag
                    screenMode = "batch2_live_disconnect_settings"
                }
                compose.waitForIdle()
                compose.onNodeWithText("기기").performClick()
                compose.waitForIdle()
                compose.onNodeWithText("연결됨").assertIsDisplayed()
                compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-refresh-check-btn"))
                compose.onNodeWithTag("update-refresh-check-btn").assertIsDisplayed().assertIsEnabled()
                compose.onAllNodesWithTag("update-server-offline-notice").assertCountEquals(0)
                compose.onAllNodesWithTag("provider-cli-offline-notice").assertCountEquals(0)
                compose.onAllNodesWithTag("provider-cli-readonly-refresh-btn").assertCountEquals(0)

                compose.runOnIdle { screenMode = "batch2_live_disconnect_app_updates" }
                compose.waitForIdle()
                compose.onAllNodesWithTag("provider-cli-offline-notice").assertCountEquals(0)
                compose.onAllNodesWithTag("provider-cli-readonly-refresh-btn").assertCountEquals(0)

                liveDisconnectDesk.process.destroy()
                if (!liveDisconnectDesk.process.waitFor(10, TimeUnit.SECONDS)) {
                    liveDisconnectDesk.process.destroyForcibly().waitFor()
                }
                liveDisconnectHomeVm.refresh()
                await {
                    val st = liveDisconnectHomeVm.state.value
                    st.connectionLost || st.isHostOffline
                }
                liveDisconnectConnVm.probeActiveHost()
                await {
                    liveDisconnectConnVm.state.value.lastProbeHostUrl == liveDisconnectHost.baseUrl &&
                        liveDisconnectConnVm.state.value.lastProbe?.reachable == false
                }
                val offlineHomeState = liveDisconnectHomeVm.state.value
                val offlineHostFlag = resolveHostOnline(
                    connected = offlineHomeState.activeHost != null,
                    authExpired = offlineHomeState.authExpired,
                    connectionLost = offlineHomeState.connectionLost,
                    isHostOffline = offlineHomeState.isHostOffline,
                )
                val offlineReachableFlag = resolveSettingsReachable(
                    hostOnline = offlineHostFlag,
                    snapshotLoaded = offlineHomeState.snapshot != null,
                    homeErrorMessage = offlineHomeState.errorMessage,
                    lastProbeHostUrl = liveDisconnectConnVm.state.value.lastProbeHostUrl,
                    activeHostUrl = liveDisconnectHost.baseUrl,
                    lastProbeReachable = liveDisconnectConnVm.state.value.lastProbe?.reachable,
                )
                assertFalse(offlineHostFlag)
                assertFalse(offlineReachableFlag)

                compose.runOnIdle {
                    batch2LiveHostOnline = offlineHostFlag
                    batch2LiveSettingsReachable = offlineReachableFlag
                    screenMode = "batch2_live_disconnect_app_updates"
                }
                compose.waitForIdle()
                compose.onNodeWithTag("provider-cli-offline-notice").performScrollTo().assertIsDisplayed()
                compose.onAllNodesWithTag("provider-cli-readonly-refresh-btn").assertCountEquals(0)

                compose.runOnIdle { screenMode = "batch2_live_disconnect_settings" }
                compose.waitForIdle()
                compose.onNodeWithText("기기").performClick()
                compose.waitForIdle()
                compose.onNodeWithText("응답 없음").assertIsDisplayed()
                compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-server-offline-notice"))
                compose.onNodeWithTag("update-server-offline-notice").assertIsDisplayed()
                compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-refresh-check-btn"))
                compose.onNodeWithTag("update-refresh-check-btn").assertIsDisplayed().assertIsNotEnabled()
                compose.onAllNodesWithTag("provider-cli-offline-notice").assertCountEquals(0)
                compose.onAllNodesWithTag("provider-cli-readonly-refresh-btn").assertCountEquals(0)

                compose.runOnIdle { screenMode = "batch2_settings_unsupported" }
                compose.waitForIdle()
                compose.onNodeWithTag("account-dialog-unsupported-local-cli").performScrollTo().assertIsDisplayed().assertIsNotEnabled()
                compose.onNodeWithTag("image-dialog-unsupported-imagen").performScrollTo().assertIsDisplayed().assertIsNotEnabled()
                captureThemePair("batch2-settings-unsupported")

                compose.runOnIdle { screenMode = "batch2_attachment_sidechat_unsupported" }
                compose.waitForIdle()
                compose.onNodeWithTag("composer-side-chat-option").assertIsDisplayed().assertIsNotEnabled()
                captureThemePair("batch2-attachment-sidechat-unsupported")

                compose.runOnIdle { screenMode = "batch2_settings_voice" }
                compose.waitForIdle()
                compose.onNodeWithText("알림 · 말하기").performClick()
                compose.waitForIdle()
                compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("settings-voice-korean-support"))
                compose.onNodeWithTag("settings-voice-processing-location").assertIsDisplayed()
                compose.onNodeWithText("처리 위치: Android 기기", substring = true).assertIsDisplayed()
                compose.onNodeWithTag("settings-voice-korean-support").assertIsDisplayed()
                compose.onAllNodesWithText("Processing location:", substring = true).assertCountEquals(0)
                captureThemePair("batch2-settings-voice")
                captureP1Pair("p1-settings-voice-ko")

                compose.runOnIdle { screenMode = "p1_approval_toast" }
                compose.waitForIdle()
                compose.onAllNodesWithTag("tool-approval-security-warning").assertCountEquals(1)
                compose.onNodeWithTag("nara-approval-warning-cause-security").assertIsDisplayed()
                compose.onNodeWithTag("nara-approval-warning-cause-hidden_chars").assertIsDisplayed()
                compose.onNodeWithTag("nara-approval-warning-escaped-p1-u20-approval-1").assertIsDisplayed()
                val toastBounds = compose.onNodeWithTag("account-limit-notice-banner").getUnclippedBoundsInRoot()
                val approveBounds = compose.onNodeWithTag("tool-approval-approve-p1-u20-approval-1").getUnclippedBoundsInRoot()
                val rootBounds360 = compose.onNodeWithTag("p1-surface-root").getUnclippedBoundsInRoot()
                assertTrue(
                    "Toast bottom (${toastBounds.bottom}) must stay above Approve button top (${approveBounds.top})",
                    toastBounds.bottom <= approveBounds.top,
                )
                assertTrue(approveBounds.right <= rootBounds360.right)
                captureP1Pair("p1-approval-toast-nonoverlap")
                compose.onNodeWithTag("tool-approval-approve-p1-u20-approval-1").assertIsNotEnabled()
                compose.onNodeWithTag("tool-approval-deny-p1-u20-approval-1").assertIsEnabled().performClick()
                compose.waitForIdle()
                compose.onNodeWithTag("tool-approval-confirm").assertIsDisplayed()
                compose.onNodeWithTag("tool-approval-confirm-warning").assertIsDisplayed()
                captureP1Pair("p1-confirm-danger")
                compose.onNodeWithText("취소").performClick()
                compose.waitForIdle()

                compose.runOnIdle {
                    p1UsageFooterState = resolveNaraUsageFooterState(listOf(0, 48))
                    p1UpdateNoticeLabel = "확인된 새 CLI 업데이트 있음"
                    p1HasCliUpdate = true
                    screenMode = "p1_nav_drawer"
                }
                compose.waitForIdle()
                compose.onNodeWithTag("nav-pane-footer-divider").assertIsDisplayed()
                compose.onNodeWithTag("nav-pane-usage-indicator", useUnmergedTree = true).assertIsDisplayed()
                compose.onNodeWithText("1개 소진", useUnmergedTree = true).assertIsDisplayed()
                compose.onNodeWithTag("nav-pane-settings-cli-label", useUnmergedTree = true).assertIsDisplayed()
                compose.onNodeWithTag("nav-pane-settings-update-dot", useUnmergedTree = true).assertIsDisplayed()
                val navRootBounds = compose.onNodeWithTag("nara-responsive-nav-pane").getUnclippedBoundsInRoot()
                val pinnedRowBounds = compose.onNodeWithTag("nav-pane-pinned-row-sess-pinned-1").getUnclippedBoundsInRoot()
                val pinnedOverflowBounds = compose.onNodeWithTag("session-overflow-button", useUnmergedTree = true).getUnclippedBoundsInRoot()
                assertTrue(
                    "Pinned row right margin must be >= 8dp",
                    navRootBounds.right - pinnedRowBounds.right >= AgentFlowSpacing.s2u,
                )
                assertTrue(
                    "Pinned row overflow button right margin must be >= 8dp",
                    navRootBounds.right - pinnedOverflowBounds.right >= AgentFlowSpacing.s2u,
                )
                captureP1Pair("p1-nav-drawer-footer")
                compose.runOnIdle {
                    p1UsageFooterState = resolveNaraUsageFooterState(listOf(75, 80))
                    p1UpdateNoticeLabel = null
                    p1HasCliUpdate = false
                }
                compose.waitForIdle()
                compose.onAllNodesWithTag("nav-pane-usage-indicator", useUnmergedTree = true).assertCountEquals(0)
                compose.onAllNodesWithTag("nav-pane-settings-cli-label", useUnmergedTree = true).assertCountEquals(0)

                compose.runOnIdle {
                    p1EarlierTurnsState = EarlierTurnsState.IDLE
                    screenMode = "p1_earlier_turns"
                }
                compose.waitForIdle()
                compose.onNodeWithTag("earlier-turns-button").assertIsDisplayed().assertIsEnabled()
                compose.onNodeWithText("이전 턴 더 보기 (14)").assertIsDisplayed()
                captureP1Pair("p1-earlier-turns")
                compose.runOnIdle { p1EarlierTurnsState = EarlierTurnsState.LOADING }
                compose.waitForIdle()
                compose.onNodeWithTag("earlier-turns-loading").assertIsDisplayed()
                compose.onNodeWithText("이전 턴을 불러오는 중...").assertIsDisplayed()
                compose.runOnIdle { p1EarlierTurnsState = EarlierTurnsState.START_REACHED }
                compose.waitForIdle()
                compose.onNodeWithTag("earlier-turns-start").assertIsDisplayed()
                compose.onNodeWithText("대화의 시작이에요").assertIsDisplayed()
                compose.runOnIdle { p1EarlierTurnsState = EarlierTurnsState.FAILED }
                compose.waitForIdle()
                compose.onNodeWithTag("earlier-turns-failed").assertIsDisplayed()
                compose.onNodeWithText("다시 시도").assertIsDisplayed()

                val pagedSessionId = createSession("이전 턴 실서버 검증")
                sqlite(
                    """
                    INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, kind)
                    SELECT s.id, 'paged-turn-' || printf('%02d', c.n), s.root_thread_id, 'completed',
                      datetime('2027-01-01 00:00:00', '+' || c.n || ' minutes'),
                      datetime('2027-01-01 00:00:30', '+' || c.n || ' minutes'),
                      'user'
                    FROM sessions s,
                      (WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 25) SELECT n FROM r) c
                    WHERE s.id = '$pagedSessionId'
                    ORDER BY c.n;
                    INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                    SELECT s.id, 'paged-msg-' || printf('%02d', c.n), s.root_thread_id, 'paged-turn-' || printf('%02d', c.n), c.n, 'user_message', 'completed',
                      json_object(
                        'id', 'paged-msg-' || printf('%02d', c.n),
                        'kind', 'user_message',
                        'status', 'completed',
                        'input', json_object('text', '실서버 턴 메시지 ' || printf('%02d', c.n))
                      ),
                      datetime('2027-01-01 00:00:00', '+' || c.n || ' minutes'),
                      datetime('2027-01-01 00:00:30', '+' || c.n || ' minutes')
                    FROM sessions s,
                      (WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 25) SELECT n FROM r) c
                    WHERE s.id = '$pagedSessionId'
                    ORDER BY c.n;
                    """.trimIndent(),
                )
                val invalidItemCursorResult = runBlocking {
                    owner.sessions.loadEarlierTurns(pagedSessionId, beforeTurnId = "paged-msg-06", turns = 20)
                }
                assertTrue(invalidItemCursorResult.isFailure)

                val earlierVm = ProjectSessionViewModel(
                    repository = owner.sessions,
                    realtimeRepository = null,
                )
                earlierVm.openSession(pagedSessionId, "P1")
                await {
                    !earlierVm.state.value.isLoading &&
                        earlierVm.state.value.hasEarlierTurns &&
                        earlierVm.state.value.oldestTurnId == "paged-turn-06"
                }
                assertEquals(5, earlierVm.state.value.earlierTurnsCount)
                assertEquals(20, earlierVm.state.value.messages.size)
                assertEquals("paged-msg-06", earlierVm.state.value.messages.first().messageId)
                assertEquals("paged-msg-25", earlierVm.state.value.messages.last().messageId)

                earlierVm.loadEarlierTurns()
                earlierVm.loadEarlierTurns()
                await { earlierVm.state.value.earlierTurnsState == EarlierTurnsState.START_REACHED }
                assertFalse(earlierVm.state.value.hasEarlierTurns)
                assertEquals(0, earlierVm.state.value.earlierTurnsCount)
                assertEquals("paged-turn-01", earlierVm.state.value.oldestTurnId)
                assertEquals(25, earlierVm.state.value.messages.size)
                assertEquals("paged-msg-01", earlierVm.state.value.messages.first().messageId)
                assertEquals("paged-msg-25", earlierVm.state.value.messages.last().messageId)

                sqlite(
                    """
                    INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, kind)
                    SELECT s.id, 'paged-turn-26', s.root_thread_id, 'completed',
                      datetime('2027-01-01 00:00:00', '+26 minutes'),
                      datetime('2027-01-01 00:00:30', '+26 minutes'),
                      'user'
                    FROM sessions s
                    WHERE s.id = '$pagedSessionId';
                    INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                    SELECT s.id, 'paged-msg-26', s.root_thread_id, 'paged-turn-26', 26, 'user_message', 'completed',
                      json_object(
                        'id', 'paged-msg-26',
                        'kind', 'user_message',
                        'status', 'completed',
                        'input', json_object('text', '실서버 턴 메시지 26')
                      ),
                      datetime('2027-01-01 00:00:00', '+26 minutes'),
                      datetime('2027-01-01 00:00:30', '+26 minutes')
                    FROM sessions s
                    WHERE s.id = '$pagedSessionId';
                    """.trimIndent(),
                )
                earlierVm.refresh()
                await { earlierVm.state.value.messages.lastOrNull()?.messageId == "paged-msg-26" }
                assertEquals(26, earlierVm.state.value.messages.size)
                assertEquals("paged-msg-01", earlierVm.state.value.messages.first().messageId)
                assertEquals("paged-msg-26", earlierVm.state.value.messages.last().messageId)
                assertEquals("paged-turn-01", earlierVm.state.value.oldestTurnId)
                assertEquals(EarlierTurnsState.START_REACHED, earlierVm.state.value.earlierTurnsState)

                compose.runOnIdle {
                    p1OpenedLiveAgentTargets = emptyList()
                    screenMode = "p1_live_agent_detail"
                }
                compose.waitForIdle()
                compose.onAllNodesWithText("실행 중인 에이전트", substring = true).assertCountEquals(0)
                compose.onAllNodesWithText("대화 고정", substring = true).assertCountEquals(0)
                compose.onNodeWithTag("session-agent-item-p1-live-agent-1").performClick()
                compose.waitForIdle()
                compose.onNodeWithTag("nara-agent-detail-view").assertIsDisplayed()
                compose.onNodeWithTag("nara-agent-detail-face").assertIsDisplayed()
                compose.onNodeWithTag("nara-agent-detail-elapsed").assertIsDisplayed()
                compose.onNodeWithText("2분", substring = true).assertIsDisplayed()
                compose.onNodeWithTag("nara-agent-detail-readonly-note").performScrollTo().assertIsDisplayed()
                compose.onAllNodesWithTag("nara-agent-detail-composer").assertCountEquals(0)
                captureP1Pair("p1-live-agent-detail-readonly")
                compose.onNodeWithTag("nara-agent-detail-expand").performScrollTo().performClick()
                compose.waitForIdle()
                assertEquals(
                    listOf<SessionAgentTarget>(SessionAgentTarget.Task(sessionId = sessionId, taskId = "p1-task-1")),
                    p1OpenedLiveAgentTargets,
                )

                compose.runOnIdle { screenMode = "p1_settings_devices_s1" }
                compose.waitForIdle()
                compose.onNodeWithText("기기").performClick()
                compose.waitForIdle()
                compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("settings-devices-remote-encrypted"))
                compose.onNodeWithTag("settings-devices-remote-encrypted").assertIsDisplayed()
                compose.onNodeWithText("미지원").assertIsDisplayed()
                compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("settings-registered-hosts"))
                compose.onNodeWithText("서울 Mac · host1a").assertIsDisplayed()
                compose.onNodeWithText("서울 Mac · host9z").assertIsDisplayed()
                captureP1Pair("p1-settings-devices-s1")

                val discoveryStarted = CompletableDeferred<Unit>()
                val discoveryGate = CompletableDeferred<Unit>()
                val raceWorkspace = object : Workspace by workspace {
                    override suspend fun providerModelsDiscovery(host: HostProfile): Result<Map<String, ProviderDiscoveryInfo>> {
                        discoveryStarted.complete(Unit)
                        discoveryGate.await()
                        return Result.success(
                            mapOf("claude" to ProviderDiscoveryInfo(status = "ok")),
                        )
                    }
                }
                val raceWorkspaceVm = WorkspaceViewModel(raceWorkspace, DevicePrefs(RuntimeEnvironment.getApplication()))
                runBlocking {
                    val staleDiscovery = async { raceWorkspaceVm.providerModelsDiscovery(owner.host) }
                    discoveryStarted.await()
                    raceWorkspaceVm.clearProviderDiscovery()
                    discoveryGate.complete(Unit)
                    staleDiscovery.await()
                }
                assertTrue(raceWorkspaceVm.providerDiscovery.value.isEmpty())

                val cleanDecoded = json.decodeFromString(
                    ChatModelsResponseDto.serializer(),
                    """{"models":[{"accountId":"acct-1","provider":"provider-a","model":"model-ok","label":"Model OK"}]}""",
                )
                assertTrue(cleanDecoded.dropped.isEmpty)
                assertEquals(null, cleanDecoded.dropped.noticeLineKo())
            } finally {
                ChatModelDroppedRegistry.clear()
                compose.runOnIdle { screenMode = "session" }
                compose.waitForIdle()
            }

            call("POST", "/api/sessions/$sessionId/archive", "{}")
            await { conversation.state.value.session?.isArchived == true }
            compose.onNodeWithText("보관된 대화입니다").performScrollTo().assertIsDisplayed()
            val archivedSnapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }
            assertTrue(archivedSnapshot.knownSessionIds?.contains(sessionId) == true)
            assertTrue(archivedSnapshot.projects.flatMap { it.sessions }.none { it.sessionId == sessionId })
            assertTrue(archivedSnapshot.providers.entries.isNotEmpty())
            assertTrue(archivedSnapshot.providers.entries.all { it.displayName.isNotBlank() })

            compose.onNodeWithContentDescription("보내기").assertDoesNotExist()
            compose.runOnIdle { conversation.sendMessage() }
            compose.waitForIdle()
            assertFalse(conversation.state.value.isSending)
            assertEquals("0", sqlite("SELECT COUNT(*) FROM turns WHERE session_id='$sessionId';"))
            assertEquals("보낼 초안", conversation.state.value.inputText)
            val archivedSend = runBlocking { owner.sessions.sendMessage(sessionId, "보낼 초안") }
            assertTrue(archivedSend.isFailure)

            compose.runOnIdle {
                conversation.closeSession(sessionId)
                screenMode = "inbox"
            }
            compose.onNodeWithText("질문 알림").performScrollTo().assertIsDisplayed()
            compose.onAllNodesWithTag("inbox-resolve-ib-3375-q").assertCountEquals(0)
            compose.onAllNodesWithTag("inbox-dismiss-ib-3375-q").assertCountEquals(0)
            compose.onAllNodesWithTag("inbox-resolve-ib-3375-a").assertCountEquals(0)
            compose.onAllNodesWithTag("inbox-resolve-ib-3375-c").assertCountEquals(0)
            compose.onNodeWithText("원격 확인 알림").performScrollTo().assertIsDisplayed()
            compose.onNodeWithTag("inbox-resolve-ib-3375").performScrollTo().performClick()
            await { inboxResolved && notificationsVm.state.value.busyIds.isEmpty() }
            assertEquals("resolved", call("GET", "/api/inbox/ib-3375").text("status"))
            assertEquals(null, notificationsVm.state.value.actionError)
        } finally {
            conversation.closeSession(sessionId)
        }
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun sideChatCreatesReadOnlyChildWithoutParentTurnAndBlocksNested() {
        val workDir = File(root, "side-chat-work").apply { mkdirs() }
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"side-chat-proj","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val parentId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Parent Session"}""",
        ).text("sessionId")
        val deviceToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val device = Device(deviceToken, MobileScope.MOBILE_STANDARD.wire)
        val deviceRegistry = ActiveHostRegistry().apply {
            update(device.host.baseUrl, deviceToken, device.host.id, device.host.pairedAtEpochMs)
        }
        val deviceRetrofit = NetworkModule.provideRetrofit(
            NetworkModule.provideOkHttpClient(DynamicHostInterceptor(deviceRegistry)),
            json,
        )
        val deviceWorkspaceRepo = WorkspaceRepository(
            InMemoryHostRepository(listOf(device.host), deviceToken),
            deviceRegistry,
            NetworkModule.provideWorkspaceApi(deviceRetrofit),
            SessionExpiry(),
        ) { error("unused") }
        val deviceWorkspaceVm = WorkspaceViewModel(deviceWorkspaceRepo, DevicePrefs(RuntimeEnvironment.getApplication()))
        val child = runBlocking {
            device.sessions.createSideChat(parentId, "잠깐 질문").getOrThrow()
        }
        assertEquals(parentId, child.parentSessionId)
        assertEquals("side_chat", child.forkKind)
        assertTrue(child.isSideChat)
        assertEquals("0", sqlite("SELECT COUNT(*) FROM turns WHERE session_id='$parentId';"))
        assertEquals("1", sqlite("SELECT COUNT(*) FROM turns WHERE session_id='${child.sessionId}';"))

        val nested = runBlocking { device.sessions.createSideChat(child.sessionId, "중첩 질문") }
        assertTrue(nested.isFailure)
        assertEquals(
            "따로 물어본 대화 안에서는 다시 따로 물어볼 수 없어요.",
            nested.exceptionOrNull()?.message,
        )

        val pmSessionId = call(
            "POST",
            "/api/orchestration/projects/$projectId/pm",
            "{}",
        ).getValue("session").jsonObject.text("id")
        val liveWorkTasks = runBlocking { device.pmWorkTasks.listWorkTasks(pmSessionId).getOrThrow() }
        assertEquals("desk-work-tasks/1", liveWorkTasks.schema)
        assertEquals(pmSessionId, liveWorkTasks.sessionId)
        assertEquals(projectId, liveWorkTasks.projectId)
        assertEquals(0, liveWorkTasks.pm.answerCount)
        assertTrue(liveWorkTasks.tasks.isEmpty())
        val liveBatches = runBlocking { device.swarmBatches.listBatches(projectId).getOrThrow() }
        assertTrue(liveBatches.isEmpty())
        val resumableBefore = call("GET", "/api/sessions/resumable").getValue("sessions").jsonArray
        assertTrue(resumableBefore.none { it.jsonObject.text("id") == pmSessionId })
        assertEquals("0", sqlite("SELECT COUNT(*) FROM turns WHERE session_id='$pmSessionId';"))

        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val readonlyDevice = Device(readonlyToken, MobileScope.MOBILE_READONLY.wire)
        val staleReadonly = Device(readonlyToken, MobileScope.MOBILE_STANDARD.wire)
        val readonlyListed = runBlocking { readonlyDevice.pmWorkTasks.listWorkTasks(pmSessionId).getOrThrow() }
        assertEquals(pmSessionId, readonlyListed.sessionId)
        val localReadonlyContinue = runBlocking {
            readonlyDevice.pmWorkTasks.continuePmTeam(pmSessionId)
        }.exceptionOrNull() as PmWorkTasksException
        assertEquals(403, localReadonlyContinue.httpStatus)
        val localReadonlyResume = runBlocking {
            readonlyDevice.pmWorkTasks.resumeWorkTask(pmSessionId, "slice-blocked")
        }.exceptionOrNull() as PmWorkTasksException
        assertEquals(403, localReadonlyResume.httpStatus)
        val localReadonlyRetry = runBlocking {
            readonlyDevice.swarmBatches.retryBatch(projectId, "batch-4", "abcdef0123456789", listOf("dev"))
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(403, localReadonlyRetry.httpStatus)
        val localReadonlyApprove = runBlocking {
            readonlyDevice.swarmBatches.approveBatch(projectId, "batch-4", "abcdef0123456789", true)
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(403, localReadonlyApprove.httpStatus)

        val serverReadonlyContinue = runBlocking {
            staleReadonly.pmWorkTasks.continuePmTeam(pmSessionId)
        }.exceptionOrNull() as PmWorkTasksException
        assertEquals(403, serverReadonlyContinue.httpStatus)
        val serverReadonlyResume = runBlocking {
            staleReadonly.pmWorkTasks.resumeWorkTask(pmSessionId, "slice-blocked")
        }.exceptionOrNull() as PmWorkTasksException
        assertEquals(403, serverReadonlyResume.httpStatus)
        val serverReadonlyRetry = runBlocking {
            staleReadonly.swarmBatches.retryBatch(projectId, "batch-4", "abcdef0123456789", listOf("dev"))
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(403, serverReadonlyRetry.httpStatus)
        val serverReadonlyApprove = runBlocking {
            staleReadonly.swarmBatches.approveBatch(projectId, "batch-4", "abcdef0123456789", true)
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(403, serverReadonlyApprove.httpStatus)
        assertTrue(staleReadonly.answered.any { it == "403 /api/sessions/$pmSessionId/resume-recovery" })
        assertTrue(staleReadonly.answered.any { it == "403 /api/sessions/$pmSessionId/work-tasks/slice-blocked/resume" })
        assertTrue(staleReadonly.answered.any { it == "403 /api/projects/$projectId/swarm/batches/batch-4/retry" })
        assertTrue(staleReadonly.answered.any { it == "403 /api/projects/$projectId/swarm/batches/batch-4/approve" })

        val pmVm = PmWorkTasksViewModel(device.pmWorkTasks).apply {
            bind(
                host = device.host,
                parentSessionId = pmSessionId,
                projectId = projectId,
                available = true,
                onPmSession = true,
            )
        }
        await { !pmVm.state.value.isLoading && pmVm.state.value.snapshot != null }

        val liveSnapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        assertTrue(liveSnapshot.sessionsAgentsAvailable)
        assertTrue(liveSnapshot.sessionsHandoffAvailable)

        val liveAgentsActive = runBlocking {
            device.overview.loadSessionAgents(device.host, parentId, SessionAgentsScope.ACTIVE).getOrThrow()
        }
        assertEquals("desk-session-agents/1", liveAgentsActive.schema)
        assertEquals(parentId, liveAgentsActive.sessionId)
        assertEquals(SessionAgentsScope.ACTIVE, liveAgentsActive.scope)
        assertTrue(liveAgentsActive.revision.isNotBlank())
        val liveAgentsPast = runBlocking {
            device.overview.loadSessionAgents(device.host, parentId, SessionAgentsScope.PAST).getOrThrow()
        }
        assertEquals(SessionAgentsScope.PAST, liveAgentsPast.scope)
        assertEquals(liveAgentsActive.revision, liveAgentsPast.revision)
        val readonlyLiveAgents = runBlocking {
            readonlyDevice.overview.loadSessionAgents(readonlyDevice.host, parentId, SessionAgentsScope.ACTIVE).getOrThrow()
        }
        assertEquals(parentId, readonlyLiveAgents.sessionId)
        val badLiveCursor = runBlocking {
            device.overview.loadSessionAgents(device.host, parentId, SessionAgentsScope.ACTIVE, cursor = "invalid-live-cursor")
        }.exceptionOrNull() as SessionAgentsException
        assertEquals(400, badLiveCursor.httpStatus)
        assertTrue(badLiveCursor.isInvalidCursor)

        val parentSessionDetail = runBlocking { device.sessions.loadSession(parentId).getOrThrow() }
        val parentProvider = requireNotNull(parentSessionDetail.session.provider)
        val origAllowlistJson = call("GET", "/api/settings")
            .getValue("providers").jsonObject["allowlist"]?.toString() ?: "[]"
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"$parentProvider","model":"model-b","account":"default"},{"provider":"$parentProvider","model":"model-c","account":"default"},{"provider":"$parentProvider","model":"model-d","account":"default"}]}}""",
        )
        val readonlyHandoff = runBlocking {
            readonlyDevice.overview.contextHandoff(
                readonlyDevice.host,
                parentId,
                ContextHandoffRequest(provider = parentProvider, model = "model-b"),
            )
        }.exceptionOrNull() as ContextHandoffException
        assertEquals(403, readonlyHandoff.httpStatus)
        assertEquals("readonly_forbidden", readonlyHandoff.errorCode)

        val sideChatHandoff = runBlocking {
            device.overview.contextHandoff(
                device.host,
                child.sessionId,
                ContextHandoffRequest(provider = parentProvider, model = "model-b"),
            )
        }.exceptionOrNull() as ContextHandoffException
        assertEquals(409, sideChatHandoff.httpStatus)
        assertEquals("session_read_only", sideChatHandoff.errorCode)

        val liveHop1 = runBlocking {
            device.overview.contextHandoff(
                device.host,
                parentId,
                ContextHandoffRequest(provider = parentProvider, model = "model-b", note = "1단계 인계"),
            ).getOrThrow()
        }
        assertEquals(parentId, liveHop1.session.sessionId)
        assertEquals(1, liveHop1.contextHandoff.seqIndex)
        assertEquals(1, liveHop1.contextHandoff.sources.size)
        assertEquals("model-b", liveHop1.contextHandoff.target.model)
        assertEquals(SESSION_CONTEXT_HANDOFF_NOTICE_CODE, liveHop1.noticeMessage?.noticeCode)

        val noChangeHandoff = runBlocking {
            device.overview.contextHandoff(
                device.host,
                parentId,
                ContextHandoffRequest(provider = parentProvider, model = "model-b"),
            )
        }.exceptionOrNull() as ContextHandoffException
        assertEquals(400, noChangeHandoff.httpStatus)
        assertEquals("handoff_no_change", noChangeHandoff.errorCode)

        val liveHop2 = runBlocking {
            device.overview.contextHandoff(
                device.host,
                parentId,
                ContextHandoffRequest(provider = parentProvider, model = "model-c"),
            ).getOrThrow()
        }
        assertEquals(2, liveHop2.contextHandoff.seqIndex)
        assertEquals(2, liveHop2.contextHandoff.sources.size)

        val liveHop3 = runBlocking {
            device.overview.contextHandoff(
                device.host,
                parentId,
                ContextHandoffRequest(provider = parentProvider, model = "model-d"),
            ).getOrThrow()
        }
        assertEquals(3, liveHop3.contextHandoff.seqIndex)
        assertEquals(3, liveHop3.contextHandoff.sources.size)
        assertEquals(4, liveHop3.contextHandoff.chain.size)
        assertEquals("model-d", liveHop3.contextHandoff.target.model)
        assertTrue(liveHop3.contextHandoff.chain.all { it.accountDisplayName == null })

        val reloadedAfterHandoff = runBlocking { device.sessions.loadSession(parentId).getOrThrow() }
        assertEquals(3, reloadedAfterHandoff.session.contextHandoff?.seqIndex)
        assertEquals(4, reloadedAfterHandoff.session.contextHandoff?.chain?.size)
        assertTrue(
            reloadedAfterHandoff.messages.any {
                it.noticeCode == SESSION_CONTEXT_HANDOFF_NOTICE_CODE && it.contextHandoff?.seqIndex == 3
            },
        )
        call("PATCH", "/api/settings", """{"providers":{"allowlist":$origAllowlistJson}}""")

        val skillEvidence = WorkTaskSkillEvidence(
            status = WorkTaskSkillDeliveryStatus.DELIVERED,
            attempt = 1,
            provider = "provider-a",
            workerReadConfirmed = false,
            workerReadStatus = "unobservable",
            counts = WorkTaskSkillEvidenceCounts(listAllowedCount = 1, bodyDeliveredAllowedCount = 1),
            skills = persistentListOf(
                WorkTaskSkillEvidenceEntry(
                    skillId = "pdf-guide",
                    status = WorkTaskSkillDeliveryStatus.DELIVERED,
                    bodyStatus = WorkTaskSkillDeliveryStatus.DELIVERED,
                    source = "project_approved",
                    version = "1.2.0",
                    approvalVersion = 2,
                    bodyBytes = 512,
                    deliveryChannel = WorkTaskSkillDeliveryChannel.MCP,
                    hostRead = true,
                    bodyDeliveredToWorker = true,
                    workerReadConfirmed = false,
                    workerReadStatus = "unobservable",
                ),
            ),
        )
        val selectiveUnsupportedEvidence = WorkTaskSkillEvidence(
            status = WorkTaskSkillDeliveryStatus.UNOBSERVABLE,
            reason = "skill_transport_unsupported",
            attempt = 1,
            provider = "provider-b",
            workerReadConfirmed = false,
            workerReadStatus = "unobservable",
        )
        val doneTask = WorkTaskItem(
            id = "slice-copy",
            ref = "copy",
            batchId = "plan-1",
            kind = "ad",
            title = "광고 문구 /Users/alice/secret.txt",
            status = WorkTaskStatus.DONE,
            rawStatus = "done",
            completion = WorkTaskCompletion.HUMAN_APPROVAL,
            provider = "provider-a",
            model = "model-a",
            attempt = 1,
            sessionId = "session-copy",
            children = WorkTaskChildrenCounts(running = 1, done = 1),
            team = WorkTaskTeamSummary(
                state = WorkTaskTeamState.RUNNING,
                rawState = "running",
                usedTokens = 4_200L,
                limitTokens = 1_000_000L,
                usageComplete = false,
            ),
            skillEvidence = skillEvidence,
        )
        val unsupportedMcpTask = WorkTaskItem(
            id = "slice-mcp-unsupported",
            ref = "draft",
            batchId = "plan-1",
            kind = "ad",
            title = "외부 초안",
            status = WorkTaskStatus.NEEDS_REVIEW,
            rawStatus = "needs_review",
            reason = "provider_mcp_unsupported",
            completion = WorkTaskCompletion.HUMAN_APPROVAL,
            provider = "provider-c",
            attempt = 1,
            sessionId = "session-draft",
        )
        val selectiveTask = WorkTaskItem(
            id = "slice-selective",
            ref = "selective",
            batchId = "plan-1",
            kind = "ad",
            title = "선택형 확인",
            status = WorkTaskStatus.NEEDS_REVIEW,
            rawStatus = "needs_review",
            reason = "result",
            completion = WorkTaskCompletion.HUMAN_APPROVAL,
            provider = "provider-b",
            attempt = 1,
            sessionId = "session-selective",
            team = WorkTaskTeamSummary(
                state = WorkTaskTeamState.FINISHED,
                rawState = "finished",
                usedTokens = 12_000L,
                limitTokens = 100_000L,
                usageComplete = true,
            ),
            skillEvidence = selectiveUnsupportedEvidence,
        )
        val needsReviewStoppedTask = WorkTaskItem(
            id = "slice-review-stop",
            ref = "review-stop",
            batchId = "plan-1",
            kind = "ad",
            title = "확인 대기 멈춤",
            status = WorkTaskStatus.NEEDS_REVIEW,
            rawStatus = "needs_review",
            reason = "result",
            completion = WorkTaskCompletion.HUMAN_APPROVAL,
            provider = "provider-a",
            attempt = 1,
            sessionId = "session-review-stop",
            canResume = false,
            team = WorkTaskTeamSummary(
                state = WorkTaskTeamState.STOPPED,
                rawState = "stopped",
                stopReason = WorkTaskTeamStopReason.BUDGET,
                rawStopReason = "budget",
                usedTokens = 100_000L,
                limitTokens = 100_000L,
                usageComplete = false,
            ),
        )
        val waitingStoppedTask = WorkTaskItem(
            id = "slice-wait-stop",
            ref = "wait-stop",
            batchId = "plan-1",
            kind = "ad",
            title = "선행 작업 대기 멈춤",
            status = WorkTaskStatus.WAITING,
            rawStatus = "waiting",
            reason = "dependency",
            waitingFor = persistentListOf(WorkTaskWaitingFor(ref = "copy", title = "광고 문구")),
            completion = WorkTaskCompletion.HUMAN_APPROVAL,
            provider = "provider-a",
            attempt = 1,
            sessionId = "session-wait-stop",
            canResume = false,
            team = WorkTaskTeamSummary(
                state = WorkTaskTeamState.STOPPED,
                rawState = "stopped",
                stopReason = WorkTaskTeamStopReason.TIMEOUT,
                rawStopReason = "timeout",
                usedTokens = 50_000L,
                limitTokens = 100_000L,
                usageComplete = true,
            ),
        )
        val blockedTask = WorkTaskItem(
            id = "slice-blocked",
            ref = "dev",
            batchId = "plan-1",
            kind = "dev",
            title = "코드 작업",
            status = WorkTaskStatus.NEEDS_REVIEW,
            rawStatus = "needs_review",
            reason = "worker_permission",
            completion = WorkTaskCompletion.CHECKS,
            provider = "provider-a",
            unblock = WorkTaskUnblockTarget.PROJECT_PERMISSION,
            unobserved = persistentListOf("todo", "children", "changedFiles"),
        )
        val zeroTasksPmSnapshot = liveWorkTasks.copy(
            pm = WorkTaskPmSummary(
                answerCount = 0,
                children = WorkTaskChildrenCounts(blocked = 1, unconfirmed = 1),
                team = WorkTaskTeamSummary(
                    state = WorkTaskTeamState.STOPPED,
                    rawState = "stopped",
                    stopReason = WorkTaskTeamStopReason.BUDGET,
                    rawStopReason = "budget",
                    usedTokens = 1_000_000L,
                    limitTokens = 1_000_000L,
                    usageComplete = false,
                ),
            ),
            tasks = persistentListOf(),
        )
        val batch4TasksSnapshot = liveWorkTasks.copy(
            pm = WorkTaskPmSummary(
                answerCount = liveWorkTasks.pm.answerCount,
                children = WorkTaskChildrenCounts(running = 1, done = 1),
                team = WorkTaskTeamSummary(
                    state = WorkTaskTeamState.RUNNING,
                    rawState = "running",
                    usedTokens = 4_200L,
                    limitTokens = 1_000_000L,
                    usageComplete = false,
                ),
            ),
            tasks = persistentListOf(
                doneTask,
                unsupportedMcpTask,
                needsReviewStoppedTask,
                waitingStoppedTask,
                blockedTask,
            ),
        )
        val detailSnapshot = WorkTaskDetailSnapshot(
            task = doneTask,
            result = WorkTaskResult(
                type = WorkTaskRequestType.RESULT,
                rawType = "result",
                title = "광고 문구 확정",
                content = WorkTaskRequestContent.Approval(content = "확정 문구"),
            ),
            childItems = persistentListOf(
                WorkTaskChildItem(
                    id = "mate-lead",
                    title = "조사 진행",
                    role = "coordinator",
                    status = SubagentStatus.IN_PROGRESS,
                    rawStatus = "in_progress",
                ),
                WorkTaskChildItem(
                    id = "mate-visit",
                    title = "매장 조사",
                    status = SubagentStatus.IN_PROGRESS,
                    rawStatus = "in_progress",
                    waiting = SubagentWaitingKind.APPROVAL,
                    unconfirmed = false,
                ),
            ),
        )
        val endedTurnDetailSnapshot = WorkTaskDetailSnapshot(
            task = selectiveTask,
            childItems = persistentListOf(
                WorkTaskChildItem(
                    id = "mate-ended-unconfirmed",
                    title = "종료 후 미확인 팀원",
                    status = SubagentStatus.IN_PROGRESS,
                    rawStatus = "in_progress",
                    unconfirmed = false,
                ),
            ),
        )
        val batchWithWarningAndBlocked = SwarmBatch(
            batchId = "batch-4",
            planSha = "abcdef0123456789",
            state = SwarmBatchState.PROPOSED,
            slices = persistentListOf(
                SwarmSlice(
                    ref = "dev",
                    task = "코드 수정",
                    provider = "provider-a",
                    model = "model-a",
                    startable = false,
                    blocked = SwarmSliceBlocked("composition_required", "작업 흐름을 지정해 주세요."),
                ),
            ),
            warnings = persistentListOf(
                SwarmPlanWarning(
                    code = "worker_permission",
                    message = "권한 상한 때문에 /Users/alice/repo 자동 작업이 막힐 수 있어요.",
                    unblock = WorkTaskUnblockTarget.PERMISSION_LIMITS,
                ),
            ),
        )
        val ssotBatch = SwarmBatch(
            batchId = "batch-ssot",
            planSha = "fedcba9876543210",
            state = SwarmBatchState.PARTIAL_FAILURE,
            slices = persistentListOf(
                SwarmSlice(
                    ref = "s-done",
                    sliceId = "task-ssot-done",
                    status = SwarmSliceStatus.UNKNOWN,
                    task = "이미 완료된 작업",
                    provider = "provider-a",
                    model = "model-a",
                    retryable = true,
                ),
                SwarmSlice(
                    ref = "s-running",
                    sliceId = "task-ssot-running",
                    status = SwarmSliceStatus.FAILED,
                    task = "실행 중 작업",
                    provider = "provider-a",
                    model = "model-a",
                    retryable = true,
                ),
                SwarmSlice(
                    ref = "s-review",
                    sliceId = "task-ssot-review",
                    status = SwarmSliceStatus.FAILED,
                    task = "확인 필요 작업",
                    provider = "provider-a",
                    model = "model-a",
                    retryable = true,
                ),
                SwarmSlice(
                    ref = "s-no-result",
                    sliceId = "task-ssot-no-result",
                    status = SwarmSliceStatus.FAILED,
                    task = "결과 없음 개별 재개 대상",
                    provider = "provider-a",
                    model = "model-a",
                    retryable = true,
                ),
                SwarmSlice(
                    ref = "s-failed",
                    sliceId = "task-ssot-failed",
                    status = SwarmSliceStatus.FAILED,
                    task = "실패 재시도 대상",
                    provider = "provider-a",
                    model = "model-a",
                    retryable = true,
                ),
                SwarmSlice(
                    ref = "s-unknown",
                    sliceId = "task-ssot-unknown",
                    status = SwarmSliceStatus.UNKNOWN,
                    task = "미확인 슬라이스",
                    provider = "provider-a",
                    model = "model-a",
                    retryable = true,
                ),
            ),
            integration = SwarmBatchIntegration(
                unknownSliceIds = persistentListOf("task-ssot-done", "task-ssot-unknown"),
            ),
        )
        val ssotTasks = persistentListOf(
            WorkTaskItem(
                id = "task-ssot-done",
                ref = "s-done",
                batchId = "batch-ssot",
                kind = "dev",
                title = "이미 완료된 작업",
                status = WorkTaskStatus.DONE,
                rawStatus = "done",
                runId = "run-1",
            ),
            WorkTaskItem(
                id = "task-ssot-running",
                ref = "s-running",
                batchId = "batch-ssot",
                kind = "dev",
                title = "실행 중 작업",
                status = WorkTaskStatus.RUNNING,
                rawStatus = "running",
            ),
            WorkTaskItem(
                id = "task-ssot-review",
                ref = "s-review",
                batchId = "batch-ssot",
                kind = "ad",
                title = "확인 필요 작업",
                status = WorkTaskStatus.NEEDS_REVIEW,
                rawStatus = "needs_review",
                reason = "result",
                canResume = false,
            ),
            WorkTaskItem(
                id = "task-ssot-no-result",
                ref = "s-no-result",
                batchId = "batch-ssot",
                kind = "ad",
                title = "결과 없음 개별 재개 대상",
                status = WorkTaskStatus.NEEDS_REVIEW,
                rawStatus = "needs_review",
                reason = "no_result",
                canResume = true,
            ),
            WorkTaskItem(
                id = "task-ssot-failed",
                ref = "s-failed",
                batchId = "batch-ssot",
                kind = "dev",
                title = "실패 재시도 대상",
                status = WorkTaskStatus.FAILED,
                rawStatus = "failed",
                canResume = true,
            ),
            WorkTaskItem(
                id = "task-ssot-unknown-locked",
                ref = "s-unknown-locked",
                batchId = "batch-review-only",
                kind = "dev",
                title = "재시도 잠긴 미확인 작업",
                status = WorkTaskStatus.UNKNOWN,
                rawStatus = "unknown",
                canResume = false,
            ),
        )
        val ssotOnlyReviewBatch = ssotBatch.copy(
            batchId = "batch-review-only",
            slices = persistentListOf(
                SwarmSlice(
                    ref = "s-review",
                    sliceId = "task-ssot-review",
                    status = SwarmSliceStatus.FAILED,
                    task = "확인 필요 작업",
                    provider = "provider-a",
                    model = "model-a",
                    retryable = true,
                ),
                SwarmSlice(
                    ref = "s-unknown-locked",
                    sliceId = "task-ssot-unknown-locked",
                    status = SwarmSliceStatus.UNKNOWN,
                    task = "재시도 잠긴 미확인 작업",
                    provider = "provider-a",
                    model = "model-a",
                    retryable = true,
                ),
            ),
            integration = SwarmBatchIntegration(),
        )

        assertEquals("[경로 숨김]", sanitizeWorkTaskEvidenceText("/Users/alice/Acme Corp/Private/Plan.pdf"))
        assertEquals("[경로 숨김]", sanitizeWorkTaskEvidenceText("/Users/alice/Acme Corp (KR)/Private/Plan.pdf"))
        assertEquals("[경로 숨김]", sanitizeWorkTaskEvidenceText("/Users/alice/Acme.Co Ltd/Private/Plan.pdf"))
        assertEquals("[경로 숨김]", sanitizeWorkTaskEvidenceText("/Users/alice/결재 완료/Private/Plan.pdf"))
        assertEquals("[경로 숨김]", sanitizeWorkTaskEvidenceText("file:///C:/Private/Plan.pdf"))
        assertEquals("값:[경로 숨김]", sanitizeWorkTaskEvidenceText("값:/tmp/a.txt"))
        assertEquals(
            "See [경로 숨김] and a/b test",
            sanitizeWorkTaskEvidenceText("See /Users/alice/report.pdf and a/b test"),
        )
        assertEquals("[경로 숨김]", sanitizeWorkTaskEvidenceText("""C:\Users\Dev User\Private\Plan.pdf"""))
        assertEquals("[경로 숨김]", sanitizeWorkTaskEvidenceText("""C:\Users\Dev User\Acme (KR)\Private\Plan.pdf"""))
        assertEquals("[경로 숨김]", sanitizeWorkTaskEvidenceText("/Users/alice/Acme Corp/Private/Business Plan"))
        assertEquals("[경로 숨김]", sanitizeWorkTaskEvidenceText("/data/user/0/sample/files/Plan.pdf"))
        assertEquals("[경로 숨김]", sanitizeWorkTaskEvidenceText("C:/Users/Dev User/Private/Plan.pdf"))
        assertEquals(
            "경로 [경로 숨김] 진행 1/3",
            sanitizeWorkTaskEvidenceText("경로 /Users/alice/a.txt 진행 1/3"),
        )
        assertEquals(
            "확인 [경로 숨김] 후 README.md 열기",
            sanitizeWorkTaskEvidenceText("확인 /Users/alice/notes.md 후 README.md 열기"),
        )
        assertEquals(
            "문서 [경로 숨김] 확인",
            sanitizeWorkTaskEvidenceText("문서 /Users/alice/Acme Corp/Private/Plan.pdf 확인"),
        )
        assertEquals(
            "실패 ([경로 숨김])",
            sanitizeWorkTaskEvidenceText("실패 (/Users/alice/Acme Corp (KR)/Private/Plan.pdf)"),
        )

        val noticeEvents = DeskRealtimeEventParser.parseFrame(
            """{"type":"agent.item.completed","sessionId":"$pmSessionId","payload":{"sessionId":"$pmSessionId","item":{"id":"notice-1","kind":"notice","code":"team_result_missing","level":"warning","message":"팀 결과가 빠졌을 수 있어요."}}}""",
        )
        assertEquals(1, noticeEvents.size)
        val parsedNotice = noticeEvents.single() as DeskRealtimeEvent.SessionUpdated
        assertEquals(pmSessionId, parsedNotice.sessionId)

        val defaultGeneralSettings = runBlocking { deviceWorkspaceRepo.generalSettings(device.host).getOrThrow() }
        assertEquals("full", defaultGeneralSettings.ownerAutonomyCap)
        assertEquals("full", defaultGeneralSettings.unattendedAutonomyCap)
        call(
            "PATCH",
            "/api/settings",
            """{"autonomy":{"ownerCap":null,"unattendedCap":"read_only"}}""",
        )
        val partialGeneralSettings = runBlocking { deviceWorkspaceRepo.generalSettings(device.host).getOrThrow() }
        assertEquals("full", partialGeneralSettings.ownerAutonomyCap)
        assertEquals("read_only", partialGeneralSettings.unattendedAutonomyCap)
        call(
            "PATCH",
            "/api/settings",
            """{"autonomy":{"ownerCap":"supervised","unattendedCap":"read_only","default":"supervised"}}""",
        )
        val liveDeskSnapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val projectPermissionDest = AppDestination.Projects(
            start = ProjectStart.MANAGE,
            projectId = projectId,
            openPermissionTab = true,
        )
        assertEquals(projectId, projectPermissionDest.projectId)
        assertTrue(projectPermissionDest.openPermissionTab)
        assertEquals(SettingsStart.ACCESS, AppDestination.Settings(SettingsStart.ACCESS).start)

        val subagentCoordinator = SubagentControlCoordinator().apply {
            reset(pmSessionId)
            reconcileSnapshot(
                pmSessionId,
                listOf(
                    SubagentItem(
                        itemId = "sub-r2-1",
                        sessionId = pmSessionId,
                        childThreadId = "child-r2-1",
                        title = "분석 팀원",
                        model = "model-keep",
                        status = SubagentStatus.IN_PROGRESS,
                        controllable = true,
                        controlId = "ctrl-r2-1",
                    ),
                ),
            )
        }
        val mergedSubagentState = subagentCoordinator.applyRealtimeEvent(
            DeskRealtimeEvent.SubagentItemUpdated(
                sessionId = pmSessionId,
                eventType = "agent.item.updated",
                item = SubagentItem(
                    itemId = "sub-r2-1",
                    sessionId = pmSessionId,
                    childThreadId = "child-r2-1",
                    title = "분석 팀원",
                    model = null,
                    status = SubagentStatus.IN_PROGRESS,
                    controllable = true,
                    controlId = "ctrl-r2-1",
                ),
                timestampEpochMs = 1L,
            ),
        )
        assertEquals("model-keep", mergedSubagentState?.items?.single()?.model)
        assertEquals(
            SubagentStopBeginResult.Denied,
            subagentCoordinator.beginStop(
                itemId = "sub-r2-1",
                canWrite = true,
                isOffline = false,
                authExpired = false,
                isArchived = false,
                parentTurnActive = false,
            ),
        )
        assertTrue(
            subagentCoordinator.beginStop(
                itemId = "sub-r2-1",
                canWrite = true,
                isOffline = false,
                authExpired = false,
                isArchived = false,
                parentTurnActive = true,
            ) is SubagentStopBeginResult.Proceed,
        )

        val doneWithoutResultTask = WorkTaskItem(
            id = "slice-done-no-result",
            ref = "nores",
            batchId = "plan-missing",
            kind = "ad",
            title = "결과 누락 승인 작업",
            status = WorkTaskStatus.DONE,
            rawStatus = "done",
            completion = WorkTaskCompletion.HUMAN_APPROVAL,
            provider = "provider-a",
            attempt = 1,
            sessionId = "session-done-no-result",
            canResume = true,
            team = WorkTaskTeamSummary(
                state = WorkTaskTeamState.STOPPED,
                rawState = "stopped",
            ),
        )
        val doneWithoutResultDetail = WorkTaskDetailSnapshot(
            task = doneWithoutResultTask,
            result = null,
            childItems = persistentListOf(
                WorkTaskChildItem(
                    id = "mate-priority-team-stopped",
                    title = "팀 상태 우선 확인 팀원",
                    status = SubagentStatus.IN_PROGRESS,
                    rawStatus = "in_progress",
                ),
            ),
        )
        assertTrue(isWorkTaskDetailResultMissing(doneWithoutResultTask, doneWithoutResultDetail))
        assertEquals(
            WorkTaskResultBucket.MISSING,
            resolveWorkTaskResultBucket(doneWithoutResultTask, resultMissing = true),
        )

        val pendingUnverifiedState = PmWorkTasksUiState(
            hostId = device.host.id,
            projectId = projectId,
            parentSessionId = pmSessionId,
            available = true,
            snapshot = liveWorkTasks.copy(tasks = persistentListOf(doneWithoutResultTask)),
        )
        assertEquals(
            WorkTaskResultVerification.PENDING,
            pendingUnverifiedState.taskResultVerification(doneWithoutResultTask),
        )
        val pendingSummary = summarizeWorkTaskResults(
            pendingUnverifiedState.tasks,
            resultVerification = pendingUnverifiedState::taskResultVerification,
        )
        assertEquals(0, pendingSummary.succeeded)
        assertEquals(1, pendingSummary.deferred)
        assertFalse(pendingSummary.allComplete)

        val stubListCalls = AtomicInteger(0)
        val stubDetailCalls = AtomicInteger(0)
        val stubResumeCalls = AtomicInteger(0)
        val stubFailWith503 = AtomicBoolean(true)
        val stubListFails = AtomicBoolean(false)
        val stubDetailFails = AtomicBoolean(false)
        val stubTaskInRunning = AtomicBoolean(false)
        val stubReturnPresentResult = AtomicBoolean(false)
        val stubPmRepo = object : PmWorkTasksRepository {
            override suspend fun ensureProjectPm(projectId: String): Result<EnsureProjectPmResult> =
                Result.failure(UnsupportedOperationException())

            override suspend fun listWorkTasks(sessionId: String): Result<WorkTaskListSnapshot> {
                stubListCalls.incrementAndGet()
                if (stubFailWith503.get()) {
                    return Result.failure(
                        PmWorkTasksException(
                            httpStatus = 503,
                            errorCode = "capability_unavailable",
                            message = "컴퓨터에서 작업 세션 기능이 꺼져 있습니다.",
                        ),
                    )
                }
                if (stubListFails.get()) {
                    return Result.failure(IOException("list read failed"))
                }
                val listedTask = if (stubTaskInRunning.get()) {
                    doneWithoutResultTask.copy(status = WorkTaskStatus.RUNNING, rawStatus = "running")
                } else {
                    doneWithoutResultTask
                }
                return Result.success(
                    liveWorkTasks.copy(
                        revision = "rev-same",
                        tasks = persistentListOf(listedTask),
                    ),
                )
            }

            override suspend fun getWorkTask(sessionId: String, taskId: String): Result<WorkTaskDetailSnapshot> {
                stubDetailCalls.incrementAndGet()
                if (stubDetailFails.get()) {
                    return Result.failure(IOException("detail read failed"))
                }
                val detailTask = if (stubTaskInRunning.get()) {
                    doneWithoutResultTask.copy(status = WorkTaskStatus.RUNNING, rawStatus = "running")
                } else {
                    doneWithoutResultTask
                }
                val detailResult = if (stubReturnPresentResult.get()) {
                    WorkTaskResult(
                        type = WorkTaskRequestType.RESULT,
                        rawType = "result",
                        title = "승인 완료",
                        content = WorkTaskRequestContent.Approval(content = "확정본"),
                    )
                } else {
                    null
                }
                return Result.success(doneWithoutResultDetail.copy(task = detailTask, result = detailResult))
            }

            override suspend fun pauseWorkTask(sessionId: String, taskId: String): Result<WorkTaskItem> =
                Result.success(doneWithoutResultTask)

            override suspend fun resumeWorkTask(sessionId: String, taskId: String): Result<WorkTaskItem> {
                stubResumeCalls.incrementAndGet()
                return Result.success(doneWithoutResultTask)
            }

            override suspend fun answerWorkRequest(
                sessionId: String,
                requestId: String,
                answer: WorkTaskAnswer,
            ): Result<WorkTaskAnswerReceipt> = Result.success(WorkTaskAnswerReceipt(requestId = requestId))

            override suspend fun continuePmTeam(sessionId: String): Result<PmTeamContinueReceipt> =
                Result.success(PmTeamContinueReceipt(sessionId = sessionId))
        }
        val stubPmVm = PmWorkTasksViewModel(stubPmRepo)
        stubPmVm.bind(
            host = device.host,
            parentSessionId = pmSessionId,
            projectId = projectId,
            available = true,
            onPmSession = true,
        )
        await { !stubPmVm.state.value.isLoading && stubPmVm.state.value.loadErrorHttpStatus == 503 }
        assertFalse(stubPmVm.state.value.available)
        val stateAfter503 = stubPmVm.state.value

        stubFailWith503.set(false)
        stubDetailFails.set(true)
        stubPmVm.refresh()
        await {
            stubPmVm.state.value.available &&
                stubPmVm.state.value.taskResultVerification(doneWithoutResultTask) == WorkTaskResultVerification.FAILED
        }
        val failedDetailSummary = summarizeWorkTaskResults(
            stubPmVm.state.value.tasks,
            resultVerification = stubPmVm.state.value::taskResultVerification,
        )
        assertEquals(0, failedDetailSummary.succeeded)
        assertEquals(1, failedDetailSummary.deferred)
        assertFalse(failedDetailSummary.allComplete)

        stubDetailFails.set(false)
        stubTaskInRunning.set(true)
        stubPmVm.refresh()
        await { stubPmVm.state.value.tasks.singleOrNull()?.status == WorkTaskStatus.RUNNING }
        stubPmVm.openTask(doneWithoutResultTask.id)
        await { stubPmVm.state.value.activeDetail?.task?.status == WorkTaskStatus.RUNNING && !stubPmVm.state.value.isLoadingDetail }
        val detailCountBeforeDoneTransition = stubDetailCalls.get()
        stubTaskInRunning.set(false)
        stubReturnPresentResult.set(true)
        stubPmVm.refresh()
        await {
            stubDetailCalls.get() > detailCountBeforeDoneTransition &&
                stubPmVm.state.value.taskResultVerification(doneWithoutResultTask) == WorkTaskResultVerification.PRESENT
        }
        val verifiedDoneSummary = summarizeWorkTaskResults(
            stubPmVm.state.value.tasks,
            resultVerification = stubPmVm.state.value::taskResultVerification,
        )
        assertEquals(1, verifiedDoneSummary.succeeded)
        assertTrue(verifiedDoneSummary.allComplete)

        stubDetailFails.set(true)
        stubPmVm.loadDetail(doneWithoutResultTask.id)
        await {
            !stubPmVm.state.value.isLoadingDetail &&
                stubPmVm.state.value.taskResultVerification(doneWithoutResultTask) == WorkTaskResultVerification.FAILED
        }
        stubListFails.set(true)
        stubPmVm.forceRefreshAfterReconnect()
        await {
            !stubPmVm.state.value.isLoading &&
                stubPmVm.state.value.loadError != null
        }
        assertEquals(
            WorkTaskResultVerification.PENDING,
            stubPmVm.state.value.taskResultVerification(doneWithoutResultTask),
        )
        val failedReconnectSummary = summarizeWorkTaskResults(
            stubPmVm.state.value.tasks,
            resultVerification = stubPmVm.state.value::taskResultVerification,
        )
        assertEquals(0, failedReconnectSummary.succeeded)
        assertFalse(failedReconnectSummary.allComplete)
        stubListFails.set(false)
        stubDetailFails.set(false)

        stubReturnPresentResult.set(false)
        stubPmVm.forceRefreshAfterReconnect()
        await {
            stubPmVm.state.value.available &&
                stubPmVm.state.value.loadError == null &&
                stubPmVm.state.value.snapshot != null &&
                stubPmVm.state.value.isTaskResultMissing(doneWithoutResultTask)
        }
        val missingSummary = summarizeWorkTaskResults(
            stubPmVm.state.value.tasks,
            resultVerification = stubPmVm.state.value::taskResultVerification,
        )
        assertEquals(0, missingSummary.succeeded)
        assertEquals(1, missingSummary.missing)
        assertFalse(missingSummary.allComplete)

        stubPmVm.openTask(doneWithoutResultTask.id)
        await { stubPmVm.state.value.activeDetail != null && !stubPmVm.state.value.isLoadingDetail }
        val detailCountBeforeReconnect = stubDetailCalls.get()
        stubPmVm.markConnectionStale()
        assertTrue(stubPmVm.state.value.detailRefreshPendingAfterReconnect)
        stubPmVm.handleRealtimeUpdate(
            DeskRealtimeEvent.WorkTasksUpdated(
                sessionId = pmSessionId,
                projectId = projectId,
                revision = "rev-same",
                action = "updated",
                timestampEpochMs = 1L,
            ),
        )
        await {
            stubDetailCalls.get() > detailCountBeforeReconnect &&
                !stubPmVm.state.value.detailRefreshPendingAfterReconnect
        }
        val pmCrossRefreshCount = AtomicInteger(0)
        stubPmVm.resumeTask(
            taskId = doneWithoutResultTask.id,
            offline = false,
            estopActive = false,
            hostMode = HostMode.NORMAL,
            isSessionArchived = true,
            onMutated = { pmCrossRefreshCount.incrementAndGet() },
        )
        assertEquals(0, stubResumeCalls.get())
        assertEquals(0, pmCrossRefreshCount.get())
        stubPmVm.resumeTask(
            taskId = doneWithoutResultTask.id,
            offline = false,
            estopActive = false,
            hostMode = HostMode.NORMAL,
            isSessionArchived = false,
            onMutated = { pmCrossRefreshCount.incrementAndGet() },
        )
        await { pmCrossRefreshCount.get() == 1 && stubResumeCalls.get() == 1 }

        val recordedVmRetryCalls = mutableListOf<Pair<String, List<String>?>>()
        val stubSwarmRepo = object : SwarmBatchRepository {
            override suspend fun listBatches(projectId: String, state: String, limit: Int): Result<List<SwarmBatch>> =
                Result.success(listOf(ssotBatch, ssotOnlyReviewBatch))

            override suspend fun inspectBatch(projectId: String, batchId: String): Result<SwarmBatch> =
                Result.success(ssotBatch)

            override suspend fun approveBatch(
                projectId: String,
                batchId: String,
                planSha: String,
                compositionsShown: Boolean,
            ): Result<SwarmBatchDecisionOutcome> = Result.success(SwarmBatchDecisionOutcome())

            override suspend fun rejectBatch(
                projectId: String,
                batchId: String,
                planSha: String,
            ): Result<SwarmBatchDecisionOutcome> = Result.success(SwarmBatchDecisionOutcome())

            override suspend fun reviseBatch(
                projectId: String,
                batchId: String,
                planSha: String,
                baseOid: String?,
                slices: List<SwarmSlicePatch>,
            ): Result<SwarmBatch> = Result.success(ssotBatch)

            override suspend fun retryBatch(
                projectId: String,
                batchId: String,
                planSha: String,
                sliceRefs: List<String>?,
            ): Result<SwarmBatchDecisionOutcome> {
                recordedVmRetryCalls += batchId to sliceRefs
                return Result.success(SwarmBatchDecisionOutcome())
            }
        }
        val swarmVm = SwarmPlanViewModel(stubSwarmRepo)
        swarmVm.bind(device.host, projectId)
        await { swarmVm.state.value.batches.size == 2 && !swarmVm.state.value.isLoading }
        swarmVm.retry(ssotBatch, sliceRefs = listOf("s-done"), sharedTasks = ssotTasks)
        assertTrue(swarmVm.state.value.batchErrors[ssotBatch.batchId] != null)
        assertTrue(recordedVmRetryCalls.isEmpty())
        swarmVm.retry(ssotBatch, sliceRefs = listOf("s-running"), sharedTasks = ssotTasks)
        assertTrue(recordedVmRetryCalls.isEmpty())
        swarmVm.retry(ssotBatch, sliceRefs = listOf("s-review"), sharedTasks = ssotTasks)
        assertTrue(recordedVmRetryCalls.isEmpty())
        val swarmCrossRefreshCount = AtomicInteger(0)
        swarmVm.retry(
            batch = ssotBatch,
            sliceRefs = listOf("s-no-result"),
            sharedTasks = ssotTasks,
            onMutated = { swarmCrossRefreshCount.incrementAndGet() },
        )
        await { recordedVmRetryCalls.size == 1 && swarmCrossRefreshCount.get() == 1 }
        assertEquals(ssotBatch.batchId to listOf("s-no-result"), recordedVmRetryCalls[0])
        swarmVm.retry(
            batch = ssotBatch,
            sliceRefs = null,
            sharedTasks = ssotTasks,
            onMutated = { swarmCrossRefreshCount.incrementAndGet() },
        )
        await { recordedVmRetryCalls.size == 2 && swarmCrossRefreshCount.get() == 2 }
        assertEquals(ssotBatch.batchId to listOf("s-failed"), recordedVmRetryCalls[1])

        val clickedUnblocks = mutableListOf<WorkTaskUnblockTarget>()
        val recordedBulkRetries = mutableListOf<Pair<String, List<String>?>>()
        val recordedTaskResumes = mutableListOf<String>()
        val recordedWorkTasksRefreshes = AtomicInteger(0)
        val recordedUsageOpens = AtomicInteger(0)
        var handoffCancelled = 0
        var handoffRetried = 0
        val selectedAgentScopes = mutableListOf<SessionAgentsScope>()
        val openedAgentTargets = mutableListOf<SessionAgentTarget>()
        var loadedMoreAgents = 0
        val fourHopHandoff = SessionContextHandoff(
            seqIndex = 3,
            sources = listOf(
                ContextHandoffHop(provider = "provider-a", model = "model-a", accountId = "acct-1", accountDisplayName = "업무용"),
                ContextHandoffHop(provider = "provider-b", model = "model-b"),
                ContextHandoffHop(provider = "provider-c", model = "model-c"),
            ),
            target = ContextHandoffHop(provider = "provider-d", model = "model-d", accountId = "acct-hidden"),
        )
        val unobservableAgentsPage = SessionAgentsPage(
            sessionId = parentId,
            projectId = projectId,
            scope = SessionAgentsScope.ACTIVE,
            revision = "rev-batch5",
            observation = SessionAgentsObservation.UNOBSERVABLE,
            unobserved = listOf("children"),
            counts = null,
            taskCounts = SessionAgentCounts(running = 1, done = 1, active = 1, past = 1, total = 2),
            items = listOf(
                SessionAgentItem(
                    key = "task-clickable",
                    kind = SessionAgentKind.TASK,
                    status = SessionAgentStatus.RUNNING,
                    title = "작업 조사",
                    provider = "provider-a",
                    model = "model-a",
                    reason = "worker_permission",
                    unobserved = listOf("children"),
                    target = SessionAgentTarget.Task(sessionId = parentId, taskId = "slice-copy"),
                    accountLabel = "업무용",
                ),
                SessionAgentItem(
                    key = "task-run-disabled",
                    kind = SessionAgentKind.TASK,
                    status = SessionAgentStatus.BLOCKED,
                    title = "미지원 실행 대상",
                    provider = "provider-b",
                    reason = "run_blocked",
                    target = SessionAgentTarget.Run(runId = "run-unsupported-404"),
                    accountLabel = null,
                ),
                SessionAgentItem(
                    key = "task-unknown-target",
                    kind = SessionAgentKind.TEAMMATE,
                    status = SessionAgentStatus.WAITING,
                    title = "미지원 이동 대상",
                    provider = "provider-b",
                    reason = "unknown_future_reason",
                    target = null,
                    accountLabel = null,
                ),
            ),
            nextCursor = "cur-page-2",
        )
        assertEquals("확인할 수 없음", SessionOverviewFormatter.formatAgentsSummary(unobservableAgentsPage))
        val observedPaginatedPage = SessionAgentsPage(
            sessionId = parentId,
            projectId = projectId,
            scope = SessionAgentsScope.ACTIVE,
            revision = "rev-batch5-50plus",
            observation = SessionAgentsObservation.OBSERVED,
            counts = SessionAgentCounts(running = 52, waiting = 1, done = 3, active = 53, past = 3, total = 56),
            items = List(50) { idx ->
                SessionAgentItem(
                    key = "agent-active-$idx",
                    kind = SessionAgentKind.TEAMMATE,
                    status = SessionAgentStatus.RUNNING,
                    title = "활성 팀원 #${idx + 1}",
                    provider = "provider-a",
                    model = "model-a",
                )
            },
            nextCursor = "cur-active-page-2",
        )
        assertEquals("작업 중 50+ · 이전 3", SessionOverviewFormatter.formatAgentsSummary(observedPaginatedPage, 50))
        val evidenceDir = (
            System.getenv("AF_BATCH4_EVIDENCE_DIR")
                ?: System.getProperty("af.batch4.evidence.dir")
                ?: System.getenv("AF_EVIDENCE_DIR")
                ?: System.getProperty("af.evidence.dir")
            )
            ?.takeIf { it.isNotBlank() }
            ?.let(::File)
        val batch5EvidenceDir = (
            System.getenv("AF_BATCH5_EVIDENCE_DIR")
                ?: System.getProperty("af.batch5.evidence.dir")
                ?: System.getenv("AF_EVIDENCE_DIR")
                ?: System.getProperty("af.evidence.dir")
            )
            ?.takeIf { it.isNotBlank() }
            ?.let(::File)
        val batch6EvidenceDir = (
            System.getenv("AF_BATCH6_EVIDENCE_DIR")
                ?: System.getProperty("af.batch6.evidence.dir")
            )
            ?.takeIf { it.isNotBlank() }
            ?.let(::File)

        val b6BotId = call(
            "POST",
            "/api/bots",
            """{"displayName":"B6 Replay Bot","slug":"b6-replay-bot","role":"Workflow Replay"}""",
        ).getValue("bot").jsonObject.text("botId")
        val b6WfId = "wf-b6-replay"
        call(
            "POST",
            "/api/bots/$b6BotId/workflows",
            """{"workflowId":"$b6WfId","name":"리플레이 검증 워크플로","enabled":true,"steps":[{"stepName":"v1-check-step","kind":"file","mode":"write","relPath":"home/b6-v1.txt","contentFromStateKey":"body","outputKey":"out1"},{"stepName":"v1-summary-step","kind":"file","mode":"write","relPath":"home/b6-v1b.txt","contentFromStateKey":"body","outputKey":"out2"}]}""",
        )
        val b6Run1Id = call(
            "POST",
            "/api/bots/$b6BotId/workflows/$b6WfId/run",
            """{"initialState":{"body":"v1-run-body"}}""",
        ).getValue("workflowRun").jsonObject.text("workflowRunId")
        await {
            val stepsDetail = runBlocking { device.workspace.flowRunSteps(device.host, b6Run1Id).getOrNull() }
            stepsDetail?.snapshot != null && stepsDetail.steps.isNotEmpty()
        }
        call(
            "PATCH",
            "/api/bots/$b6BotId/workflows/$b6WfId",
            """{"name":"리플레이 검증 워크플로 v2","enabled":true,"steps":[{"stepName":"v2-only-step","kind":"file","mode":"write","relPath":"home/b6-v2.txt","contentFromStateKey":"body","outputKey":"out2"}]}""",
        )
        val b6RunsAfterV2 = runBlocking { device.botOps.loadBotDetail(b6BotId).getOrThrow() }.workflows
        val b6Run1Summary = b6RunsAfterV2.first { it.workflowRunId == b6Run1Id }
        assertEquals(1, b6Run1Summary.runNumber)
        assertEquals(1, b6Run1Summary.definitionVersion)
        val b6Run1Steps = runBlocking { device.workspace.flowRunSteps(device.host, b6Run1Id).getOrThrow() }
        val b6Run1Snapshot = requireNotNull(b6Run1Steps.snapshot)
        assertEquals(1, b6Run1Snapshot.version)
        assertFalse(b6Run1Snapshot.behaviorSha256.isNullOrBlank())
        assertEquals(listOf("v1-check-step", "v1-summary-step"), b6Run1Snapshot.nodes.map { it.stepName })
        assertTrue(b6Run1Snapshot.nodes.none { it.stepName == "v2-only-step" })
        val b6BotOpsSteps = runBlocking { device.botOps.loadWorkflowRunSteps(b6Run1Id).getOrThrow() }
        assertEquals(b6Run1Snapshot.version, b6BotOpsSteps.snapshot?.version)
        assertEquals(b6Run1Snapshot.nodes.map { it.nodeId }, b6BotOpsSteps.snapshot?.nodes?.map { it.nodeId })
        val b6AllDisplayStates = listOf(
            "succeeded" to WorkflowStepDisplayState.SUCCEEDED,
            "failed" to WorkflowStepDisplayState.FAILED,
            "running" to WorkflowStepDisplayState.RUNNING,
            "skipped" to WorkflowStepDisplayState.SKIPPED,
            "not_run" to WorkflowStepDisplayState.NOT_RUN,
            "awaiting_approval" to WorkflowStepDisplayState.AWAITING_APPROVAL,
            "cancelled" to WorkflowStepDisplayState.CANCELLED,
        )
        b6AllDisplayStates.forEach { (wire, expected) ->
            assertEquals(expected, WorkflowStepDisplayState.fromWire(wire))
        }
        val b6TrialProbeClient = okhttp3.OkHttpClient()
        val b6TrialReq = okhttp3.Request.Builder()
            .url("${device.host.baseUrl.trimEnd('/')}/api/bots/$b6BotId/workflow-trials")
            .header("Authorization", "Bearer ${pairedToken(MobileScope.MOBILE_STANDARD)}")
            .post("{}".toRequestBody("application/json".toMediaType()))
            .build()
        val b6TrialStatus = b6TrialProbeClient.newCall(b6TrialReq).execute().use { it.code }
        assertTrue("mobile token must not access owner-only workflow-trials, got $b6TrialStatus", b6TrialStatus in setOf(403, 404))

        val b6LegacyRun = b6Run1Summary.copy(
            workflowRunId = "wf-legacy-no-snapshot",
            runNumber = null,
            definitionVersion = 1,
            snapshot = null,
            steps = persistentListOf(
                WorkflowStepExecution(
                    stepIndex = 0,
                    attempt = 1,
                    kind = "file",
                    status = "succeeded",
                    displayState = WorkflowStepDisplayState.SUCCEEDED,
                    outputSummary = "기존 단계 기록 폴백",
                ),
            ),
        )
        val b6WarningApproval = SessionToolApproval(
            approvalId = "b6-cap-warn-1",
            sessionId = parentId,
            turnId = "turn-b6-cap-1",
            provider = "claude",
            requestId = "req-b6-cap-1",
            toolName = "Bash",
            toolInput = json.parseToJsonElement("""{"command":"rm -rf ./tmp-cache"}"""),
            riskLevel = ToolApprovalRiskLevel.HIGH,
            mobileApprovable = true,
            actionHash = "a".repeat(64),
            status = "pending",
            decision = null,
            decisionReason = null,
            decidedBy = null,
            createdAt = "2027-01-02T00:00:00Z",
            expiresAt = "2099-01-01T00:00:00Z",
            decidedAt = null,
            consumedAt = null,
            securityWarning = "<b>보안 경고</b> [원격 명령](https://example.invalid) 실행 전 대상 경로를 직접 확인해 주세요.",
        )
        val b6EmptyPlanApproval = SessionToolApproval(
            approvalId = "b6-cap-plan-1",
            sessionId = parentId,
            turnId = "turn-b6-cap-2",
            provider = "claude",
            requestId = "req-b6-cap-2",
            toolName = "ExitPlanMode",
            toolInput = json.parseToJsonElement("{}"),
            riskLevel = ToolApprovalRiskLevel.MEDIUM,
            mobileApprovable = true,
            actionHash = "b".repeat(64),
            status = "pending",
            decision = null,
            decisionReason = null,
            decidedBy = null,
            createdAt = "2027-01-02T00:00:00Z",
            expiresAt = "2099-01-01T00:00:00Z",
            decidedAt = null,
            consumedAt = null,
        )
        assertFalse(
            ParityPermissionPolicy.canApproveTool(
                scope = MobileScope.MOBILE_STANDARD.wire,
                approval = b6EmptyPlanApproval,
                nowEpochMs = System.currentTimeMillis(),
            ),
        )
        assertTrue(
            ParityPermissionPolicy.canApproveTool(
                scope = MobileScope.MOBILE_STANDARD.wire,
                approval = b6EmptyPlanApproval.copy(toolInput = json.parseToJsonElement("""{"plan":"수정"}""")),
                nowEpochMs = System.currentTimeMillis(),
            ),
        )
        val b6BusyWorkflowReduced = BotLiveReducer.reduce(
            BotLiveUiState(
                workflows = persistentListOf(b6Run1Summary),
                busyWorkflowRunIds = kotlinx.collections.immutable.persistentSetOf(b6Run1Id),
            ),
            BotLiveUiIntent.WorkflowStepsLoaded(b6Run1Summary.copy(steps = b6Run1Steps.steps)),
        ).state
        assertTrue(b6Run1Id in b6BusyWorkflowReduced.busyWorkflowRunIds)
        var b6LiveRunCardState by mutableStateOf(b6Run1Summary.copy(completedSteps = 1, snapshot = null, steps = persistentListOf()))
        var b6RunCardLoadCalls = 0
        val b6BotsForUi = persistentListOf(
            BotSummary(
                botId = "bot-b6-alpha",
                slug = "alpha",
                displayName = "알파 봇",
                role = "assistant",
                cardState = CardState.WORKING,
                characterState = BotCharacterState.WORKING,
                hueSlot = AgentHueSlot.SLOT_1,
                policyEpoch = 1,
                identitySeed = "seed-alpha",
                stateRaw = "running",
            ),
            BotSummary(
                botId = "bot-b6-beta",
                slug = "beta",
                displayName = "베타 봇",
                role = "reviewer",
                cardState = CardState.IDLE,
                characterState = BotCharacterState.IDLE,
                hueSlot = AgentHueSlot.SLOT_2,
                policyEpoch = 1,
                identitySeed = "seed-beta",
                stateRaw = "idle",
            ),
            BotSummary(
                botId = "bot-b6-gamma",
                slug = "gamma",
                displayName = "감마 봇",
                role = "planner",
                cardState = CardState.PAUSED,
                characterState = BotCharacterState.PAUSED,
                hueSlot = AgentHueSlot.SLOT_3,
                policyEpoch = 1,
                identitySeed = "seed-gamma",
                stateRaw = "paused",
            ),
        )
        val b6CatalogState = BotCatalogUiState(
            selectedCategoryId = "all",
            categories = persistentListOf(
                BotTemplateCategory("all", "전체"),
                BotTemplateCategory("ops", "운영 자동화"),
                BotTemplateCategory("dev", "개발 지원"),
            ),
            templates = persistentListOf(
                BotTemplateSummary(
                    templateId = "tpl-b6-1",
                    packId = "pack-b6",
                    packVersion = 1,
                    galleryCategory = "ops",
                    titleKo = "릴리스 점검 봇",
                    summaryKo = "배포 전 체크리스트를 점검하고 요약합니다.",
                    source = "builtin",
                ),
            ),
        )
        val b6BaseRoom = RoomSummary(
            roomId = "room-b6-edit-1",
            name = "초기 그룹",
            mode = "round_robin",
            memberCount = 2,
            turnSeq = 2,
            maxHops = 6,
            chainStatus = "idle",
            members = listOf("bot-b6-alpha", "bot-b6-beta"),
        )
        var b6RoomUiState by mutableStateOf(
            RoomThreadUiState(
                roomId = b6BaseRoom.roomId,
                room = b6BaseRoom,
            ),
        )
        var b6RoomSaveAttempts = 0
        val b6MixedEmptySwarmBatch = SwarmBatch(
            batchId = "batch-b6-mixed-empty",
            planSha = "1234567890abcdef",
            state = SwarmBatchState.PROPOSED,
            slices = persistentListOf(
                SwarmSlice(ref = "valid-1", task = "API 계약 검증", provider = "claude", model = "claude-sonnet"),
                SwarmSlice(ref = "empty-2", task = "{}", provider = "claude", model = "claude-sonnet"),
            ),
        )
        assertFalse(b6MixedEmptySwarmBatch.hasApprovablePlan)
        val b6DiscoveryPartial = ProviderDiscoveryInfo(
            status = "live",
            omittedModelCount = 4,
            omittedModelReasons = persistentListOf(
                OmittedModelReasonSummary("duplicate_id", 1, persistentListOf("gemini-4-neon")),
                OmittedModelReasonSummary("unsupported_model", 1, persistentListOf("default")),
                OmittedModelReasonSummary("invalid_id", 2),
            ),
        )
        val b6DiscoveryAllOmitted = ProviderDiscoveryInfo(
            status = "failed",
            failureKind = "all_omitted",
            omittedModelCount = 3,
            omittedModelReasons = persistentListOf(
                OmittedModelReasonSummary("invalid_entry", 2),
                OmittedModelReasonSummary("policy_blocked", 1),
            ),
        )
        val b6PickerDirectory = ProviderDirectory(
            persistentListOf(
                ProviderEntry(ProviderId("agy"), "AGY", usesLogin = false, discovery = b6DiscoveryPartial),
                ProviderEntry(ProviderId("codex"), "Codex", usesLogin = true, discovery = b6DiscoveryAllOmitted),
            ),
        )
        val b6PickerOptions = listOf(
            ChatModelOption(accountId = "host:agy", provider = "agy", model = "gemini-4-neon", label = "Gemini 4 Neon", providerLabel = "AGY"),
            ChatModelOption(accountId = "host:agy", provider = "agy", model = "gemini-4-helium", label = "Gemini 4 Helium", providerLabel = "AGY"),
        )
        val b6OmittedNoticeText = "첨부 이미지 2건이 인라인 용량 한도를 넘어 요청에서 제외됐어요. 필요한 화면은 파일 경로로 다시 확인해 주세요."
        val b6ProgressCard = buildRoomProgressWorkingCard(
            progress = RoomProgressState(
                roomId = "room-b6",
                botId = b6BotId,
                displayName = "리플레이 봇",
                phase = "waiting_tool",
                label = "도구 실행 대기 중 · bash",
            ),
            nowMs = 10_000L,
            startedAtMs = 5_000L,
        )
        var darkThemeMode by mutableStateOf(false)
        var batch4Surface by mutableStateOf("pm_team_zero")
        var pmCanContinue by mutableStateOf(false)
        var backBarTask by mutableStateOf(needsReviewStoppedTask)
        var swarmCanEdit by mutableStateOf(true)
        var swarmArchived by mutableStateOf(false)
        var batch5OverviewAgentsAvailable by mutableStateOf(true)
        var swarmWorkTasksOverride by mutableStateOf(
            PmWorkTasksUiState(
                hostId = device.host.id,
                projectId = projectId,
                parentSessionId = pmSessionId,
                available = true,
                snapshot = liveWorkTasks.copy(tasks = ssotTasks),
            ),
        )

        fun capturePairTo(outDir: File?, baseName: String) {
            if (outDir == null) return
            outDir.mkdirs()
            listOf(false to "light", true to "dark").forEach { (dark, suffix) ->
                compose.runOnIdle { darkThemeMode = dark }
                compose.waitForIdle()
                val bitmap = compose.runOnIdle {
                    val views = WindowInspector.getGlobalWindowViews().filter { it.width > 0 && it.height > 0 }
                    val rootView = views.first()
                    val rootLoc = IntArray(2)
                    rootView.getLocationOnScreen(rootLoc)
                    Bitmap.createBitmap(rootView.width, rootView.height, Bitmap.Config.ARGB_8888).also { bmp ->
                        val canvas = Canvas(bmp)
                        views.forEach { view ->
                            val loc = IntArray(2)
                            view.getLocationOnScreen(loc)
                            canvas.save()
                            canvas.translate((loc[0] - rootLoc[0]).toFloat(), (loc[1] - rootLoc[1]).toFloat())
                            view.draw(canvas)
                            canvas.restore()
                        }
                    }
                }
                FileOutputStream(File(outDir, "$baseName-$suffix.png")).use { out ->
                    bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
                }
            }
            compose.runOnIdle { darkThemeMode = false }
            compose.waitForIdle()
        }

        fun captureBatch4Pair(baseName: String) = capturePairTo(evidenceDir, baseName)

        fun captureBatch5Pair(baseName: String) = capturePairTo(batch5EvidenceDir, baseName)

        fun captureBatch6Pair(baseName: String) = capturePairTo(batch6EvidenceDir, baseName)

        compose.setContent {
            val livePmState by pmVm.state.collectAsState()
            AgentFlowTheme(darkTheme = darkThemeMode) {
                CompositionLocalProvider(LocalCursorBlinkEnabled provides false) {
                    Surface(
                        modifier = Modifier.fillMaxSize(),
                        color = AgentFlowTokens.colors.bg,
                    ) {
                        key(batch4Surface) {
                        if (batch4Surface == "unblock_permission_limits") {
                            SettingsScreen(
                                start = SettingsStart.ACCESS,
                                host = device.host,
                                serverVersion = liveDeskSnapshot.serverVersion,
                                reachable = true,
                                prefs = DevicePrefsState(),
                                onNotifications = {},
                                onReadAloud = {},
                                onQuietHours = {},
                                onQuietRange = { _, _ -> },
                                onDisplayMode = {},
                                onFollowUps = {},
                                onProjects = {},
                                onSchedules = {},
                                onBots = {},
                                writable = true,
                                workspace = deviceWorkspaceVm,
                                onOpenScope = {},
                                onOpenUsage = { recordedUsageOpens.incrementAndGet() },
                                onOpenIncidents = {},
                                onOpenReference = {},
                                onOpenPairing = {},
                                onSignOut = {},
                                devices = Loadable.Loaded(DeviceOverview(emptyList(), apnsEnabled = false, fcmEnabled = false)),
                                nowMs = System.currentTimeMillis(),
                                onLoadDevices = {},
                                onRevokeCurrentDevice = {},
                                onRegisterBiometric = {},
                                onBack = {},
                                updatesState = UpdatesUiState(),
                                onRefreshUpdates = {},
                            )
                        } else if (batch4Surface == "unblock_project_permission") {
                            WorkspaceScreen(
                                host = device.host,
                                snapshot = liveDeskSnapshot,
                                splitProjects = false,
                                selected = projectId,
                                onSelectProject = {},
                                online = true,
                                scope = device.host.scope,
                                workspace = deviceWorkspaceVm,
                                onRefresh = {},
                                onSearch = {},
                                onRequest = {},
                                onSession = { _, _ -> },
                                onEvidence = {},
                                onModels = { Result.success(emptyList()) },
                                start = ProjectStart.MANAGE,
                                initialTab = ProjectTab.ENV,
                                onBack = {},
                                onOpenDrawer = {},
                                onAllWork = {},
                                lastReadEpochMs = 0L,
                            )
                        } else if (batch4Surface == "b6_schedules_bot_avatar") {
                            BotCatalogScreen(
                                state = b6CatalogState,
                                installedBots = b6BotsForUi,
                                scope = MobileScope.MOBILE_STANDARD.wire,
                                estopActive = false,
                                hostMode = HostMode.UNKNOWN,
                                onSelectCategory = {},
                                onRetry = {},
                                onOpenBot = {},
                                onBack = {},
                            )
                        } else if (batch4Surface == "b6_room_members_edit") {
                            RoomThreadScreen(
                                state = b6RoomUiState,
                                installedBots = b6BotsForUi,
                                scope = MobileScope.MOBILE_STANDARD.wire,
                                estopActive = false,
                                hostMode = HostMode.NORMAL,
                                nowMs = System.currentTimeMillis(),
                                onEditInput = {},
                                onInsertMention = {},
                                onSendMessage = {},
                                onRetryDelivery = {},
                                onDiscardDelivery = {},
                                onUpdateRoom = { _, _, _ ->
                                    b6RoomSaveAttempts += 1
                                    b6RoomUiState = b6RoomUiState.copy(isUpdating = true, errorMessage = null)
                                },
                                onStopRoom = {},
                                onRetry = {},
                                onBack = {},
                            )
                        } else if (batch4Surface == "batch5_overview_agents") {
                            HostResourcesSheetBody(
                                state = HostResourcesUiState(sheetOpen = true),
                                currentProjectId = projectId,
                                overview = SessionOverviewBindings(
                                    sessionStatusLabel = "대기 중",
                                    data = SessionOverviewData(sessionId = parentId),
                                    sessionAgentsAvailable = batch5OverviewAgentsAvailable,
                                    sessionAgentsPage = observedPaginatedPage.takeIf { batch5OverviewAgentsAvailable },
                                    sessionAgentsLoadedCount = if (batch5OverviewAgentsAvailable) 50 else 0,
                                    onOpenAgents = if (batch5OverviewAgentsAvailable) ({}) else null,
                                ),
                            )
                        } else {
                        Column(
                            modifier = Modifier
                                .fillMaxSize()
                                .verticalScroll(rememberScrollState())
                                .padding(AgentFlowSpacing.s3u),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                        ) {
                            when (batch4Surface) {
                                "pm_team_zero" -> {
                                    PmWorkTasksListContent(
                                        state = livePmState.copy(
                                            available = true,
                                            isLoading = false,
                                            snapshot = zeroTasksPmSnapshot,
                                        ),
                                        activeSessionId = pmSessionId,
                                        showHeader = true,
                                        onSelectFilter = {},
                                        onOpenTask = {},
                                        canContinueTeam = pmCanContinue,
                                        continueTeamDisabledReason = if (pmCanContinue) null else "보기만 권한에서는 처리할 수 없습니다.",
                                        onContinueTeam = {
                                            pmVm.continuePmTeam(
                                                offline = false,
                                                estopActive = false,
                                                hostMode = HostMode.NORMAL,
                                            )
                                        },
                                    )
                                    PmTeamSummaryStrip(
                                        team = null,
                                        children = null,
                                        isChildrenUnobserved = true,
                                        title = "미관찰 팀 상태",
                                        testTag = "pm-team-unobserved-strip",
                                    )
                                    PmTeamSummaryStrip(
                                        team = WorkTaskTeamSummary(
                                            state = WorkTaskTeamState.UNKNOWN,
                                            rawState = "future_state",
                                            stopReason = null,
                                            rawStopReason = "future_stop_reason",
                                            usedTokens = 250L,
                                            limitTokens = 1_000L,
                                            usageComplete = true,
                                        ),
                                        children = null,
                                        isChildrenUnobserved = false,
                                        title = "미지 팀 상태",
                                        testTag = "pm-team-unknown-strip",
                                    )
                                }
                                "pm_tasks_continue" -> {
                                    PmWorkTasksBackBar(
                                        task = backBarTask,
                                        isPastAttempt = false,
                                        newPmAnswerCount = 0,
                                        canPause = false,
                                        canResume = true,
                                        isBusy = false,
                                        onBackToPm = {},
                                        onPause = {},
                                        onResume = {},
                                    )
                                    PmWorkTasksListContent(
                                        state = PmWorkTasksUiState(
                                            hostId = device.host.id,
                                            projectId = projectId,
                                            parentSessionId = pmSessionId,
                                            available = true,
                                            snapshot = batch4TasksSnapshot,
                                            resultVerificationByTaskKey = persistentMapOf(
                                                workTaskScopeKey(doneTask) to WorkTaskResultVerification.PRESENT,
                                            ),
                                        ),
                                        activeSessionId = pmSessionId,
                                        showHeader = true,
                                        onSelectFilter = {},
                                        onOpenTask = {},
                                        onUnblock = { clickedUnblocks += it },
                                        canMutateTasks = true,
                                        onResumeTask = { recordedTaskResumes += it.id },
                                    )
                                }
                                "pm_detail_skill_team" -> {
                                    PmWorkTaskDetailHeaderCard(
                                        task = doneTask,
                                        detail = detailSnapshot,
                                        isPastAttempt = false,
                                        disabledReason = null,
                                        isBusy = false,
                                        actionError = null,
                                        actionNotice = null,
                                        selectedChoiceId = null,
                                        onSelectChoice = { _, _ -> },
                                        onAnswer = { _, _ -> },
                                        onUnblock = { clickedUnblocks += it },
                                    )
                                    PmWorkTaskDetailHeaderCard(
                                        task = selectiveTask,
                                        detail = endedTurnDetailSnapshot,
                                        isPastAttempt = false,
                                        disabledReason = null,
                                        isBusy = false,
                                        actionError = null,
                                        actionNotice = null,
                                        selectedChoiceId = null,
                                        onSelectChoice = { _, _ -> },
                                        onAnswer = { _, _ -> },
                                    )
                                    ProjectSubagentsSection(
                                        state = SubagentUiState(
                                            items = persistentListOf(
                                                SubagentItem(
                                                    itemId = "sub-ended-1",
                                                    sessionId = pmSessionId,
                                                    childThreadId = "child-ended-1",
                                                    title = "종료 턴 미확인 하위 작업",
                                                    status = SubagentStatus.IN_PROGRESS,
                                                    unconfirmed = false,
                                                    controllable = true,
                                                    controlId = "ctrl-ended-1",
                                                ),
                                            ),
                                        ),
                                        canWrite = true,
                                        isOffline = false,
                                        authExpired = false,
                                        isArchived = false,
                                        actions = ProjectSessionSubagentActions(),
                                        parentTurnActive = false,
                                    )
                                }
                                "swarm_warnings_notice" -> {
                                    SwarmPlanSection(
                                        state = SwarmPlanUiState(
                                            hostId = device.host.id,
                                            projectId = projectId,
                                            canEdit = swarmCanEdit,
                                            batches = persistentListOf(batchWithWarningAndBlocked),
                                        ),
                                        canEdit = swarmCanEdit,
                                        authExpired = false,
                                        isOffline = false,
                                        estopActive = false,
                                        hostMode = HostMode.NORMAL,
                                        actions = SwarmPlanActions(
                                            onRetry = { batch, refs ->
                                                recordedBulkRetries += batch.batchId to refs
                                            },
                                        ),
                                        onUnblock = { clickedUnblocks += it },
                                        workTasksState = swarmWorkTasksOverride.copy(
                                            actionError = "작업 상태가 바뀌어 처리하지 못했습니다 (HTTP 409).",
                                        ),
                                        onRefreshWorkTasks = { recordedWorkTasksRefreshes.incrementAndGet() },
                                        onResumeWorkTask = { recordedTaskResumes += it.id },
                                    )
                                    SessionMessageRow(
                                        message = ProjectSessionMessage(
                                            messageId = "notice-team-1",
                                            role = BotChatRole.SYSTEM,
                                            content = "팀 결과가 빠졌을 수 있어요.",
                                            noticeCode = "team_result_missing",
                                            noticeLevel = "warning",
                                        ),
                                        onChoiceSubmit = null,
                                    )
                                }
                                "swarm_ssot_retry" -> {
                                    SwarmPlanSection(
                                        state = SwarmPlanUiState(
                                            hostId = device.host.id,
                                            projectId = projectId,
                                            canEdit = swarmCanEdit,
                                            batches = persistentListOf(ssotBatch),
                                        ),
                                        canEdit = swarmCanEdit && !swarmArchived,
                                        authExpired = false,
                                        isOffline = false,
                                        estopActive = false,
                                        hostMode = HostMode.NORMAL,
                                        actions = SwarmPlanActions(
                                            onRetry = { batch, refs ->
                                                recordedBulkRetries += batch.batchId to refs
                                            },
                                        ),
                                        onUnblock = { clickedUnblocks += it },
                                        workTasksState = swarmWorkTasksOverride,
                                        onRefreshWorkTasks = { recordedWorkTasksRefreshes.incrementAndGet() },
                                        onResumeWorkTask = if (!swarmArchived) {
                                            { recordedTaskResumes += it.id }
                                        } else {
                                            null
                                        },
                                        isArchived = swarmArchived,
                                    )
                                }
                                "swarm_ssot_review_and_missing" -> {
                                    SwarmPlanSection(
                                        state = SwarmPlanUiState(
                                            hostId = device.host.id,
                                            projectId = projectId,
                                            canEdit = swarmCanEdit,
                                            batches = persistentListOf(ssotOnlyReviewBatch),
                                        ),
                                        canEdit = swarmCanEdit,
                                        authExpired = false,
                                        isOffline = false,
                                        estopActive = false,
                                        hostMode = HostMode.NORMAL,
                                        actions = SwarmPlanActions(
                                            onRetry = { batch, refs ->
                                                recordedBulkRetries += batch.batchId to refs
                                            },
                                        ),
                                        onUnblock = { clickedUnblocks += it },
                                        workTasksState = swarmWorkTasksOverride,
                                        onRefreshWorkTasks = { recordedWorkTasksRefreshes.incrementAndGet() },
                                        onResumeWorkTask = { recordedTaskResumes += it.id },
                                    )
                                    PmWorkTasksListContent(
                                        state = PmWorkTasksUiState(
                                            hostId = device.host.id,
                                            projectId = projectId,
                                            parentSessionId = pmSessionId,
                                            available = true,
                                            snapshot = liveWorkTasks.copy(
                                                tasks = persistentListOf(doneWithoutResultTask),
                                            ),
                                            activeTaskId = doneWithoutResultTask.id,
                                            activeDetail = doneWithoutResultDetail,
                                        ),
                                        activeSessionId = pmSessionId,
                                        showHeader = false,
                                        onSelectFilter = {},
                                        onOpenTask = {},
                                    )
                                    PmWorkTaskDetailHeaderCard(
                                        task = doneWithoutResultTask.copy(status = WorkTaskStatus.RUNNING, rawStatus = "running"),
                                        detail = doneWithoutResultDetail.copy(
                                            task = doneWithoutResultTask.copy(status = WorkTaskStatus.RUNNING, rawStatus = "running"),
                                        ),
                                        isPastAttempt = false,
                                        disabledReason = null,
                                        isBusy = false,
                                        actionError = null,
                                        actionNotice = null,
                                        selectedChoiceId = null,
                                        onSelectChoice = { _, _ -> },
                                        onAnswer = { _, _ -> },
                                    )
                                }
                                "batch5_handoff" -> {
                                    SessionMessageRow(
                                        message = ProjectSessionMessage(
                                            messageId = "notice-handoff-3",
                                            role = BotChatRole.SYSTEM,
                                            content = "컨텍스트 인계",
                                            noticeCode = SESSION_CONTEXT_HANDOFF_NOTICE_CODE,
                                            noticeLevel = "info",
                                            contextHandoff = fourHopHandoff,
                                        ),
                                        onChoiceSubmit = null,
                                    )
                                    NaraModelHandoffDivider(
                                        state = NaraModelHandoffState(
                                            hops = listOf(
                                                NaraModelHandoffHop("provider-a", "Provider A", "model-a"),
                                                NaraModelHandoffHop("provider-d", "Provider D", "model-d"),
                                            ),
                                            status = NaraModelHandoffStatus.FAILED,
                                            failureReason = "답변이 진행 중이에요. 끝난 뒤에 다시 전환해 주세요.",
                                        ),
                                        onCancelChange = { handoffCancelled += 1 },
                                        onRetry = { handoffRetried += 1 },
                                    )
                                }
                                "batch5_agents" -> {
                                    SessionAgentsSheetBody(
                                        scope = SessionAgentsScope.ACTIVE,
                                        page = unobservableAgentsPage,
                                        items = unobservableAgentsPage.items,
                                        isLoading = false,
                                        isLoadingMore = false,
                                        errorMessage = null,
                                        staleReloadNotice = "목록이 바뀌어 처음부터 다시 불러왔어요.",
                                        onSelectScope = { selectedAgentScopes += it },
                                        onLoadMore = { loadedMoreAgents += 1 },
                                        onRetry = {},
                                        onOpenTarget = { openedAgentTargets += it },
                                    )
                                }
                                "b6_approval_warning" -> {
                                    SessionToolApprovalsSection(
                                        state = SessionParityUiState(
                                            toolApprovals = persistentListOf(b6WarningApproval, b6EmptyPlanApproval),
                                        ),
                                        scope = MobileScope.MOBILE_STANDARD.wire,
                                        nowMs = System.currentTimeMillis(),
                                        onRefresh = {},
                                        onDecide = { _, _ -> },
                                    )
                                    SwarmPlanSection(
                                        state = SwarmPlanUiState(
                                            hostId = device.host.id,
                                            projectId = projectId,
                                            canEdit = true,
                                            batches = persistentListOf(b6MixedEmptySwarmBatch),
                                        ),
                                        canEdit = true,
                                        authExpired = false,
                                        isOffline = false,
                                        estopActive = false,
                                        hostMode = HostMode.NORMAL,
                                        actions = SwarmPlanActions(),
                                    )
                                }
                                "b6_model_picker_omitted" -> {
                                    CompositionLocalProvider(
                                        LocalProviderDirectory provides b6PickerDirectory,
                                        LocalProviderDiscovery provides mapOf(
                                            "agy" to b6DiscoveryPartial,
                                            "codex" to b6DiscoveryAllOmitted,
                                        ),
                                    ) {
                                        ChatModelPickerContent(
                                            result = Result.success(b6PickerOptions),
                                            selected = b6PickerOptions.first(),
                                            currentModel = "gemini-4-neon",
                                            permission = null,
                                            refresh = null,
                                            retryEnabled = true,
                                            snackbar = remember { SnackbarHostState() },
                                            onRetry = {},
                                            onSelectModel = {},
                                            onSelectEffort = {},
                                            onBack = {},
                                            currentProvider = "agy",
                                            droppedModels = DroppedModelsSummary(count = 2, fallbackReason = "클라이언트 필터"),
                                            modifier = Modifier.height(AgentFlowComponentSize.composerPanel * 2),
                                        )
                                    }
                                }
                                "b6_inline_media_progress" -> {
                                    WorkingCard(model = b6ProgressCard)
                                    SessionMessageRow(
                                        message = ProjectSessionMessage(
                                            messageId = "b6-err-budget",
                                            role = BotChatRole.SYSTEM,
                                            content = "인라인 미디어 한도 초과",
                                            isError = true,
                                            errorCode = "inline_media_budget_exceeded",
                                            errorRetryable = false,
                                        ),
                                        onChoiceSubmit = null,
                                    )
                                    SessionMessageRow(
                                        message = ProjectSessionMessage(
                                            messageId = "b6-notice-omitted",
                                            role = BotChatRole.SYSTEM,
                                            content = b6OmittedNoticeText,
                                            noticeCode = "inline_media_omitted",
                                            noticeLevel = "warning",
                                        ),
                                        onChoiceSubmit = null,
                                    )
                                    ChoiceStrip(
                                        items = listOf("전체", "승인", "알림"),
                                        selected = "전체",
                                        label = { it },
                                        choose = {},
                                    )
                                    AgentFlowSegmentedTabs(
                                        items = listOf("실행 중", "완료"),
                                        selected = "실행 중",
                                        label = { it },
                                        choose = {},
                                    )
                                }
                                "b6_workflow_replay" -> {
                                    WorkflowRunCard(
                                        run = b6LiveRunCardState,
                                        canResolve = true,
                                        isBusy = false,
                                        scope = MobileScope.MOBILE_STANDARD.wire,
                                        estopActive = false,
                                        onApprove = {},
                                        onReject = {},
                                        initialExpanded = true,
                                        onLoadSteps = {
                                            b6RunCardLoadCalls += 1
                                            Result.success(
                                                WorkflowRunStepsDetail(
                                                    workflowRun = b6LiveRunCardState,
                                                    snapshot = b6Run1Snapshot,
                                                    steps = b6Run1Steps.steps,
                                                ),
                                            )
                                        },
                                    )
                                    WorkflowRunReplaySection(
                                        run = b6LegacyRun,
                                        snapshot = null,
                                        steps = b6LegacyRun.steps,
                                    )
                                }
                            }
                        }
                        }
                        }
                    }
                }
            }
        }

        compose.onNodeWithTag("pm-team-summary").assertIsDisplayed()
        compose.onNodeWithText("개별 작업 목록 없이 PM 팀이 멈춰 있습니다.").assertIsDisplayed()
        compose.onNodeWithTag("pm-team-continue-btn").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithTag("pm-team-continue-reason").assertIsDisplayed()
        compose.onNode(hasTestTag("pm-team-unobserved-strip-state") and hasText("확인할 수 없음")).assertIsDisplayed()
        compose.onNodeWithText("팀원 확인할 수 없음").assertIsDisplayed()
        compose.onNode(hasTestTag("pm-team-unknown-strip-state") and hasText("확인할 수 없음")).assertIsDisplayed()
        compose.onAllNodesWithText("future_stop_reason", substring = true).assertCountEquals(0)
        compose.runOnIdle { pmCanContinue = true }
        compose.waitForIdle()
        captureBatch4Pair("batch4-pm-team-zero-tasks")
        compose.onNodeWithTag("pm-team-continue-btn").assertIsEnabled().performClick()
        await {
            device.answered.any { it == "200 /api/sessions/$pmSessionId/resume-recovery" } &&
                sqlite("SELECT COUNT(*) FROM turns WHERE session_id='$pmSessionId';") == "1"
        }

        compose.runOnIdle { batch4Surface = "pm_tasks_continue" }
        compose.waitForIdle()
        captureBatch4Pair("batch4-pm-tasks-continue-reasons")
        compose.onNodeWithTag("pm-results-summary-card").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("pm-results-overall-gate").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("약 4,200 / 1,000,000 tok", substring = true)[0].performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("/Users/alice", substring = true).assertCountEquals(0)
        compose.onNodeWithText("[경로 숨김]", substring = true).performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithTag("pm-work-task-continue-slice-review-stop").assertCountEquals(0)
        compose.onAllNodesWithTag("pm-work-task-continue-slice-wait-stop").assertCountEquals(0)
        compose.onNodeWithTag("work-task-session-continue").performScrollTo().assertIsNotEnabled()
        compose.onNode(hasTestTag("work-task-session-continue-reason") and hasText("먼저 확인 요청에 답해야 이어 할 수 있어요")).performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("pm-work-task-row-slice-copy").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("pm-work-task-detail-sheet-slice-copy").assertIsDisplayed()
        compose.onNode(
            hasTestTag("pm-result-submit-support-slice-copy") and hasText("제출 지원"),
            useUnmergedTree = true,
        ).assertIsDisplayed()
        compose.onNodeWithContentDescription("닫기").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("pm-work-task-row-slice-mcp-unsupported").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNode(
            hasTestTag("pm-result-submit-support-slice-mcp-unsupported") and hasText("결과 제출 불가"),
            useUnmergedTree = true,
        ).assertIsDisplayed()
        compose.onNodeWithContentDescription("닫기").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("pm-work-task-row-slice-review-stop").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("pm-work-task-continue-slice-review-stop").performScrollTo().assertIsNotEnabled()
        compose.onNode(
            hasTestTag("pm-work-task-continue-reason-slice-review-stop") and hasText("먼저 확인 요청에 답해야 이어 할 수 있어요"),
            useUnmergedTree = true,
        ).assertIsDisplayed()
        compose.onNodeWithContentDescription("닫기").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("pm-work-task-row-slice-wait-stop").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("pm-work-task-continue-slice-wait-stop").performScrollTo().assertIsNotEnabled()
        compose.onNode(
            hasTestTag("pm-work-task-continue-reason-slice-wait-stop") and hasText("선행 작업이 끝난 뒤 이어 할 수 있어요"),
            useUnmergedTree = true,
        ).assertIsDisplayed()
        compose.onNodeWithContentDescription("닫기").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("pm-work-task-row-slice-blocked").performScrollTo().assertIsDisplayed()
        compose.onNode(
            hasTestTag("pm-work-task-status-slice-blocked") and hasText("막힘"),
            useUnmergedTree = true,
        ).assertIsDisplayed()
        compose.onNodeWithText("할 일 확인할 수 없음", substring = true, useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithTag("pm-work-task-row-slice-blocked").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("pm-unblock-project_permission").performScrollTo().performClick()
        compose.waitForIdle()
        compose.runOnIdle { backBarTask = waitingStoppedTask }
        compose.waitForIdle()
        compose.onNode(hasTestTag("work-task-session-continue-reason") and hasText("선행 작업이 끝난 뒤 이어 할 수 있어요")).performScrollTo().assertIsDisplayed()

        compose.runOnIdle { batch4Surface = "pm_detail_skill_team" }
        compose.waitForIdle()
        captureBatch4Pair("batch4-pm-detail-skill-team")
        compose.onNodeWithTag("pm-result-evidence-slice-copy").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("pm-result-skill-evidence-slice-copy").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("전달 확인")[0].performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithTag("pm-skill-read-unconfirmed")[0].performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("pdf-guide")[0].performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("pm-task-team-slice-copy").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("pm-task-child-mate-lead").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("감독")[0].performScrollTo().assertIsDisplayed()
        compose.onNode(hasTestTag("pm-task-child-status-mate-visit") and hasText("승인 대기")).performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("pm-skill-selective-unsupported").performScrollTo().assertIsDisplayed()
        compose.onNode(hasTestTag("pm-task-child-status-mate-ended-unconfirmed") and hasText("확인할 수 없음")).performScrollTo().assertIsDisplayed()
        compose.onNode(hasTestTag("subagent_status_sub-ended-1") and hasText("확인할 수 없음")).performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithTag("subagent_stop_btn_sub-ended-1").assertCountEquals(0)
        compose.onAllNodesWithText("시작하는 중", substring = true).assertCountEquals(0)

        compose.runOnIdle { batch4Surface = "swarm_warnings_notice" }
        compose.waitForIdle()
        captureBatch4Pair("batch4-swarm-warnings-notice")
        compose.onNodeWithTag("swarm-batch-warning-worker_permission").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("/Users/alice", substring = true).assertCountEquals(0)
        compose.onNodeWithTag("pm-unblock-permission_limits").performScrollTo().performClick()
        compose.onNodeWithTag("swarm-slice-blocked-dev").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("swarm-plan-approve-batch-4").performScrollTo().assertIsNotEnabled()
        compose.onNodeWithTag("swarm-work-task-action-error").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("session-notice-team_result_missing").performScrollTo().assertIsDisplayed()

        compose.runOnIdle { batch4Surface = "swarm_ssot_retry" }
        compose.waitForIdle()
        captureBatch4Pair("batch4-swarm-ssot-retry")
        compose.onNode(hasTestTag("swarm-slice-status-s-done") and hasText("완료")).performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithTag("swarm-slice-unknown-hint-s-done").assertCountEquals(0)
        compose.onAllNodesWithTag("swarm-slice-retry-s-done").assertCountEquals(0)
        compose.onNode(hasTestTag("swarm-slice-status-s-running") and hasText("진행 중")).performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithTag("swarm-slice-retry-s-running").assertCountEquals(0)
        compose.onAllNodesWithTag("swarm-slice-retry-s-review").assertCountEquals(0)
        compose.onNodeWithTag("swarm-slice-retry-s-no-result").performScrollTo().assertIsEnabled().performClick()
        assertEquals(listOf("task-ssot-no-result"), recordedTaskResumes)
        compose.onNodeWithTag("swarm-slice-unknown-hint-s-unknown").performScrollTo().assertIsDisplayed()
        compose.onNode(hasTestTag("swarm-batch-unknown-count-batch-ssot") and hasText("1건", substring = true)).performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("swarm-slice-retry-s-failed").performScrollTo().assertIsEnabled().performClick()
        assertEquals(listOf("task-ssot-no-result", "task-ssot-failed"), recordedTaskResumes)
        compose.onNodeWithTag("swarm-plan-retry-batch-ssot").performScrollTo().assertIsEnabled().performClick()
        assertEquals(listOf("batch-ssot" to listOf("s-failed")), recordedBulkRetries)

        compose.runOnIdle {
            swarmWorkTasksOverride = PmWorkTasksUiState(
                hostId = device.host.id,
                projectId = projectId,
                parentSessionId = pmSessionId,
                available = true,
                isLoading = true,
                snapshot = null,
            )
        }
        compose.waitForIdle()
        compose.onNodeWithTag("swarm-plan-retry-batch-ssot").performScrollTo().assertIsNotEnabled()
        compose.runOnIdle { swarmWorkTasksOverride = stateAfter503 }
        compose.waitForIdle()
        compose.onNodeWithTag("swarm-work-tasks-load-error").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("swarm-plan-refresh").performScrollTo().assertIsEnabled().performClick()
        assertTrue(recordedWorkTasksRefreshes.get() >= 1)
        compose.onNodeWithTag("swarm-plan-retry-batch-ssot").performScrollTo().assertIsNotEnabled()
        compose.runOnIdle {
            swarmWorkTasksOverride = PmWorkTasksUiState(
                hostId = device.host.id,
                projectId = projectId,
                parentSessionId = pmSessionId,
                available = true,
                snapshot = liveWorkTasks.copy(tasks = ssotTasks),
            )
            swarmCanEdit = false
        }
        compose.waitForIdle()
        compose.onNodeWithTag("swarm-plan-blocked-note").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("swarm-plan-retry-batch-ssot").performScrollTo().assertIsNotEnabled()
        compose.onNodeWithTag("swarm-slice-retry-s-failed").performScrollTo().assertIsNotEnabled()

        compose.runOnIdle {
            swarmCanEdit = true
            swarmArchived = true
        }
        compose.waitForIdle()
        compose.onNodeWithTag("swarm-plan-blocked-note").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("swarm-plan-retry-batch-ssot").performScrollTo().assertIsNotEnabled()
        compose.onNodeWithTag("swarm-slice-retry-s-failed").performScrollTo().assertIsNotEnabled()
        compose.onNodeWithTag("swarm-slice-retry-s-no-result").performScrollTo().assertIsNotEnabled()

        compose.runOnIdle {
            swarmArchived = false
            batch4Surface = "swarm_ssot_review_and_missing"
        }
        compose.waitForIdle()
        compose.onAllNodesWithTag("swarm-plan-retry-batch-review-only").assertCountEquals(0)
        compose.onAllNodesWithTag("swarm-slice-retry-s-unknown-locked").assertCountEquals(0)
        compose.onNode(
            hasTestTag("swarm-slice-unknown-hint-s-unknown-locked") and
                hasText("상태를 확인하지 못해 자동 재시도를 잠갔습니다."),
        ).performScrollTo().assertIsDisplayed()
        compose.onNode(hasTestTag("pm-results-overall-gate") and hasText("전체 완료 아님")).performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("pm-work-task-row-slice-done-no-result").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNode(
            hasTestTag("pm-result-outcome-slice-done-no-result") and hasText("결과 누락"),
            useUnmergedTree = true,
        ).performScrollTo().assertIsDisplayed()
        compose.onNodeWithContentDescription("닫기").performClick()
        compose.waitForIdle()
        compose.onNode(
            hasTestTag("pm-task-child-status-mate-priority-team-stopped") and hasText("확인할 수 없음"),
        ).performScrollTo().assertIsDisplayed()

        compose.runOnIdle { batch4Surface = "unblock_permission_limits" }
        compose.waitForIdle()
        compose.waitUntil(5_000L) {
            compose.onAllNodesWithTag("settings-permission-owner-cap").fetchSemanticsNodes().isNotEmpty()
        }
        captureBatch4Pair("batch4-permission-limits")
        compose.onNodeWithTag("settings-permission-limits-section").assertIsDisplayed()
        compose.onNode(
            hasTestTag("settings-permission-owner-cap") and hasAnyDescendant(hasText("승인 후 수정")),
        ).assertIsDisplayed()
        compose.onNode(
            hasTestTag("settings-permission-unattended-cap") and hasAnyDescendant(hasText("읽기 전용")),
        ).assertIsDisplayed()
        compose.onNodeWithTag("settings-permission-usage-limits").performClick()
        assertEquals(1, recordedUsageOpens.get())

        compose.runOnIdle { batch4Surface = "unblock_project_permission" }
        compose.waitForIdle()
        compose.onNodeWithText("새 세션 기본값").assertIsDisplayed()
        compose.onNodeWithText("실행 권한").assertIsDisplayed()

        compose.runOnIdle { batch4Surface = "batch5_handoff" }
        compose.waitForIdle()
        captureBatch5Pair("batch5-context-handoff")
        compose.onNodeWithTag("session-notice-context_handoff").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("nara-model-handoff-divider").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("model-a (업무용)", substring = true)[0].performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("model-d", substring = true)[0].performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("acct-hidden", substring = true).assertCountEquals(0)
        compose.onNodeWithTag("nara-model-handoff-failed").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("답변이 진행 중이에요. 끝난 뒤에 다시 전환해 주세요.")[0].performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("nara-model-handoff-cancel").performScrollTo().performClick()
        compose.onNodeWithTag("nara-model-handoff-retry").performScrollTo().performClick()
        assertEquals(1, handoffCancelled)
        assertEquals(1, handoffRetried)

        compose.runOnIdle { batch4Surface = "batch5_agents" }
        compose.waitForIdle()
        captureBatch5Pair("batch5-session-agents")
        compose.onNodeWithTag("session-agents-unobservable-note").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("확인할 수 없음", substring = true)[0].performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("작업 기록: 작업 중 1 · 이전 1 · 전체 2", substring = true)[0].performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("session-agents-stale-notice").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("session-agents-pagination-count").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("3+건 표시 중", substring = true)[0].performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("session-agent-unobserved-task-clickable", useUnmergedTree = true).assertIsDisplayed()
        compose.onAllNodesWithText("작업자 권한 필요", substring = true)[0].performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("실행 막힘", substring = true)[0].performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("unknown_future_reason", substring = true).assertCountEquals(0)
        compose.onNodeWithTag("session-agents-tab-past").performScrollTo().performClick()
        assertEquals(listOf(SessionAgentsScope.PAST), selectedAgentScopes)
        compose.onNodeWithTag("session-agent-item-task-clickable").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("nara-agent-detail-view").assertIsDisplayed()
        compose.onNodeWithTag("nara-agent-detail-expand").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("session-agent-item-task-run-disabled").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("session-agent-detail-back").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("session-agent-item-task-unknown-target").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("session-agent-detail-back").performScrollTo().performClick()
        compose.waitForIdle()
        assertEquals(
            listOf<SessionAgentTarget>(SessionAgentTarget.Task(sessionId = parentId, taskId = "slice-copy")),
            openedAgentTargets,
        )
        compose.onNodeWithTag("session-agents-load-more").performScrollTo().performClick()
        assertEquals(1, loadedMoreAgents)

        compose.runOnIdle { batch4Surface = "batch5_overview_agents" }
        compose.waitForIdle()
        captureBatch5Pair("batch5-overview-agents")
        compose.onNodeWithTag("overview-agents-row").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("작업 중 50+ · 이전 3", substring = true)[0].performScrollTo().assertIsDisplayed()
        compose.runOnIdle { batch5OverviewAgentsAvailable = false }
        compose.waitForIdle()
        compose.onAllNodesWithTag("overview-agents-row").assertCountEquals(0)

        assertEquals(
            listOf(WorkTaskUnblockTarget.PROJECT_PERMISSION, WorkTaskUnblockTarget.PERMISSION_LIMITS),
            clickedUnblocks,
        )
        assertFalse(TurnJumpRailDefaults.SHOW_ON_MOBILE)
        compose.onAllNodesWithTag("project-session-pin-toggle").assertCountEquals(0)

        compose.runOnIdle { batch4Surface = "b6_approval_warning" }
        compose.waitForIdle()
        captureBatch6Pair("b6-approval-warning-empty-plan")
        compose.onNodeWithTag("tool-approval-security-warning").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("<b>보안 경고</b> [원격 명령](https://example.invalid) 실행 전 대상 경로를 직접 확인해 주세요.").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("tool-approval-empty-plan-guard-b6-cap-plan-1").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("swarm-plan-empty-guard-batch-b6-mixed-empty").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("swarm-plan-approve-batch-b6-mixed-empty").assertIsNotEnabled()

        compose.runOnIdle { batch4Surface = "b6_model_picker_omitted" }
        compose.waitForIdle()
        captureBatch6Pair("b6-model-picker-omitted")
        compose.onNodeWithTag("model-picker-discovery-notice").assertIsDisplayed()
        compose.onNodeWithText("목록에서 빠진 모델 4개", substring = true).assertIsDisplayed()

        compose.runOnIdle { batch4Surface = "b6_inline_media_progress" }
        compose.waitForIdle()
        captureBatch6Pair("b6-inline-media-progress")
        compose.onNodeWithText("도구 실행 대기 중 · bash").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("session-error-inline-media-budget").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("session-notice-inline_media_omitted").performScrollTo().assertIsDisplayed()
        val tabBounds = compose.onNodeWithText("승인").getUnclippedBoundsInRoot()
        assertTrue("ChoiceStrip tab height < 48dp: $tabBounds", tabBounds.bottom - tabBounds.top >= NaraTouchMetrics.touchTarget)
        val segBounds = compose.onNodeWithText("실행 중").getUnclippedBoundsInRoot()
        assertTrue("SegmentedTab height < 48dp: $segBounds", segBounds.bottom - segBounds.top >= NaraTouchMetrics.touchTarget)

        compose.runOnIdle { batch4Surface = "b6_workflow_replay" }
        compose.waitForIdle()
        assertEquals(1, b6RunCardLoadCalls)
        compose.onNodeWithTag("workflow-run-meta-$b6Run1Id").assertIsDisplayed()
        compose.onNodeWithText("1 / 2 단계", substring = true).assertIsDisplayed()
        captureBatch6Pair("b6-workflow-vn-replay")
        compose.onNodeWithTag("workflow-replay-snapshot-$b6Run1Id").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("v1 당시 구성 기준 (2단계)").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("1. v1-check-step").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("workflow-replay-fallback-wf-legacy-no-snapshot").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("v2-only-step", substring = true).assertCountEquals(0)
        compose.runOnIdle {
            b6LiveRunCardState = b6LiveRunCardState.copy(
                completedSteps = 2,
                status = WorkflowRunStatus.SUCCEEDED,
                updatedAtEpochMs = 99_999L,
            )
        }
        compose.waitForIdle()
        assertEquals(2, b6RunCardLoadCalls)
        compose.onNodeWithText("2 / 2 단계", substring = true).assertIsDisplayed()

        compose.runOnIdle { batch4Surface = "b6_schedules_bot_avatar" }
        compose.waitForIdle()
        captureBatch6Pair("b6-schedules-bot-avatar-touch")
        compose.onNodeWithText("알파 봇").assertIsDisplayed()
        compose.onAllNodesWithText("현재 호스트 상태(상태 미확인)", substring = true)[0].assertIsDisplayed()
        val catBounds = compose.onNodeWithText("운영 자동화").performScrollTo().getUnclippedBoundsInRoot()
        assertTrue("BotCatalog category height < 48dp: $catBounds", catBounds.bottom - catBounds.top >= NaraTouchMetrics.touchTarget)

        compose.runOnIdle { batch4Surface = "b6_room_members_edit" }
        compose.waitForIdle()
        compose.onNodeWithContentDescription("멤버 편집").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("그룹 멤버 편집").assertIsDisplayed()
        compose.onNode(
            hasText("초기 그룹") and SemanticsMatcher.keyIsDefined(SemanticsActions.SetText),
        ).performTextReplacement("수정한 그룹 이름")
        compose.waitForIdle()
        compose.runOnIdle {
            b6RoomUiState = b6RoomUiState.copy(
                room = b6BaseRoom.copy(name = "서버 백그라운드 갱신", turnSeq = 3),
            )
        }
        compose.waitForIdle()
        compose.onNodeWithText("수정한 그룹 이름").assertIsDisplayed()
        compose.onNodeWithText("변경 사항 저장").performClick()
        compose.waitForIdle()
        assertEquals(1, b6RoomSaveAttempts)
        compose.runOnIdle {
            b6RoomUiState = b6RoomUiState.copy(
                isUpdating = false,
                errorMessage = "다른 기기에서 그룹 설정이 변경됐습니다.",
            )
        }
        compose.waitForIdle()
        compose.onNodeWithText("그룹 멤버 편집").assertIsDisplayed()
        compose.onNodeWithTag("room-members-edit-error").assertIsDisplayed()
        compose.onNodeWithText("수정한 그룹 이름").assertIsDisplayed()
        captureBatch6Pair("b6-room-members-edit-preserve")
        compose.onNodeWithText("변경 사항 저장").performClick()
        compose.waitForIdle()
        assertEquals(2, b6RoomSaveAttempts)
        compose.runOnIdle {
            b6RoomUiState = b6RoomUiState.copy(
                isUpdating = false,
                errorMessage = null,
                room = b6BaseRoom.copy(name = "수정한 그룹 이름", turnSeq = 4),
            )
        }
        compose.waitForIdle()
        compose.onAllNodesWithText("그룹 멤버 편집").assertCountEquals(0)
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    @Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
    fun batch5SessionAgentsAndContextHandoffLiveServerAndNarrow320dp() {
        val workDir = File(root, "work-b5-narrow").apply { mkdirs() }.canonicalFile
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"batch5-live","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val normalSessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"agent","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Batch5 Normal"}""",
        ).text("sessionId")
        val pmSessionId = call(
            "POST",
            "/api/orchestration/projects/$projectId/pm",
            "{}",
        ).getValue("session").jsonObject.text("id")

        val standardDevice = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val readonlyDevice = Device(readonlyToken, MobileScope.MOBILE_READONLY.wire)
        val staleReadonly = Device(readonlyToken, MobileScope.MOBILE_STANDARD.wire)

        val snapshot = runBlocking { standardDevice.snapshots.fetchSnapshot().getOrThrow() }
        assertTrue(snapshot.sessionsAgentsAvailable)
        assertTrue(snapshot.sessionsHandoffAvailable)

        val gatedDevice = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val gatedVm = SessionOverviewViewModel(gatedDevice.overview)
        gatedVm.bindSession(
            host = gatedDevice.host,
            sessionId = normalSessionId,
            offline = false,
            revoked = false,
            sessionsAgentsAvailable = false,
        )
        gatedVm.openAgentsSheet()
        gatedVm.refreshSessionAgents()
        gatedVm.loadMoreSessionAgents()
        assertFalse(gatedVm.state.value.agents.available)
        assertFalse(gatedVm.state.value.agentsSheetOpen)
        assertTrue(gatedDevice.answered.none { it.contains("/agents") })

        val threadId = "b5-thread-1"
        val turnId = "b5-turn-1"
        val recentTurnEnd = java.time.Instant.now().toString()
        val recentTurnStart = java.time.Instant.now().minusSeconds(30).toString()
        sqlite(
            "INSERT INTO threads(session_id,id,parent_thread_id,title,created_at) VALUES " +
                "('$normalSessionId','$threadId',NULL,'root','$recentTurnStart');" +
                "INSERT INTO turns(session_id,id,thread_id,status,started_at,completed_at) VALUES " +
                "('$normalSessionId','$turnId','$threadId','completed','$recentTurnStart','$recentTurnEnd');",
        )
        val insertSubagentsSql = buildString {
            for (i in 1..51) {
                val sec = i.toString().padStart(2, '0')
                val ts = "2027-01-02T01:00:$sec.000Z"
                val dataJson = """{"id":"b5-sub-$i","kind":"subagent","childThreadId":"b5-child-$i","description":"팀원 #$i","agentType":"worker","model":"claude-sonnet-4-5","status":"completed"}"""
                append(
                    "INSERT INTO items(session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at) VALUES " +
                        "('$normalSessionId','b5-sub-$i','$threadId','$turnId',${100 + i},'subagent','completed','$dataJson','$ts','$ts');",
                )
            }
        }
        sqlite(insertSubagentsSql)

        val page1 = runBlocking {
            standardDevice.overview.loadSessionAgents(
                host = standardDevice.host,
                sessionId = normalSessionId,
                scope = SessionAgentsScope.PAST,
                limit = 50,
            ).getOrThrow()
        }
        assertEquals("desk-session-agents/1", page1.schema)
        assertNull(page1.taskCounts)
        assertEquals(50, page1.items.size)
        assertTrue(!page1.nextCursor.isNullOrBlank())
        assertEquals("이전 50+", page1.formatSummaryTrailing(50))
        assertEquals("50+", page1.formatScopeCountBadge(SessionAgentsScope.PAST, 50))
        assertTrue(page1.items.all { it.accountLabel == null })

        val page2 = runBlocking {
            standardDevice.overview.loadSessionAgents(
                host = standardDevice.host,
                sessionId = normalSessionId,
                scope = SessionAgentsScope.PAST,
                limit = 50,
                cursor = page1.nextCursor,
            ).getOrThrow()
        }
        assertEquals(1, page2.items.size)
        assertNull(page2.nextCursor)
        assertEquals(page1.revision, page2.revision)
        assertEquals(51, (page1.items + page2.items).map { it.key }.distinct().size)

        val readonlyAgents = runBlocking {
            readonlyDevice.overview.loadSessionAgents(
                host = readonlyDevice.host,
                sessionId = normalSessionId,
                scope = SessionAgentsScope.PAST,
                limit = 50,
            ).getOrThrow()
        }
        assertEquals(50, readonlyAgents.items.size)
        assertTrue(readonlyAgents.items.all { it.accountLabel == null })

        val pmAgents = runBlocking {
            standardDevice.overview.loadSessionAgents(
                host = standardDevice.host,
                sessionId = pmSessionId,
                scope = SessionAgentsScope.ACTIVE,
                limit = 50,
            ).getOrThrow()
        }
        assertEquals(pmSessionId, pmAgents.sessionId)
        assertTrue(pmAgents.taskCounts != null)

        val liveOverviewVm = SessionOverviewViewModel(standardDevice.overview)
        liveOverviewVm.bindSession(
            host = standardDevice.host,
            sessionId = normalSessionId,
            offline = false,
            revoked = false,
            sessionsAgentsAvailable = true,
        )
        await { !liveOverviewVm.state.value.agents.isLoading && liveOverviewVm.state.value.agents.page != null }
        liveOverviewVm.selectAgentsScope(SessionAgentsScope.PAST)
        await {
            !liveOverviewVm.state.value.agents.isLoading &&
                liveOverviewVm.state.value.agents.scope == SessionAgentsScope.PAST &&
                liveOverviewVm.state.value.agents.items.size == 50
        }
        liveOverviewVm.loadMoreSessionAgents()
        await {
            !liveOverviewVm.state.value.agents.isLoadingMore &&
                liveOverviewVm.state.value.agents.items.size == 51
        }

        val revBeforeItem52 = page1.revision
        val wsConnected = AtomicBoolean(false)
        val liveWsAgentEvents = CopyOnWriteArrayList<DeskRealtimeEvent.SessionAgentsUpdated>()
        val wsScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val wsCollectorJob = wsScope.launch {
            standardDevice.realtime.observeSessionEvents().collect { event ->
                if (event is DeskRealtimeEvent.Reconnected) {
                    wsConnected.set(true)
                }
                if (event is DeskRealtimeEvent.SessionAgentsUpdated && event.sessionId == normalSessionId) {
                    liveWsAgentEvents += event
                }
                liveOverviewVm.onRealtimeEvent(event)
            }
        }
        try {
            await { wsConnected.get() }
            call("PATCH", "/api/sessions/$normalSessionId", """{"title":"Batch5 Normal Baseline"}""")
            Thread.sleep(350)
            liveWsAgentEvents.clear()

            val ts52 = java.time.Instant.now().toString()
            val data52 = """{"id":"b5-sub-52","kind":"subagent","childThreadId":"b5-child-52","description":"팀원 #52","agentType":"worker","model":"claude-sonnet-4-5","status":"completed"}"""
            sqlite(
                "INSERT INTO items(session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at) VALUES " +
                    "('$normalSessionId','b5-sub-52','$threadId','$turnId',152,'subagent','completed','$data52','$ts52','$ts52');" +
                    "UPDATE turns SET completed_at='$ts52' WHERE session_id='$normalSessionId' AND id='$turnId';",
            )
            val staleErr = runBlocking {
                standardDevice.overview.loadSessionAgents(
                    host = standardDevice.host,
                    sessionId = normalSessionId,
                    scope = SessionAgentsScope.PAST,
                    limit = 50,
                    cursor = page1.nextCursor,
                )
            }.exceptionOrNull() as SessionAgentsException
            assertEquals(409, staleErr.httpStatus)
            assertTrue(staleErr.isCursorStale)

            val callsBeforeRealWs = standardDevice.answered.count { it.contains("/api/sessions/$normalSessionId/agents") }
            call("PATCH", "/api/sessions/$normalSessionId", """{"title":"Batch5 Normal Realtime"}""")
            await {
                liveWsAgentEvents.any { it.revision != null && it.revision != revBeforeItem52 } &&
                    standardDevice.answered.count { it.contains("/api/sessions/$normalSessionId/agents") } > callsBeforeRealWs &&
                    !liveOverviewVm.state.value.agents.isLoading &&
                    liveOverviewVm.state.value.agents.revision != revBeforeItem52
            }
            val receivedRealWs = liveWsAgentEvents.last { it.revision != null && it.revision != revBeforeItem52 }
            assertEquals("updated", receivedRealWs.action)
            assertEquals(projectId, receivedRealWs.projectId)
            assertEquals(normalSessionId, receivedRealWs.sessionId)
            assertEquals(receivedRealWs.revision, liveOverviewVm.state.value.agents.revision)
            assertEquals(50, liveOverviewVm.state.value.agents.items.size)
            assertTrue(liveOverviewVm.state.value.agents.nextCursor != null)
        } finally {
            wsCollectorJob.cancel()
            wsScope.cancel()
        }
        assertTrue(
            DeskRealtimeEventParser.parseFrame("""{"type":"session_agents","action":"updated","revision":"rev-no-sid"}""")
                .isEmpty(),
        )
        val nullTitlePage = SessionOverviewMapper.decodeSessionAgents(
            """{"schema":"desk-session-agents/1","sessionId":"$normalSessionId","scope":"past","revision":"r-null-title","observation":"observed","counts":{"done":2,"past":2,"total":2},"items":[{"key":"thread:raw-key-1","kind":"teammate","status":"done","title":null,"role":"검수자","provider":"claude"},{"key":"task:raw-key-2","kind":"task","status":"done","title":"","provider":"claude"}]}""",
        )
        assertEquals("검수자", nullTitlePage.items[0].title)
        assertEquals("작업", nullTitlePage.items[1].title)
        assertTrue(nullTitlePage.items.none { it.title.contains("raw-key") })
        assertEquals(
            "시작 01/02 10:00 · 종료 10:04",
            SessionOverviewFormatter.formatAgentTimeRange(
                startedAt = "2027-01-02T10:00:00+09:00",
                endedAt = "2027-01-02T10:04:00+09:00",
                zoneId = java.time.ZoneId.of("Asia/Seoul"),
            ),
        )
        assertFalse(
            shouldSyncPmActiveSession(
                boundParentSessionId = pmSessionId,
                expectedParentSessionId = pmSessionId,
                previewTaskId = "slice-preview",
                pendingAgentPreviewTask = null,
            ),
        )
        assertFalse(
            shouldSyncPmActiveSession(
                boundParentSessionId = pmSessionId,
                expectedParentSessionId = pmSessionId,
                previewTaskId = null,
                pendingAgentPreviewTask = SessionAgentTarget.Task(pmSessionId, "slice-preview"),
            ),
        )
        assertTrue(
            shouldSyncPmActiveSession(
                boundParentSessionId = pmSessionId,
                expectedParentSessionId = pmSessionId,
                previewTaskId = null,
                pendingAgentPreviewTask = null,
            ),
        )
        val previewSyncVm = PmWorkTasksViewModel(standardDevice.pmWorkTasks)
        previewSyncVm.bind(
            host = standardDevice.host,
            parentSessionId = pmSessionId,
            projectId = projectId,
            available = true,
            onPmSession = true,
        )
        await { previewSyncVm.state.value.parentSessionId == pmSessionId }
        previewSyncVm.openTask("slice-preview")
        assertEquals("slice-preview", previewSyncVm.state.value.activeTaskId)
        if (shouldSyncPmActiveSession(pmSessionId, pmSessionId, "slice-preview", null)) {
            previewSyncVm.syncActiveSession(pmSessionId)
        }
        assertEquals("slice-preview", previewSyncVm.state.value.activeTaskId)
        previewSyncVm.clearActiveTask()
        assertNull(previewSyncVm.state.value.activeTaskId)
        assertNull(previewSyncVm.state.value.activeDetail)

        val firstFetchGate = CompletableDeferred<Unit>()
        val firstFetchStarted = CompletableDeferred<Unit>()
        val closeSheetGate = CompletableDeferred<Unit>()
        val closeSheetStarted = CompletableDeferred<Unit>()
        val raceCalls = AtomicInteger(0)
        val raceRepo = object : SessionOverviewRepository {
            override suspend fun loadOverview(
                host: HostProfile,
                sessionId: String,
                previous: SessionOverviewData?,
                includeSchedules: Boolean,
            ): Result<SessionOverviewData> = Result.success(SessionOverviewData(sessionId = sessionId))

            override suspend fun loadSchedules(
                host: HostProfile,
                sessionId: String,
            ): Result<SessionSchedulesSnapshot> = Result.success(SessionSchedulesSnapshot())

            override suspend fun loadArtifactPreview(
                host: HostProfile,
                artifact: SessionArtifactSummary,
            ): Result<SessionArtifactPreview> = Result.failure(UnsupportedOperationException())

            override suspend fun loadArtifactHtmlPreview(
                host: HostProfile,
                artifact: SessionArtifactSummary,
                sessionId: String,
                itemId: String,
            ): Result<com.agentflow.mobile.core.model.ArtifactHtmlPreview> = Result.failure(UnsupportedOperationException())

            override suspend fun confirmScheduleDraft(
                host: HostProfile,
                sessionId: String,
                draft: SessionScheduleDraft,
            ): Result<SessionScheduleMutationResult> = Result.failure(UnsupportedOperationException())

            override suspend fun cancelScheduleDraft(
                host: HostProfile,
                sessionId: String,
                draft: SessionScheduleDraft,
            ): Result<SessionScheduleMutationResult> = Result.failure(UnsupportedOperationException())

            override suspend fun pauseSchedule(
                host: HostProfile,
                sessionId: String,
                schedule: SessionScheduleItem,
            ): Result<SessionScheduleMutationResult> = Result.failure(UnsupportedOperationException())

            override suspend fun resumeSchedule(
                host: HostProfile,
                sessionId: String,
                schedule: SessionScheduleItem,
            ): Result<SessionScheduleMutationResult> = Result.failure(UnsupportedOperationException())

            override suspend fun runScheduleNow(
                host: HostProfile,
                sessionId: String,
                schedule: SessionScheduleItem,
            ): Result<SessionScheduleMutationResult> = Result.failure(UnsupportedOperationException())

            override suspend fun deleteSchedule(
                host: HostProfile,
                sessionId: String,
                schedule: SessionScheduleItem,
            ): Result<SessionScheduleMutationResult> = Result.failure(UnsupportedOperationException())

            override suspend fun loadSessionAgents(
                host: HostProfile,
                sessionId: String,
                scope: SessionAgentsScope,
                limit: Int,
                cursor: String?,
            ): Result<SessionAgentsPage> {
                val n = raceCalls.incrementAndGet()
                return when (n) {
                    1 -> {
                        firstFetchStarted.complete(Unit)
                        firstFetchGate.await()
                        Result.success(
                            SessionAgentsPage(
                                sessionId = sessionId,
                                scope = scope,
                                revision = "rev-stale-slow",
                                observation = SessionAgentsObservation.OBSERVED,
                                counts = SessionAgentCounts(active = 1, total = 1),
                            ),
                        )
                    }
                    2 -> Result.success(
                        SessionAgentsPage(
                            sessionId = sessionId,
                            scope = scope,
                            revision = "rev-ws-new",
                            observation = SessionAgentsObservation.OBSERVED,
                            counts = SessionAgentCounts(active = 2, total = 2),
                        ),
                    )
                    3 -> {
                        closeSheetStarted.complete(Unit)
                        closeSheetGate.await()
                        Result.success(
                            SessionAgentsPage(
                                sessionId = sessionId,
                                scope = scope,
                                revision = "rev-after-close",
                                observation = SessionAgentsObservation.OBSERVED,
                                counts = SessionAgentCounts(active = 50, total = 50),
                                items = listOf(
                                    SessionAgentItem(
                                        key = "late-after-close",
                                        kind = SessionAgentKind.TEAMMATE,
                                        status = SessionAgentStatus.RUNNING,
                                        title = "닫힌 뒤 응답",
                                    ),
                                ),
                            ),
                        )
                    }
                    else -> Result.failure(
                        SessionAgentsException(
                            httpStatus = 503,
                            errorCode = "capability_unavailable",
                            message = "미지원",
                        ),
                    )
                }
            }

            override suspend fun contextHandoff(
                host: HostProfile,
                sessionId: String,
                request: ContextHandoffRequest,
            ): Result<ContextHandoffResult> = Result.failure(UnsupportedOperationException())
        }
        val raceVm = SessionOverviewViewModel(raceRepo)
        raceVm.bindSession(
            host = standardDevice.host,
            sessionId = normalSessionId,
            offline = false,
            revoked = false,
            sessionsAgentsAvailable = true,
        )
        await { firstFetchStarted.isCompleted }
        raceVm.onRealtimeEvent(
            DeskRealtimeEvent.SessionAgentsUpdated(
                action = "updated",
                projectId = projectId,
                sessionId = normalSessionId,
                revision = "rev-ws-new",
                at = "2027-01-02T01:02:00.000Z",
                timestampEpochMs = 1L,
            ),
        )
        firstFetchGate.complete(Unit)
        await { !raceVm.state.value.agents.isLoading && raceVm.state.value.agents.revision == "rev-ws-new" }
        assertEquals("rev-ws-new", raceVm.state.value.agents.revision)

        raceVm.openAgentsSheet()
        await { closeSheetStarted.isCompleted }
        raceVm.closeAgentsSheet()
        closeSheetGate.complete(Unit)
        Thread.sleep(150)
        assertFalse(raceVm.state.value.agentsSheetOpen)
        assertFalse(raceVm.state.value.agents.isLoading)
        assertEquals("rev-ws-new", raceVm.state.value.agents.revision)
        assertTrue(raceVm.state.value.agents.items.isEmpty())

        raceVm.openAgentsSheet()
        await { !raceVm.state.value.agents.available && !raceVm.state.value.agentsSheetOpen }
        val callsAfterUnavailable = raceCalls.get()
        raceVm.refreshSessionAgents()
        raceVm.loadMoreSessionAgents()
        assertEquals(callsAfterUnavailable, raceCalls.get())

        val offlineOverviewVm = SessionOverviewViewModel(standardDevice.overview)
        offlineOverviewVm.bindSession(
            host = standardDevice.host,
            sessionId = normalSessionId,
            offline = false,
            revoked = false,
            sessionsAgentsAvailable = true,
        )
        await { !offlineOverviewVm.state.value.agents.isLoading && offlineOverviewVm.state.value.agents.page != null }
        offlineOverviewVm.selectAgentsScope(SessionAgentsScope.PAST)
        offlineOverviewVm.bindSession(
            host = standardDevice.host,
            sessionId = normalSessionId,
            offline = true,
            revoked = false,
            sessionsAgentsAvailable = true,
        )
        assertTrue(offlineOverviewVm.state.value.isOffline)
        assertTrue(offlineOverviewVm.state.value.agents.available)
        assertEquals(SessionAgentsScope.PAST, offlineOverviewVm.state.value.agents.scope)
        assertNull(offlineOverviewVm.state.value.agents.page)

        val all32Reasons = listOf(
            "superseded",
            "turn",
            "approval",
            "usage_limit",
            "declined",
            "question",
            "result",
            "dependency",
            "slot",
            "host_hold",
            "turn_failed",
            "start_unknown",
            "estop",
            "user",
            "server_restarted",
            "turn_interrupted",
            "no_result",
            "run_needs_you",
            "run_blocked",
            "start_failed",
            "run_failed",
            "cancelled",
            "send",
            "send_check",
            "provider_mcp_unsupported",
            "worker_permission",
            "worker_not_attached",
            "provider_disabled",
            "unknown_provider",
            "unsupported_af_coding_provider",
            "provider_not_selected",
            "withdrawn",
        )
        val hangulRegex = Regex("[가-힣]")
        all32Reasons.forEach { reasonCode ->
            val label = SessionAgentItem(key = "k-$reasonCode", title = "t", reason = reasonCode).reasonLabelKo()
            assertTrue("expected Korean label for $reasonCode, got $label", label != null && hangulRegex.containsMatchIn(label))
            assertTrue("raw code leaked for $reasonCode: $label", label != reasonCode)
        }
        assertEquals("확인 필요", SessionAgentItem(key = "k-unknown", title = "t", reason = "totally_unknown_code").reasonLabelKo())
        assertFalse(SessionAgentTarget.Run("run-1").isNavigable)
        assertTrue(SessionAgentTarget.Session(normalSessionId).isNavigable)
        assertTrue(SessionAgentTarget.Task(pmSessionId, "slice-1").isNavigable)
        assertTrue(SessionAgentTarget.Teammate(normalSessionId, "child-1").isNavigable)
        assertFalse(SessionAgentTarget.Teammate(normalSessionId, null).isNavigable)

        val detailBeforeHandoff = runBlocking { standardDevice.sessions.loadSession(normalSessionId).getOrThrow() }
        val baseProvider = requireNotNull(detailBeforeHandoff.session.provider)
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"$baseProvider","model":"model-b","account":"default"},{"provider":"$baseProvider","model":"model-c","account":"default"},{"provider":"$baseProvider","model":"model-d","account":"default"}]}}""",
        )

        val localReadonlyHandoff = runBlocking {
            readonlyDevice.overview.contextHandoff(
                readonlyDevice.host,
                normalSessionId,
                ContextHandoffRequest(provider = baseProvider, model = "model-b"),
            )
        }.exceptionOrNull() as ContextHandoffException
        assertEquals(403, localReadonlyHandoff.httpStatus)
        assertEquals("readonly_forbidden", localReadonlyHandoff.errorCode)
        assertTrue(readonlyDevice.answered.none { it.contains("/context-handoff") })

        val serverReadonlyHandoff = runBlocking {
            staleReadonly.overview.contextHandoff(
                staleReadonly.host,
                normalSessionId,
                ContextHandoffRequest(provider = baseProvider, model = "model-b"),
            )
        }.exceptionOrNull() as ContextHandoffException
        assertEquals(403, serverReadonlyHandoff.httpStatus)
        assertTrue(serverReadonlyHandoff.errorCode in setOf("readonly_forbidden", "forbidden"))
        assertTrue(staleReadonly.answered.any { it == "403 /api/sessions/$normalSessionId/context-handoff" })

        val syntheticSecret = listOf("sk", "ant", "api03", "TestSecretValue1234567890abcdefghij").joinToString("-")
        val secretHandoffErr = runBlocking {
            standardDevice.overview.contextHandoff(
                standardDevice.host,
                normalSessionId,
                ContextHandoffRequest(provider = baseProvider, model = "model-b", note = "token=$syntheticSecret"),
            )
        }.exceptionOrNull() as ContextHandoffException
        assertEquals(400, secretHandoffErr.httpStatus)
        assertEquals("secret_detected", secretHandoffErr.errorCode)
        assertTrue(secretHandoffErr.message.contains("민감"))

        sqlite("UPDATE sessions SET status='running' WHERE id='$normalSessionId';")
        val turnRunningErr = runBlocking {
            standardDevice.overview.contextHandoff(
                standardDevice.host,
                normalSessionId,
                ContextHandoffRequest(provider = baseProvider, model = "model-b"),
            )
        }.exceptionOrNull() as ContextHandoffException
        assertEquals(409, turnRunningErr.httpStatus)
        assertEquals("turn_running", turnRunningErr.errorCode)
        sqlite("UPDATE sessions SET status='idle' WHERE id='$normalSessionId';")

        val hop1 = runBlocking {
            standardDevice.overview.contextHandoff(
                standardDevice.host,
                normalSessionId,
                ContextHandoffRequest(provider = baseProvider, model = "model-b", note = "첫 인계 메모"),
            ).getOrThrow()
        }
        val hop2 = runBlocking {
            standardDevice.overview.contextHandoff(
                standardDevice.host,
                normalSessionId,
                ContextHandoffRequest(provider = baseProvider, model = "model-c"),
            ).getOrThrow()
        }
        val hop3 = runBlocking {
            standardDevice.overview.contextHandoff(
                standardDevice.host,
                normalSessionId,
                ContextHandoffRequest(provider = baseProvider, model = "model-d"),
            ).getOrThrow()
        }
        assertEquals(1, hop1.contextHandoff.seqIndex)
        assertEquals(2, hop2.contextHandoff.seqIndex)
        assertEquals(3, hop3.contextHandoff.seqIndex)
        assertEquals(4, hop3.contextHandoff.chain.size)
        assertEquals("model-d", hop3.contextHandoff.target.model)
        assertTrue(hop3.contextHandoff.chain.all { it.accountDisplayName == null })

        val reloadedHandoff = runBlocking { standardDevice.sessions.loadSession(normalSessionId).getOrThrow() }
        assertEquals(3, reloadedHandoff.session.contextHandoff?.seqIndex)
        assertTrue(
            reloadedHandoff.messages.any {
                it.noticeCode == SESSION_CONTEXT_HANDOFF_NOTICE_CODE && it.contextHandoff?.seqIndex == 3
            },
        )

        val liveProjectVm = ProjectSessionViewModel(
            repository = standardDevice.sessions,
            hostRepository = standardDevice.hosts,
            sessionExpiry = standardDevice.expiry,
            sessionOverviewRepository = standardDevice.overview,
            activePollIntervalMs = 600_000L,
            idlePollIntervalMs = 600_000L,
        )
        liveProjectVm.openSession(normalSessionId)
        await { liveProjectVm.state.value.session?.sessionId == normalSessionId && !liveProjectVm.state.value.isLoading }

        val handledSecret = liveProjectVm.selectModelOrContextHandoff(
            selection = ChatModelOption(
                provider = baseProvider,
                model = "model-b",
                label = "model-b",
                accountId = "",
            ),
            note = "token=$syntheticSecret",
            sessionsHandoffAvailable = true,
            online = true,
            authExpired = false,
            scope = MobileScope.MOBILE_STANDARD.wire,
        )
        assertTrue(handledSecret)
        await {
            !liveProjectVm.state.value.isContextHandoffInFlight &&
                liveProjectVm.state.value.modelHandoffState?.status == NaraModelHandoffStatus.FAILED
        }
        assertTrue(liveProjectVm.state.value.modelHandoffState?.failureReason?.contains("민감") == true)
        liveProjectVm.cancelModelHandoff()
        assertNull(liveProjectVm.state.value.modelHandoffState)
        assertNull(liveProjectVm.state.value.selectedModel)
        val callsAfterCancel = standardDevice.answered.count { it.contains("/context-handoff") }
        liveProjectVm.retryModelHandoff(
            sessionsHandoffAvailable = true,
            online = true,
            authExpired = false,
            scope = MobileScope.MOBILE_STANDARD.wire,
        )
        assertEquals(callsAfterCancel, standardDevice.answered.count { it.contains("/context-handoff") })

        val handledBlockedRetry = liveProjectVm.selectModelOrContextHandoff(
            selection = ChatModelOption(
                provider = baseProvider,
                model = "model-retry-live",
                label = "model-retry-live",
                accountId = "",
            ),
            sessionsHandoffAvailable = true,
            online = true,
            authExpired = false,
            scope = MobileScope.MOBILE_STANDARD.wire,
        )
        assertTrue(handledBlockedRetry)
        await {
            !liveProjectVm.state.value.isContextHandoffInFlight &&
                liveProjectVm.state.value.modelHandoffState?.status == NaraModelHandoffStatus.FAILED
        }
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"$baseProvider","model":"model-b","account":"default"},{"provider":"$baseProvider","model":"model-c","account":"default"},{"provider":"$baseProvider","model":"model-d","account":"default"},{"provider":"$baseProvider","model":"model-retry-live","account":"default"}]}}""",
        )
        liveProjectVm.retryModelHandoff(
            sessionsHandoffAvailable = true,
            online = true,
            authExpired = false,
            scope = MobileScope.MOBILE_STANDARD.wire,
        )
        await {
            !liveProjectVm.state.value.isContextHandoffInFlight &&
                liveProjectVm.state.value.session?.model == "model-retry-live"
        }
        assertEquals("model-retry-live", liveProjectVm.state.value.session?.model)
        assertEquals(4, liveProjectVm.state.value.session?.contextHandoff?.seqIndex)

        val hostClearSessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"$baseProvider","role":"agent","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Batch5 HostClear"}""",
        ).text("sessionId")
        sqlite("UPDATE sessions SET account_id='acct-legacy-clear', model='model-b' WHERE id='$hostClearSessionId';")
        val hostClearVm = ProjectSessionViewModel(
            repository = standardDevice.sessions,
            hostRepository = standardDevice.hosts,
            sessionExpiry = standardDevice.expiry,
            sessionOverviewRepository = standardDevice.overview,
            activePollIntervalMs = 600_000L,
            idlePollIntervalMs = 600_000L,
        )
        hostClearVm.openSession(hostClearSessionId)
        await { hostClearVm.state.value.session?.accountId == "acct-legacy-clear" }
        val handledHostClear = hostClearVm.selectModelOrContextHandoff(
            selection = ChatModelOption(
                provider = baseProvider,
                model = "model-b",
                label = "model-b",
                accountId = "host:$baseProvider",
            ),
            sessionsHandoffAvailable = true,
            online = true,
            authExpired = false,
            scope = MobileScope.MOBILE_STANDARD.wire,
        )
        assertTrue(handledHostClear)
        await {
            !hostClearVm.state.value.isContextHandoffInFlight &&
                hostClearVm.state.value.modelHandoffState?.status == NaraModelHandoffStatus.FAILED
        }
        assertTrue(
            hostClearVm.state.value.modelHandoffState?.failureReason?.contains("계정 전환") == true,
        )

        call("PATCH", "/api/settings", """{"mobile":{"allowConversationAccountSwitch":true}}""")
        val scopedPair = call(
            "POST",
            "/api/network/mobile-pair",
            """{"scope":"${MobileScope.MOBILE_STANDARD.wire}","allowLoopback":true,"projectIds":["$projectId"]}""",
        )
        val scopedToken = call(
            "POST",
            "/api/auth/pair/exchange",
            """{"code":"${scopedPair.text("code")}","deviceName":"wiring-switch","platform":"android","scope":"${MobileScope.MOBILE_STANDARD.wire}","env":"${scopedPair.text("environmentId")}"}""",
            token = null,
        ).text("sessionToken")
        val scopedDevice = Device(scopedToken, MobileScope.MOBILE_STANDARD.wire)
        val scopedHostClearVm = ProjectSessionViewModel(
            repository = scopedDevice.sessions,
            hostRepository = scopedDevice.hosts,
            sessionExpiry = scopedDevice.expiry,
            sessionOverviewRepository = scopedDevice.overview,
            activePollIntervalMs = 600_000L,
            idlePollIntervalMs = 600_000L,
        )
        scopedHostClearVm.openSession(hostClearSessionId)
        await { scopedHostClearVm.state.value.session?.accountId == "acct-legacy-clear" }
        val handledScopedHostClear = scopedHostClearVm.selectModelOrContextHandoff(
            selection = ChatModelOption(
                provider = baseProvider,
                model = "model-b",
                label = "model-b",
                accountId = "host:$baseProvider",
            ),
            sessionsHandoffAvailable = true,
            online = true,
            authExpired = false,
            scope = MobileScope.MOBILE_STANDARD.wire,
        )
        assertTrue(handledScopedHostClear)
        await {
            !scopedHostClearVm.state.value.isContextHandoffInFlight &&
                scopedHostClearVm.state.value.session?.accountId == null &&
                scopedHostClearVm.state.value.modelHandoffState?.status != NaraModelHandoffStatus.FAILED
        }
        assertNull(scopedHostClearVm.state.value.session?.accountId)

        val inFlightHandoffStarted = CompletableDeferred<Unit>()
        val inFlightHandoffRelease = CompletableDeferred<Unit>()
        val inFlightOverviewRepo = object : SessionOverviewRepository {
            override suspend fun loadOverview(host: HostProfile, sessionId: String, previous: SessionOverviewData?, includeSchedules: Boolean) =
                Result.success(SessionOverviewData(sessionId = sessionId))
            override suspend fun loadSchedules(host: HostProfile, sessionId: String) =
                Result.success(SessionSchedulesSnapshot())
            override suspend fun loadArtifactPreview(host: HostProfile, artifact: SessionArtifactSummary) =
                Result.failure<SessionArtifactPreview>(UnsupportedOperationException())
            override suspend fun loadArtifactHtmlPreview(host: HostProfile, artifact: SessionArtifactSummary, sessionId: String, itemId: String) =
                Result.failure<com.agentflow.mobile.core.model.ArtifactHtmlPreview>(UnsupportedOperationException())
            override suspend fun confirmScheduleDraft(host: HostProfile, sessionId: String, draft: SessionScheduleDraft) =
                Result.failure<SessionScheduleMutationResult>(UnsupportedOperationException())
            override suspend fun cancelScheduleDraft(host: HostProfile, sessionId: String, draft: SessionScheduleDraft) =
                Result.failure<SessionScheduleMutationResult>(UnsupportedOperationException())
            override suspend fun pauseSchedule(host: HostProfile, sessionId: String, schedule: SessionScheduleItem) =
                Result.failure<SessionScheduleMutationResult>(UnsupportedOperationException())
            override suspend fun resumeSchedule(host: HostProfile, sessionId: String, schedule: SessionScheduleItem) =
                Result.failure<SessionScheduleMutationResult>(UnsupportedOperationException())
            override suspend fun runScheduleNow(host: HostProfile, sessionId: String, schedule: SessionScheduleItem) =
                Result.failure<SessionScheduleMutationResult>(UnsupportedOperationException())
            override suspend fun deleteSchedule(host: HostProfile, sessionId: String, schedule: SessionScheduleItem) =
                Result.failure<SessionScheduleMutationResult>(UnsupportedOperationException())
            override suspend fun loadSessionAgents(host: HostProfile, sessionId: String, scope: SessionAgentsScope, limit: Int, cursor: String?) =
                Result.failure<SessionAgentsPage>(UnsupportedOperationException())
            override suspend fun contextHandoff(host: HostProfile, sessionId: String, request: ContextHandoffRequest): Result<ContextHandoffResult> {
                inFlightHandoffStarted.complete(Unit)
                inFlightHandoffRelease.await()
                return Result.failure(ContextHandoffException(409, "turn_running", "진행 중"))
            }
        }
        val inFlightVm = ProjectSessionViewModel(
            repository = standardDevice.sessions,
            hostRepository = standardDevice.hosts,
            sessionExpiry = standardDevice.expiry,
            sessionOverviewRepository = inFlightOverviewRepo,
            activePollIntervalMs = 600_000L,
            idlePollIntervalMs = 600_000L,
        )
        inFlightVm.openSession(normalSessionId)
        await { inFlightVm.state.value.session?.sessionId == normalSessionId && !inFlightVm.state.value.isLoading }
        inFlightVm.selectModelOrContextHandoff(
            selection = ChatModelOption(provider = baseProvider, model = "model-b", label = "model-b", accountId = ""),
            sessionsHandoffAvailable = true,
            online = true,
            authExpired = false,
            scope = MobileScope.MOBILE_STANDARD.wire,
        )
        await { inFlightHandoffStarted.isCompleted && inFlightVm.state.value.isContextHandoffInFlight }
        val msgCallsBeforeBlockedSend = standardDevice.answered.count { it.contains("/messages") }
        inFlightVm.editInput("blocked while handoff in flight")
        inFlightVm.sendMessage()
        inFlightVm.sendFollowup("blocked followup")
        assertFalse(inFlightVm.state.value.isSending)
        assertEquals(msgCallsBeforeBlockedSend, standardDevice.answered.count { it.contains("/messages") })
        inFlightVm.cancelModelHandoff()
        inFlightHandoffRelease.complete(Unit)

        val liveSession = reloadedHandoff.session
        assertFalse(HANDOFF_FORK_SUPPORTED_ON_MOBILE)
        assertTrue(
            SessionContextHandoffPolicy.evaluate(
                sessionsHandoffAvailable = true,
                online = true,
                authExpired = false,
                scope = MobileScope.MOBILE_STANDARD.wire,
                session = liveSession,
            ).let { it.allowed && !it.handoffForkSupported },
        )
        assertEquals(
            "capability_unavailable",
            SessionContextHandoffPolicy.evaluate(
                sessionsHandoffAvailable = false,
                online = true,
                authExpired = false,
                scope = MobileScope.MOBILE_STANDARD.wire,
                session = liveSession,
            ).blockedCode,
        )
        assertEquals(
            "offline",
            SessionContextHandoffPolicy.evaluate(
                sessionsHandoffAvailable = true,
                online = false,
                authExpired = false,
                scope = MobileScope.MOBILE_STANDARD.wire,
                session = liveSession,
            ).blockedCode,
        )
        assertEquals(
            "readonly_forbidden",
            SessionContextHandoffPolicy.evaluate(
                sessionsHandoffAvailable = true,
                online = true,
                authExpired = false,
                scope = MobileScope.MOBILE_READONLY.wire,
                session = liveSession,
            ).blockedCode,
        )
        listOf("queued", "starting", "running", "waiting").forEach { busyStatus ->
            assertEquals(
                "turn_running",
                SessionContextHandoffPolicy.evaluate(
                    sessionsHandoffAvailable = true,
                    online = true,
                    authExpired = false,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    session = liveSession.copy(status = busyStatus),
                ).blockedCode,
            )
        }

        val evidenceDir = (
            System.getenv("AF_BATCH5_EVIDENCE_DIR")
                ?: System.getProperty("af.batch5.evidence.dir")
                ?: System.getenv("AF_EVIDENCE_DIR")
                ?: System.getProperty("af.evidence.dir")
            )
            ?.takeIf { it.isNotBlank() }
            ?.let(::File)
        val batch6NarrowEvidenceDir = (
            System.getenv("AF_BATCH6_EVIDENCE_DIR")
                ?: System.getProperty("af.batch6.evidence.dir")
            )
            ?.takeIf { it.isNotBlank() }
            ?.let(::File)
        val p1NarrowEvidenceDir = (
            System.getenv("AF_P1_EVIDENCE_DIR")
                ?: System.getProperty("af.p1.evidence.dir")
            )
            ?.takeIf { it.isNotBlank() }
            ?.let(::File)
        var narrowFontScale by mutableStateOf(1f)
        var darkThemeMode by mutableStateOf(false)
        var narrowSurface by mutableStateOf("handoff")
        val narrowOpenedTargets = mutableListOf<SessionAgentTarget>()

        fun captureNarrowPairTo(targetDir: File?, baseName: String) {
            val outDir = targetDir ?: return
            outDir.mkdirs()
            listOf(false to "light", true to "dark").forEach { (dark, suffix) ->
                compose.runOnIdle { darkThemeMode = dark }
                compose.waitForIdle()
                val bitmap = compose.runOnIdle {
                    val views = WindowInspector.getGlobalWindowViews().filter { it.width > 0 && it.height > 0 }
                    val rootView = views.first()
                    val rootLoc = IntArray(2)
                    rootView.getLocationOnScreen(rootLoc)
                    Bitmap.createBitmap(rootView.width, rootView.height, Bitmap.Config.ARGB_8888).also { bmp ->
                        val canvas = Canvas(bmp)
                        views.forEach { view ->
                            val loc = IntArray(2)
                            view.getLocationOnScreen(loc)
                            canvas.save()
                            canvas.translate((loc[0] - rootLoc[0]).toFloat(), (loc[1] - rootLoc[1]).toFloat())
                            view.draw(canvas)
                            canvas.restore()
                        }
                    }
                }
                FileOutputStream(File(outDir, "$baseName-320dp-$suffix.png")).use { out ->
                    bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
                }
            }
            compose.runOnIdle { darkThemeMode = false }
            compose.waitForIdle()
        }

        fun captureNarrowPair(baseName: String) = captureNarrowPairTo(evidenceDir, baseName)

        fun captureBatch6NarrowPair(baseName: String) = captureNarrowPairTo(batch6NarrowEvidenceDir, baseName)

        fun captureP1NarrowPair(baseName: String) = captureNarrowPairTo(p1NarrowEvidenceDir, baseName)

        val b6NarrowWarnApproval = SessionToolApproval(
            approvalId = "b6-narrow-warn-1",
            sessionId = normalSessionId,
            turnId = "turn-b6-n-1",
            provider = "claude",
            requestId = "req-b6-n-1",
            toolName = "Bash",
            toolInput = json.parseToJsonElement("""{"command":"rm -rf ./cache"}"""),
            riskLevel = ToolApprovalRiskLevel.HIGH,
            mobileApprovable = true,
            actionHash = "c".repeat(64),
            status = "pending",
            decision = null,
            decisionReason = null,
            decidedBy = null,
            createdAt = "2027-01-02T00:00:00Z",
            expiresAt = "2099-01-01T00:00:00Z",
            decidedAt = null,
            consumedAt = null,
            securityWarning = "<b>보안 경고</b> [원격 명령](https://example.invalid) 실행 전 대상 경로를 직접 확인해 주세요.",
        )
        val b6NarrowEmptyPlanApproval = SessionToolApproval(
            approvalId = "b6-narrow-plan-1",
            sessionId = normalSessionId,
            turnId = "turn-b6-n-2",
            provider = "claude",
            requestId = "req-b6-n-2",
            toolName = "ExitPlanMode",
            toolInput = json.parseToJsonElement("{}"),
            riskLevel = ToolApprovalRiskLevel.MEDIUM,
            mobileApprovable = true,
            actionHash = "d".repeat(64),
            status = "pending",
            decision = null,
            decisionReason = null,
            decidedBy = null,
            createdAt = "2027-01-02T00:00:00Z",
            expiresAt = "2099-01-01T00:00:00Z",
            decidedAt = null,
            consumedAt = null,
        )
        val b6NarrowBots = persistentListOf(
            BotSummary(
                botId = "bot-b6-n1",
                slug = "alpha",
                displayName = "알파 봇",
                role = "assistant",
                cardState = CardState.WORKING,
                characterState = BotCharacterState.WORKING,
                hueSlot = AgentHueSlot.SLOT_1,
                policyEpoch = 1,
                identitySeed = "seed-alpha",
                stateRaw = "running",
            ),
            BotSummary(
                botId = "bot-b6-n2",
                slug = "beta",
                displayName = "베타 봇",
                role = "reviewer",
                cardState = CardState.IDLE,
                characterState = BotCharacterState.IDLE,
                hueSlot = AgentHueSlot.SLOT_2,
                policyEpoch = 1,
                identitySeed = "seed-beta",
                stateRaw = "idle",
            ),
        )
        val b6NarrowCatalogState = BotCatalogUiState(
            selectedCategoryId = "all",
            categories = persistentListOf(
                BotTemplateCategory("all", "전체"),
                BotTemplateCategory("ops", "운영 자동화"),
            ),
            templates = persistentListOf(
                BotTemplateSummary(
                    templateId = "tpl-b6-n1",
                    packId = "pack-b6",
                    packVersion = 1,
                    galleryCategory = "ops",
                    titleKo = "릴리스 점검 봇",
                    summaryKo = "배포 전 체크리스트를 점검하고 요약합니다.",
                    source = "builtin",
                ),
            ),
        )
        val b6NarrowRoom = RoomSummary(
            roomId = "room-b6-n-1",
            name = "수정한 그룹 이름",
            mode = "round_robin",
            memberCount = 2,
            turnSeq = 2,
            maxHops = 6,
            chainStatus = "idle",
            members = listOf("bot-b6-n1", "bot-b6-n2"),
        )
        val b6NarrowDiscovery = ProviderDiscoveryInfo(
            status = "live",
            omittedModelCount = 4,
            omittedModelReasons = persistentListOf(
                OmittedModelReasonSummary("duplicate_id", 1, persistentListOf("gemini-4-neon")),
                OmittedModelReasonSummary("unsupported_model", 1, persistentListOf("default")),
                OmittedModelReasonSummary("invalid_id", 2),
            ),
        )
        val b6NarrowDirectory = ProviderDirectory(
            persistentListOf(
                ProviderEntry(ProviderId("agy"), "AGY", usesLogin = false, discovery = b6NarrowDiscovery),
            ),
        )
        val b6NarrowOptions = listOf(
            ChatModelOption(accountId = "host:agy", provider = "agy", model = "gemini-4-neon", label = "Gemini 4 Neon", providerLabel = "AGY"),
            ChatModelOption(accountId = "host:agy", provider = "agy", model = "gemini-4-helium", label = "Gemini 4 Helium", providerLabel = "AGY"),
        )
        val b6NarrowProgressCard = buildRoomProgressWorkingCard(
            progress = RoomProgressState(
                roomId = "room-b6-narrow",
                botId = "bot-b6",
                displayName = "리플레이 봇",
                phase = "waiting_tool",
                label = "도구 실행 대기 중 · bash",
            ),
            nowMs = 10_000L,
            startedAtMs = 5_000L,
        )
        val b6NarrowReplayRun = WorkflowRunSummary(
            workflowRunId = "wf-b6-narrow-1",
            botId = "bot-b6",
            workflowId = "wf-b6-replay",
            name = "리플레이 검증 워크플로",
            status = WorkflowRunStatus.RUNNING,
            stepCount = 4,
            completedSteps = 1,
            currentStepIndex = 1,
            runNumber = 3,
            definitionVersion = 1,
            behaviorSha256 = "abcdef1234567890",
            snapshot = WorkflowRunSnapshot(
                version = 1,
                definitionSha256 = "defsha123456",
                behaviorSha256 = "abcdef1234567890",
                nodes = persistentListOf(
                    WorkflowRunSnapshotNode(nodeId = "n1", stepIndex = 0, stepName = "v1-read-step", kind = "file", displayState = WorkflowStepDisplayState.SUCCEEDED),
                    WorkflowRunSnapshotNode(nodeId = "n2", stepIndex = 1, stepName = "v1-approval-step", kind = "ask_owner", displayState = WorkflowStepDisplayState.AWAITING_APPROVAL),
                    WorkflowRunSnapshotNode(nodeId = "n3", stepIndex = 2, stepName = "v1-branch-step", kind = "decide_rule", displayState = WorkflowStepDisplayState.SKIPPED),
                    WorkflowRunSnapshotNode(nodeId = "n4", stepIndex = 3, stepName = "v1-final-step", kind = "send", displayState = WorkflowStepDisplayState.NOT_RUN),
                ),
            ),
        )

        val liveNotice = reloadedHandoff.messages.last {
            it.noticeCode == SESSION_CONTEXT_HANDOFF_NOTICE_CODE && it.contextHandoff != null
        }
        val narrowAgentsPage = page1.copy(
            scope = SessionAgentsScope.PAST,
            counts = SessionAgentCounts(
                done = 49,
                failed = 1,
                cancelled = 1,
                active = 0,
                past = 51,
                total = 51,
            ),
            items = listOf(
                SessionAgentItem(
                    key = "narrow-task-done",
                    kind = SessionAgentKind.TASK,
                    status = SessionAgentStatus.DONE,
                    title = "문서 요약 작업",
                    provider = baseProvider,
                    model = "model-d",
                    attempt = 2,
                    startedAt = "2027-01-02T01:00:00.000Z",
                    endedAt = "2027-01-02T01:04:00.000Z",
                    target = SessionAgentTarget.Task(pmSessionId, "slice-narrow"),
                ),
                SessionAgentItem(
                    key = "narrow-child-teammate",
                    parentKey = "narrow-task-done",
                    kind = SessionAgentKind.TEAMMATE,
                    status = SessionAgentStatus.CANCELLED,
                    title = "초안 검수 팀원",
                    role = "reviewer",
                    provider = baseProvider,
                    model = "claude-sonnet-4-5",
                    reason = "superseded",
                    startedAt = "2027-01-02T01:01:00.000Z",
                    endedAt = "2027-01-02T01:02:30.000Z",
                    target = SessionAgentTarget.Teammate(normalSessionId, "b5-child-1"),
                ),
                SessionAgentItem(
                    key = "narrow-run-disabled",
                    kind = SessionAgentKind.TASK,
                    status = SessionAgentStatus.FAILED,
                    title = "실행기 미지원 항목",
                    provider = baseProvider,
                    reason = "unsupported_af_coding_provider",
                    startedAt = "2027-01-02T00:55:00.000Z",
                    endedAt = "2027-01-02T00:56:00.000Z",
                    target = SessionAgentTarget.Run("run-disabled-320"),
                ),
            ),
        )
        var showOfflineAgentsSheet by mutableStateOf(false)
        compose.setContent {
            val baseDensity = LocalDensity.current
            AgentFlowTheme(darkTheme = darkThemeMode) {
                CompositionLocalProvider(
                    LocalCursorBlinkEnabled provides false,
                    LocalDensity provides Density(baseDensity.density, baseDensity.fontScale * narrowFontScale),
                ) {
                    Surface(
                        modifier = Modifier.fillMaxSize().testTag("p1-narrow-root"),
                        color = AgentFlowTokens.colors.bg,
                    ) {
                        if (narrowSurface == "overview") {
                            HostResourcesSheetBody(
                                state = HostResourcesUiState(sheetOpen = true),
                                currentProjectId = projectId,
                                overview = SessionOverviewBindings(
                                    sessionStatusLabel = "대기 중",
                                    data = SessionOverviewData(sessionId = normalSessionId),
                                    sessionAgentsAvailable = true,
                                    sessionAgentsPage = page1,
                                    sessionAgentsLoadedCount = 50,
                                    onOpenAgents = {},
                                ),
                            )
                        } else if (narrowSurface == "b6_narrow_schedules_bot") {
                            BotCatalogScreen(
                                state = b6NarrowCatalogState,
                                installedBots = b6NarrowBots,
                                scope = MobileScope.MOBILE_STANDARD.wire,
                                estopActive = false,
                                hostMode = HostMode.UNKNOWN,
                                onSelectCategory = {},
                                onRetry = {},
                                onOpenBot = {},
                                onBack = {},
                            )
                        } else if (narrowSurface == "b6_narrow_room_edit") {
                            RoomMembersEditSheet(
                                room = b6NarrowRoom,
                                installedBots = b6NarrowBots,
                                isSaving = false,
                                errorMessage = "다른 기기에서 그룹 설정이 변경됐습니다.",
                                onDismiss = {},
                                onSave = { _, _, _ -> },
                            )
                        } else {
                            Column(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .verticalScroll(rememberScrollState())
                                    .padding(AgentFlowSpacing.s3u),
                                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                            ) {
                                when (narrowSurface) {
                                    "handoff" -> {
                                        SessionMessageRow(
                                            message = liveNotice,
                                            onChoiceSubmit = null,
                                        )
                                        NaraModelHandoffDivider(
                                            state = NaraModelHandoffState(
                                                hops = listOf(
                                                    NaraModelHandoffHop(baseProvider, baseProvider, "model-c"),
                                                    NaraModelHandoffHop(baseProvider, baseProvider, "model-d"),
                                                ),
                                                status = NaraModelHandoffStatus.FAILED,
                                                failureReason = "인계 메모에 민감한 정보가 들어 있어 저장할 수 없어요.",
                                            ),
                                            onCancelChange = liveProjectVm::cancelModelHandoff,
                                            onRetry = {
                                                liveProjectVm.retryModelHandoff(
                                                    sessionsHandoffAvailable = true,
                                                    online = true,
                                                    authExpired = false,
                                                    scope = MobileScope.MOBILE_STANDARD.wire,
                                                )
                                            },
                                        )
                                    }
                                    "b6_narrow_approval" -> {
                                        SessionToolApprovalsSection(
                                            state = SessionParityUiState(
                                                toolApprovals = persistentListOf(b6NarrowWarnApproval, b6NarrowEmptyPlanApproval),
                                            ),
                                            scope = MobileScope.MOBILE_STANDARD.wire,
                                            nowMs = System.currentTimeMillis(),
                                            onRefresh = {},
                                            onDecide = { _, _ -> },
                                        )
                                    }
                                    "b6_narrow_picker" -> {
                                        CompositionLocalProvider(
                                            LocalProviderDirectory provides b6NarrowDirectory,
                                            LocalProviderDiscovery provides mapOf("agy" to b6NarrowDiscovery),
                                        ) {
                                            ChatModelPickerContent(
                                                result = Result.success(b6NarrowOptions),
                                                selected = b6NarrowOptions.first(),
                                                currentModel = "gemini-4-neon",
                                                permission = null,
                                                refresh = null,
                                                retryEnabled = true,
                                                snackbar = remember { SnackbarHostState() },
                                                onRetry = {},
                                                onSelectModel = {},
                                                onSelectEffort = {},
                                                onBack = {},
                                                currentProvider = "agy",
                                                modifier = Modifier.height(AgentFlowComponentSize.composerPanel * 2),
                                            )
                                        }
                                    }
                                    "b6_narrow_media" -> {
                                        WorkingCard(model = b6NarrowProgressCard)
                                        SessionMessageRow(
                                            message = ProjectSessionMessage(
                                                messageId = "b6-n-err",
                                                role = BotChatRole.SYSTEM,
                                                content = "인라인 미디어 한도 초과",
                                                isError = true,
                                                errorCode = "inline_media_budget_exceeded",
                                                errorRetryable = false,
                                            ),
                                            onChoiceSubmit = null,
                                        )
                                        SessionMessageRow(
                                            message = ProjectSessionMessage(
                                                messageId = "b6-n-notice",
                                                role = BotChatRole.SYSTEM,
                                                content = "첨부 이미지 2건이 인라인 용량 한도를 넘어 요청에서 제외됐어요. 필요한 화면은 파일 경로로 다시 확인해 주세요.",
                                                noticeCode = "inline_media_omitted",
                                                noticeLevel = "warning",
                                            ),
                                            onChoiceSubmit = null,
                                        )
                                    }
                                    "b6_narrow_replay" -> {
                                        WorkflowRunReplaySection(
                                            run = b6NarrowReplayRun,
                                            snapshot = b6NarrowReplayRun.snapshot,
                                            steps = emptyList(),
                                        )
                                    }
                                    "p1_narrow_closed_slots" -> {
                                        val p1NarrowApproval = b6NarrowWarnApproval.copy(
                                            approvalId = "p1-narrow-approval-1",
                                            toolInput = json.parseToJsonElement("""{"command":"git push\u202E --force origin main"}"""),
                                            securityWarning = "원격 저장소 강제 덮어쓰기 명령이 포함돼 있어요.",
                                        )
                                        FailoverToastBanner(
                                            event = DeskRealtimeEvent.ProviderFailover(
                                                scope = "session",
                                                reason = "quota",
                                                fromProvider = "claude",
                                                fromAccountLabel = "아주 긴 기본 계정 이름",
                                                toProvider = "claude",
                                                toAccountLabel = "아주 긴 대체 계정 이름",
                                                resetsAt = null,
                                                targetId = normalSessionId,
                                                projectId = null,
                                                title = "계정을 자동으로 바꿨어요",
                                                body = "기본 계정 한도 도달로 대체 계정으로 전환했어요.",
                                                timestampEpochMs = System.currentTimeMillis(),
                                            ),
                                            providers = b6NarrowDirectory,
                                            onOpenSettings = {},
                                            onDismiss = {},
                                        )
                                        SessionToolApprovalsSection(
                                            state = SessionParityUiState(
                                                sessionId = normalSessionId,
                                                toolApprovals = persistentListOf(p1NarrowApproval),
                                            ),
                                            scope = MobileScope.MOBILE_STANDARD.wire,
                                            nowMs = System.currentTimeMillis(),
                                            onRefresh = {},
                                            onDecide = { _, _ -> },
                                        )
                                        NaraPmTaskRow(
                                            model = NaraPmTaskRowModel(
                                                taskId = "p1-narrow-task-1",
                                                title = "아주 긴 PM 작업 제목이 320dp 글자 확대에서도 겹치지 않는지 확인",
                                                statusLabel = "확인 대기",
                                                statusTone = StatusTone.NEEDS,
                                                summary = "세부 제어는 상세 시트에서만 열고 행에는 상태 1개만 표시",
                                            ),
                                            onOpenDetail = {},
                                        )
                                        NaraThreadScheduleRow(
                                            model = NaraThreadScheduleRowModel(
                                                scheduleId = "p1-narrow-sched-1",
                                                name = "매일 아침 9시 릴리스 점검 자동화",
                                                statusSummary = "매일 09:00 · 다음 내일 09:00",
                                                enabled = true,
                                                autonomyLabel = "매번 확인",
                                                canEdit = true,
                                                canRunNow = true,
                                                canToggle = true,
                                            ),
                                            onEdit = {},
                                            onRunNow = {},
                                            onToggleEnabled = {},
                                        )
                                    }
                                    else -> {
                                        if (showOfflineAgentsSheet) {
                                            SessionAgentsSheetBody(
                                                scope = SessionAgentsScope.PAST,
                                                page = page1.copy(scope = SessionAgentsScope.ACTIVE),
                                                items = emptyList(),
                                                isLoading = false,
                                                isLoadingMore = false,
                                                errorMessage = null,
                                                staleReloadNotice = null,
                                                onSelectScope = {},
                                                onLoadMore = {},
                                                onRetry = {},
                                                onOpenTarget = null,
                                                isOffline = true,
                                            )
                                        } else {
                                            SessionAgentsSheetBody(
                                                scope = SessionAgentsScope.PAST,
                                                page = narrowAgentsPage,
                                                items = narrowAgentsPage.items + page1.items.drop(3),
                                                isLoading = false,
                                                isLoadingMore = false,
                                                errorMessage = null,
                                                staleReloadNotice = "목록이 바뀌어 처음부터 다시 불러왔어요.",
                                                onSelectScope = {},
                                                onLoadMore = {},
                                                onRetry = {},
                                                onOpenTarget = { narrowOpenedTargets += it },
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        compose.waitForIdle()
        captureNarrowPair("batch5-context-handoff")
        compose.onNodeWithTag("session-notice-context_handoff").assertIsDisplayed()
        compose.onNodeWithTag("nara-model-handoff-divider").assertIsDisplayed()
        compose.onNodeWithTag("nara-model-handoff-failed").assertIsDisplayed()

        val uiSecretHandled = liveProjectVm.selectModelOrContextHandoff(
            selection = ChatModelOption(provider = baseProvider, model = "model-b", label = "model-b", accountId = ""),
            note = "token=$syntheticSecret",
            sessionsHandoffAvailable = true,
            online = true,
            authExpired = false,
            scope = MobileScope.MOBILE_STANDARD.wire,
        )
        assertTrue(uiSecretHandled)
        await {
            !liveProjectVm.state.value.isContextHandoffInFlight &&
                liveProjectVm.state.value.modelHandoffState?.status == NaraModelHandoffStatus.FAILED
        }
        compose.onNodeWithTag("nara-model-handoff-cancel").performClick()
        compose.waitForIdle()
        assertNull(liveProjectVm.state.value.modelHandoffState)

        val uiRetryHandled = liveProjectVm.selectModelOrContextHandoff(
            selection = ChatModelOption(provider = baseProvider, model = "model-retry-ui", label = "model-retry-ui", accountId = ""),
            sessionsHandoffAvailable = true,
            online = true,
            authExpired = false,
            scope = MobileScope.MOBILE_STANDARD.wire,
        )
        assertTrue(uiRetryHandled)
        await {
            !liveProjectVm.state.value.isContextHandoffInFlight &&
                liveProjectVm.state.value.modelHandoffState?.status == NaraModelHandoffStatus.FAILED
        }
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"$baseProvider","model":"model-b","account":"default"},{"provider":"$baseProvider","model":"model-c","account":"default"},{"provider":"$baseProvider","model":"model-d","account":"default"},{"provider":"$baseProvider","model":"model-retry-live","account":"default"},{"provider":"$baseProvider","model":"model-retry-ui","account":"default"}]}}""",
        )
        compose.onNodeWithTag("nara-model-handoff-retry").performClick()
        await {
            !liveProjectVm.state.value.isContextHandoffInFlight &&
                liveProjectVm.state.value.session?.model == "model-retry-ui"
        }
        assertEquals("model-retry-ui", liveProjectVm.state.value.session?.model)

        compose.runOnIdle { narrowSurface = "agents" }
        compose.waitForIdle()
        captureNarrowPair("batch5-session-agents")
        compose.onNodeWithTag("session-agent-parent-narrow-child-teammate", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithTag("session-agent-time-narrow-task-done", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithTag("session-agent-item-narrow-task-done").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("nara-agent-detail-view").assertIsDisplayed()
        compose.onNodeWithTag("nara-agent-detail-expand").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("session-agent-item-narrow-run-disabled").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("session-agent-detail-back").performScrollTo().performClick()
        compose.waitForIdle()
        assertEquals(
            listOf<SessionAgentTarget>(SessionAgentTarget.Task(pmSessionId, "slice-narrow")),
            narrowOpenedTargets,
        )

        compose.runOnIdle { showOfflineAgentsSheet = true }
        compose.waitForIdle()
        compose.onNodeWithTag("session-agents-unqueried-note").assertIsDisplayed()
        assertTrue(compose.onAllNodesWithText("작업 중인 에이전트가 없어요.").fetchSemanticsNodes().isEmpty())
        assertTrue(compose.onAllNodesWithText("이전 실행 기록이 없어요.").fetchSemanticsNodes().isEmpty())
        compose.runOnIdle { showOfflineAgentsSheet = false }
        compose.waitForIdle()

        compose.runOnIdle { narrowSurface = "overview" }
        compose.waitForIdle()
        captureNarrowPair("batch5-overview-agents")
        compose.onNodeWithTag("overview-agents-row").assertIsDisplayed()
        compose.onAllNodesWithText("이전 50+", substring = true)[0].assertIsDisplayed()

        compose.runOnIdle { narrowSurface = "b6_narrow_approval" }
        compose.waitForIdle()
        captureBatch6NarrowPair("b6-approval-warning-empty-plan")
        compose.onNodeWithTag("tool-approval-security-warning").assertIsDisplayed()
        compose.onNodeWithTag("tool-approval-empty-plan-guard-b6-narrow-plan-1").performScrollTo().assertIsDisplayed()

        compose.runOnIdle { narrowSurface = "b6_narrow_picker" }
        compose.waitForIdle()
        captureBatch6NarrowPair("b6-model-picker-omitted")
        compose.onNodeWithTag("model-picker-discovery-notice").assertIsDisplayed()

        compose.runOnIdle { narrowSurface = "b6_narrow_media" }
        compose.waitForIdle()
        captureBatch6NarrowPair("b6-inline-media-progress")
        compose.onNodeWithTag("session-error-inline-media-budget").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("session-notice-inline_media_omitted").performScrollTo().assertIsDisplayed()

        compose.runOnIdle { narrowSurface = "b6_narrow_replay" }
        compose.waitForIdle()
        captureBatch6NarrowPair("b6-workflow-vn-replay")
        compose.onNodeWithTag("workflow-replay-snapshot-wf-b6-narrow-1").assertIsDisplayed()
        compose.onNodeWithText("승인 대기").assertIsDisplayed()
        compose.onNodeWithText("건너뜀").assertIsDisplayed()
        compose.onNodeWithText("미실행").assertIsDisplayed()

        compose.runOnIdle { narrowSurface = "b6_narrow_schedules_bot" }
        compose.waitForIdle()
        captureBatch6NarrowPair("b6-schedules-bot-avatar-touch")
        compose.onNodeWithText("알파 봇").assertIsDisplayed()
        compose.onAllNodesWithText("현재 호스트 상태(상태 미확인)", substring = true)[0].assertIsDisplayed()

        compose.runOnIdle { narrowSurface = "b6_narrow_room_edit" }
        compose.waitForIdle()
        captureBatch6NarrowPair("b6-room-members-edit-preserve")
        compose.onNodeWithText("그룹 멤버 편집").assertIsDisplayed()
        compose.onNodeWithTag("room-members-edit-error").assertIsDisplayed()

        compose.runOnIdle {
            narrowFontScale = 1.3f
            narrowSurface = "p1_narrow_closed_slots"
        }
        compose.waitForIdle()
        compose.onAllNodesWithTag("tool-approval-security-warning").assertCountEquals(1)
        compose.onNodeWithTag("nara-approval-warning-cause-security").assertIsDisplayed()
        compose.onNodeWithTag("nara-approval-warning-cause-hidden_chars").assertIsDisplayed()
        compose.onNodeWithTag("pm-work-task-row-p1-narrow-task-1").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("schedule-item-p1-narrow-sched-1").performScrollTo().assertIsDisplayed()
        val narrowRootBounds = compose.onNodeWithTag("p1-narrow-root").getUnclippedBoundsInRoot()
        val narrowToastBounds = compose.onNodeWithTag("account-limit-notice-banner").getUnclippedBoundsInRoot()
        val narrowApproveBounds = compose.onNodeWithTag("tool-approval-approve-p1-narrow-approval-1").getUnclippedBoundsInRoot()
        assertTrue(narrowToastBounds.bottom <= narrowApproveBounds.top)
        assertTrue(narrowApproveBounds.right <= narrowRootBounds.right)
        captureP1NarrowPair("p1-closed-slots-fontscale13")
        compose.runOnIdle { narrowFontScale = 1f }
        compose.waitForIdle()
    }
}

private object NoCalendar : DeviceCalendarBusyProvider {
    override fun hasCalendarPermission() = false
    override fun listCalendars(): List<DeviceCalendarOption> = emptyList()
    override fun readBusyIntervals(
        calendarIds: Set<Long>,
        windowStartIso: String,
        windowEndIso: String,
        previouslyGranted: Boolean,
    ): CalendarBusyReadResult = CalendarBusyReadResult.Unavailable(DevicePermissionStatus.DENIED)
}

private object NoContacts : DeviceSelectedContactReader {
    override fun readSelectedContact(contactUri: Uri?, allowedFields: List<PersonalContactField>): SelectedContactReadResult =
        SelectedContactReadResult.Unavailable(DevicePermissionStatus.DENIED)
}
