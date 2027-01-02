package com.agentflow.mobile.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.snapshots.SnapshotStateMap
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.agentflow.mobile.R
import com.agentflow.mobile.core.agui.AgUiRole
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.AuthoritySummaryCard
import com.agentflow.mobile.core.designsystem.components.sheetScrollBarrier
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.backHeaderMinHeight
import com.agentflow.mobile.core.designsystem.components.BandedFrame
import com.agentflow.mobile.core.designsystem.components.BotProseCard
import com.agentflow.mobile.core.designsystem.components.BotToolActivityStrip
import com.agentflow.mobile.core.designsystem.components.ButtonPhase
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.CollapsibleDiagnosticsCard
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsSwitch
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.nara.NaraAskCard
import com.agentflow.mobile.core.designsystem.components.nara.NaraConfirmDanger
import com.agentflow.mobile.core.designsystem.components.nara.NaraConfirmDangerModel
import com.agentflow.mobile.core.designsystem.components.nara.NaraOverlay
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraStraightDivider
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.LocalTurnJumpBookmarkStore
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerActionSurface
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerMenuGroup
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerMenuItem
import com.agentflow.mobile.core.designsystem.components.nara.NaraMessageActionCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraMessageToastHost
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSelectionQuoteScope
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.NaraTranscriptEntry
import com.agentflow.mobile.core.designsystem.components.nara.NaraTurnJumpRail
import com.agentflow.mobile.core.designsystem.components.nara.SentMessageCopyButton
import com.agentflow.mobile.core.designsystem.components.nara.copyTextHonestly
import com.agentflow.mobile.core.designsystem.components.nara.extractBotTurnJumpItems
import com.agentflow.mobile.core.designsystem.components.nara.formatTranscriptJson
import com.agentflow.mobile.core.designsystem.components.nara.formatTranscriptMarkdown
import com.agentflow.mobile.core.designsystem.components.nara.isValidTurnJumpScopeKey
import com.agentflow.mobile.core.designsystem.components.nara.rememberNaraSelectionController
import com.agentflow.mobile.core.designsystem.components.nara.showNaraMessageToast
import com.agentflow.mobile.core.designsystem.components.nara.turnJumpScopeForBot
import com.agentflow.mobile.core.model.appendQuotedReply
import kotlinx.coroutines.launch
import com.agentflow.mobile.core.designsystem.components.GenUiFormFields
import com.agentflow.mobile.core.designsystem.components.GenUiFrame
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PhasedActionButton
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.WORKING_LATE_THRESHOLD_MS
import com.agentflow.mobile.core.designsystem.components.WorkingBotSubject
import com.agentflow.mobile.core.designsystem.components.WorkingCard
import com.agentflow.mobile.core.designsystem.components.WorkingCardModel
import com.agentflow.mobile.core.designsystem.components.WorkingCopy
import com.agentflow.mobile.core.designsystem.components.WorkingDetails
import com.agentflow.mobile.core.designsystem.components.WorkingNote
import com.agentflow.mobile.core.designsystem.components.WorkingNoteKind
import com.agentflow.mobile.core.designsystem.components.WorkingStage
import com.agentflow.mobile.core.designsystem.components.WorkingStatus
import com.agentflow.mobile.core.designsystem.components.WorkingStep
import com.agentflow.mobile.core.designsystem.components.WorkingStepKind
import com.agentflow.mobile.core.designsystem.components.WorkingStepState
import com.agentflow.mobile.core.designsystem.components.rememberGenUiFormValues
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowConversationMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotAutomationSummary
import com.agentflow.mobile.core.model.BotBrowserActivityState
import com.agentflow.mobile.core.model.BotBrowserCapabilityState
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotControlPolicy
import com.agentflow.mobile.core.model.BotIntegrationSummary
import com.agentflow.mobile.core.model.RoutineWriteSpec
import com.agentflow.mobile.core.model.SchedulePreviewRequest
import com.agentflow.mobile.core.model.SchedulePreviewState
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiFormPlacement
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiLayout
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.McpInstallSummary
import com.agentflow.mobile.core.model.McpPreviewServer
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.QaActionPolicy
import com.agentflow.mobile.core.model.QaOverallStatus
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaRequest
import com.agentflow.mobile.core.model.QaRequestState
import com.agentflow.mobile.core.model.ResumableSession
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.TextFidelity
import com.agentflow.mobile.core.model.ThreadBot
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.BotStopPhase
import com.agentflow.mobile.domain.mvi.BotStopTarget
import com.agentflow.mobile.domain.mvi.FormSubmitState
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.mvi.McpFailureSource
import com.agentflow.mobile.domain.mvi.formatUserFacingUnreachableBody
import com.agentflow.mobile.domain.usecase.GenUiHold
import com.agentflow.mobile.ui.components.AgentFlowTopBar
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.ui.components.ChatScreenList
import com.agentflow.mobile.ui.components.ConversationConnection
import com.agentflow.mobile.ui.components.ConversationConnectionLine
import com.agentflow.mobile.ui.components.ConversationDisconnectedNote
import com.agentflow.mobile.ui.components.ConversationLoadingSkeleton
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.ui.components.ServerRunPermission
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.conversationConnection
import com.agentflow.mobile.ui.components.hidesScrollToEnd
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first

@Stable
sealed interface BotThreadTimelineRow {
    val id: String
    val contentType: String

    @Immutable
    data class Chat(val message: BotChatMessage) : BotThreadTimelineRow {
        override val id: String = "chat-${message.messageId}"
        override val contentType: String = "chat-${message.role.name}"
    }

    @Immutable
    data class StreamMessage(val messageId: String, val content: String) : BotThreadTimelineRow {
        override val id: String = "m-$messageId"
        override val contentType: String = "stream-message"
    }

    @Immutable
    data class ToolCall(val toolCallId: String, val toolCallName: String, val completed: Boolean) : BotThreadTimelineRow {
        override val id: String = "t-$toolCallId"
        override val contentType: String = "tool-call"
    }
}

@Composable
fun ThreadsScreen(
    bots: ImmutableList<ThreadBot>,
    rooms: ImmutableList<RoomSummary>,
    connected: Boolean,
    authExpired: Boolean = false,
    errorMessage: String? = null,
    onRetry: () -> Unit = {},
    onOpenPairing: () -> Unit = {},
    onOpenBot: (ThreadBot) -> Unit,
    modifier: Modifier = Modifier,
    onBack: (() -> Unit)? = null,
    onOpenCatalog: () -> Unit = {},
    onOpenSchedules: () -> Unit = {},
    onOpenHealthStudio: () -> Unit = {},
    onOpenRoom: (RoomSummary) -> Unit = {},
    onCreateRoomClick: (() -> Unit)? = null,
    canCreateRoom: Boolean = false,
    resumableSessions: ImmutableList<ResumableSession> = persistentListOf(),
    resumingSessionIds: ImmutableSet<String> = persistentSetOf(),
    canResumeSessions: Boolean = true,
    onResumeSession: (String) -> Unit = {},
) {
    val tokens = AgentFlowTokens.colors
    ScreenList(modifier = modifier) {
        item(key = "header", contentType = "title") {
            AgentFlowTopBar(
                title = "대화",
                subtitle = "여러 프로젝트에서 함께 쓰는 봇과 그룹 대화입니다.",
                leading = onBack?.let { back ->
                    {
                        IconButton(onClick = back) {
                            Icon(DsIcons.Back, contentDescription = "뒤로", tint = tokens.fg2)
                        }
                    }
                },
            )
        }
        if (!connected) {
            item(key = "unpaired", contentType = "empty") {
                EmptyStateCard(
                    title = "연결된 Nara가 없습니다",
                    body = "기기를 연결하면 봇 대화와 그룹 대화가 여기에 표시됩니다.",
                    actionLabel = "기기 연결",
                    onAction = onOpenPairing,
                )
            }
            return@ScreenList
        }
        if (authExpired) {
            item(key = "auth-expired", contentType = "empty") {
                NaraReconnectionNote(
                    draftCleared = false,
                    onReconnect = onOpenPairing,
                )
            }
            return@ScreenList
        }
        if (errorMessage != null && bots.isEmpty() && rooms.isEmpty()) {
            item(key = "unreachable", contentType = "empty") {
                EmptyStateCard(
                    title = "Nara에 연결할 수 없습니다",
                    body = formatUserFacingUnreachableBody(errorMessage),
                    actionLabel = "다시 시도",
                    onAction = onRetry,
                    secondaryActionLabel = "기기 연결",
                    onSecondaryAction = onOpenPairing,
                )
            }
            return@ScreenList
        }
        if (resumableSessions.isNotEmpty()) {
            items(
                items = resumableSessions,
                key = { "resume-" + it.id },
                contentType = { "resume-recovery" },
            ) { session ->
                RestartRecoveryCard(
                    session = session,
                    isResuming = session.id in resumingSessionIds,
                    canResume = canResumeSessions,
                    onResume = { onResumeSession(session.id) },
                )
            }
        }
        item(key = "section-bots", contentType = "section") { SectionLabel("개인 봇") }
        if (bots.isEmpty()) {
            item(key = "empty-bots", contentType = "empty") {
                EmptyStateCard(
                    title = "봇이 없습니다",
                    body = "Nara에 등록된 봇이 생기면 여기에 표시됩니다.",
                )
            }
        }
        items(
            items = bots,
            key = { "bot-" + it.botId },
            contentType = { "bot-row" },
        ) { bot ->
            val onClick = remember(bot.botId, onOpenBot) { { onOpenBot(bot) } }
            ThreadBotRow(bot = bot, onClick = onClick)
        }
        item(key = "section-rooms", contentType = "section") {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SectionLabel("그룹 대화")
                if (onCreateRoomClick != null && canCreateRoom) {
                    SecondaryActionButton(
                        label = "새 그룹 대화",
                        onClick = onCreateRoomClick,
                        icon = DsIcons.Plus,
                    )
                }
            }
        }
        if (rooms.isEmpty()) {
            item(key = "empty-rooms", contentType = "notice") {
                NoticeBox(
                    title = "열린 그룹 대화가 없습니다",
                    body = if (canCreateRoom) "새 그룹 대화를 만들어 봇 2명 이상과 함께 논의해 보세요." else "",
                )
            }
        }
        items(
            items = rooms,
            key = { "room-" + it.roomId },
            contentType = { "room-row" },
        ) { room ->
            val onClickRoom = remember(room.roomId, onOpenRoom) { { onOpenRoom(room) } }
            DsCard(onClick = onClickRoom) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        Text(room.name, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                        Text(
                            room.detailLine,
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                    StatusPill(room.stateLabelKo, room.stateTone)
                }
            }
        }
        item(key = "section-admin", contentType = "section") { SectionLabel("운영 · 관리") }
        item(key = "schedules-entry", contentType = "schedules-entry") {
            DsCard(
                onClick = onOpenSchedules,
                modifier = Modifier.testTag("bots-open-schedules"),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        Text("예약 스케줄", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                        Text(
                            "전체 봇 스케줄 확인, 자연어 등록, 딥 드릴 실행 및 지금 실행을 관리합니다.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                    Icon(DsIcons.Chevron, contentDescription = "예약 스케줄 열기", tint = tokens.fg3, modifier = Modifier.size(AgentFlowSpacing.s5u))
                }
            }
        }
        item(key = "catalog-entry", contentType = "catalog-entry") {
            DsCard(onClick = onOpenCatalog) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        Text("봇 템플릿 카탈로그", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                        Text(
                            "미리 만들어진 봇 템플릿을 둘러보고 설치된 봇 상태를 제어합니다.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                    Icon(DsIcons.Chevron, contentDescription = "카탈로그 열기", tint = tokens.fg3, modifier = Modifier.size(AgentFlowSpacing.s5u))
                }
            }
        }
        item(key = "health-studio-entry", contentType = "health-studio-entry") {
            DsCard(
                onClick = onOpenHealthStudio,
                modifier = Modifier.testTag("bots-open-health-studio"),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        Text("봇·스킬 운영 점검", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                        Text(
                            "봇 실행 상태와 비용, 문제 재현, 스킬 자동 개선을 확인합니다.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                    Icon(DsIcons.Chevron, contentDescription = "운영 점검 열기", tint = tokens.fg3, modifier = Modifier.size(AgentFlowSpacing.s5u))
                }
            }
        }
    }
}

@Composable
private fun ThreadBotRow(
    bot: ThreadBot,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(onClick = onClick) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            NaraBotFace(seed = bot.identitySeed, state = bot.characterState, size = AgentFlowComponentSize.avatarMd)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                Text(bot.displayName, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                Text(
                    bot.subtitle,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
            if (bot.pendingCount > 0) StatusPill("확인 ${bot.pendingCount}", StatusTone.NEEDS)
        }
        CardStateBadge(bot.cardState)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BotThreadScreen(
    bot: BotSummary?,
    live: BotLiveUiState,
    composerStateFlow: StateFlow<BotChatComposerState> = remember { MutableStateFlow(BotChatComposerState()) },
    approvals: ImmutableList<BotApprovalItem> = persistentListOf(),
    inbox: InboxUiState,
    nowMs: Long,
    dispatchInbox: (InboxUiIntent) -> Unit,
    formStates: ImmutableMap<String, FormSubmitState>,
    onSubmitForm: (GenUiGateResult.Allowed, Map<String, String>) -> Unit,
    onEditChatInput: (String) -> Unit = {},
    onAddChatAttachment: (com.agentflow.mobile.core.model.ChatAttachmentDraft) -> Unit = {},
    onRemoveChatAttachment: (String) -> Unit = {},
    onChatAttachmentError: (String) -> Unit = {},
    onSendChatMessage: () -> Unit = {},
    answeredCards: ImmutableSet<String> = persistentSetOf(),
    onCardReply: (String, String) -> Unit = { _, _ -> },
    onToggleDeepDrill: () -> Unit = {},
    onLoadModels: suspend (String) -> Result<List<ChatModelOption>>,
    onSelectModel: (ChatModelOption?) -> Unit,
    onRefreshModels: (suspend (List<String>, Map<String, String>) -> List<Pair<String, String?>>)? = null,
    canToggleMcp: Boolean = false,
    onToggleMcpInstall: (String, Boolean) -> Unit = { _, _ -> },
    mcpToggleAvailable: Boolean = false,
    onOpenApproval: (String) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    scope: String = MobileScope.MOBILE_STANDARD.wire,
    grantedScope: String? = scope,
    estopActive: Boolean = false,
    hostMode: HostMode = HostMode.NORMAL,
    browserScreenshotsFlow: StateFlow<ImmutableMap<String, EvidenceViewModel.ImageState>> =
        remember { MutableStateFlow(persistentMapOf()) },
    onLoadBrowserScreenshot: (String, String) -> Unit = { _, _ -> },
    onResolveBrowserWall: (String, String?, String) -> Unit = { _, _, _ -> },
    onToggleBotPaused: (Boolean) -> Unit = {},
    onStopConversation: ((BotStopTarget) -> Unit)? = null,
    onDeleteBot: () -> Unit = {},
    onToggleRoutinePaused: (String, Boolean) -> Unit = { _, _ -> },
    onCreateRoutine: (RoutineWriteSpec, () -> Unit) -> Unit = { _, _ -> },
    onUpdateRoutine: (String, RoutineWriteSpec, () -> Unit) -> Unit = { _, _, _ -> },
    onDeleteRoutine: (String) -> Unit = {},
    onDeleteRoutineWithDone: ((String, () -> Unit) -> Unit)? = null,
    onRunRoutineNow: (String) -> Unit = {},
    schedulePreviewState: SchedulePreviewState = SchedulePreviewState(),
    onRequestSchedulePreview: (SchedulePreviewRequest?, Boolean) -> Unit = { _, _ -> },
    onClearSchedulePreview: () -> Unit = {},
    onResolveWorkflowHandoff: (String, String, Boolean) -> Unit = { _, _, _ -> },
    onLoadWorkflowRunSteps: (suspend (String) -> Result<com.agentflow.mobile.core.model.WorkflowRunStepsDetail>)? = null,
    qaRequests: ImmutableList<QaRequest> = persistentListOf(),
    isMutatingQa: Boolean = false,
    onApproveQa: (QaRequest) -> Unit = {},
    onDiscardQa: (QaRequest) -> Unit = {},
    onRerunQaPlatform: (String, QaPlatform) -> Unit = { _, _ -> },
    onOpenQaDetail: (QaRequest) -> Unit = {},
    resumableSessions: ImmutableList<ResumableSession> = persistentListOf(),
    resumingSessionIds: ImmutableSet<String> = persistentSetOf(),
    onReconnect: () -> Unit = {},
    onResumeSession: (String) -> Unit = {},
    botParitySlot: (@Composable () -> Unit)? = null,
    authExpired: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    val stream = live.streamState
    val visibleApprovals = remember(approvals, inbox.readState, inbox.outboundSends) {
        readableBotApprovals(approvals, inbox)
    }
    val allowed = remember(live.genUiBlocks) {
        live.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>().toImmutableList()
    }
    val openBlocks = remember(allowed, formStates) {
        allowed.filter {
            it.isOpen &&
                formStates[it.id] !is FormSubmitState.Accepted &&
                formStates[it.id] !is FormSubmitState.AlreadySubmitted
        }
    }
    val inlineForm = remember(openBlocks) {
        openBlocks.firstOrNull {
            it.kind == GenUiAllowedKind.FORM &&
                GenUiLayout.formPlacement(it.payload.fields.size) == GenUiFormPlacement.INLINE_WITH_KEYBOARD_BAR
        }
    }
    val inlineValues = inlineForm?.let { rememberGenUiFormValues("${bot?.botId.orEmpty()}:${it.id}", it.payload.fields) }
    var sheetFormId by remember(bot?.botId) { mutableStateOf<String?>(null) }
    val sentValues = remember(bot?.botId) { mutableStateMapOf<String, Map<String, String>>() }
    LaunchedEffect(bot?.botId, sentValues, formStates) {
        formStates.forEach { (blockId, state) ->
            if (state is FormSubmitState.AlreadySubmitted || state is FormSubmitState.Failed) {
                sentValues.remove(blockId)
            }
        }
    }
    val submit = remember(bot?.botId, sentValues, onSubmitForm) {
        { block: GenUiGateResult.Allowed, values: Map<String, String> ->
            sentValues[block.id] = values.toMap()
            onSubmitForm(block, values.toMap())
        }
    }
    val sheetForm = openBlocks.firstOrNull { it.id == sheetFormId }
    val composerLockReason = botComposerLockReason(grantedScope)
    LaunchedEffect(bot?.botId, sheetFormId, formStates[sheetFormId]) {
        val current = formStates[sheetFormId]
        if (sheetFormId != null && (current is FormSubmitState.Accepted || current is FormSubmitState.AlreadySubmitted)) {
            sheetFormId = null
        }
    }
    val stopTarget = live.activeStopTarget?.takeIf { target ->
        bot != null &&
            target.botId == bot.botId &&
            target.conversationId.isNotBlank() &&
            target.messageId.isNotBlank()
    }
    val activeConversationStop = live.conversationStop?.takeIf { stop ->
        stopTarget != null && stop.target == stopTarget
    }
    val isConversationStopInProgress = activeConversationStop?.phase?.isInProgress == true
    val isTurnActive = stream.isRunning || bot?.cardState == CardState.WORKING || stopTarget != null
    var liveNowMs by remember(bot?.botId, stream.activeRunId, bot?.activeRunId) {
        mutableStateOf(maxOf(nowMs, System.currentTimeMillis()))
    }
    val runStartedAtMs = remember(bot?.botId, stream.activeRunId, bot?.activeRunId) {
        stream.messages.firstOrNull()?.updatedAt?.takeIf { it > 0L }
            ?: stream.toolCalls.firstOrNull()?.updatedAt?.takeIf { it > 0L }
            ?: stream.lastEventTimestamp.takeIf { it > 0L }
            ?: maxOf(nowMs, System.currentTimeMillis())
    }
    LaunchedEffect(isTurnActive, bot?.botId, stream.activeRunId) {
        if (!isTurnActive) {
            liveNowMs = maxOf(nowMs, System.currentTimeMillis())
            return@LaunchedEffect
        }
        while (true) {
            liveNowMs = System.currentTimeMillis()
            delay(1_000L)
        }
    }
    val workingCard = remember(bot, stream, liveNowMs, runStartedAtMs) {
        bot?.let { buildBotWorkingCardModel(it, stream, liveNowMs, runStartedAtMs) }
    }
    val effectiveControlScope = if (
        MobileScope.isMobileOwner(scope) &&
        MobileScope.isMobileOwner(grantedScope)
    ) {
        MobileScope.MOBILE_STANDARD.wire
    } else {
        MobileScope.MOBILE_READONLY.wire
    }
    val canTogglePause = bot != null && BotControlPolicy.canToggleBotState(
        scope = effectiveControlScope,
        estopActive = estopActive,
        hostMode = hostMode,
        currentlyPaused = bot.isPaused,
    )
    val timelineRows = remember(live.chatMessages, stream.messages, stream.toolCalls, workingCard != null) {
        buildList<BotThreadTimelineRow> {
            val chatMessageIds = live.chatMessages.mapTo(mutableSetOf()) { it.messageId }
            live.chatMessages.forEach { add(BotThreadTimelineRow.Chat(it)) }
            stream.messages.forEach { msg ->
                val shownInWorkingCard = workingCard != null && !msg.completed && msg.role == AgUiRole.ASSISTANT
                if (msg.messageId !in chatMessageIds && !shownInWorkingCard) {
                    add(BotThreadTimelineRow.StreamMessage(msg.messageId, msg.content))
                }
            }
            if (workingCard == null) {
                stream.toolCalls.forEach { call ->
                    add(BotThreadTimelineRow.ToolCall(call.toolCallId, call.toolCallName, call.completed))
                }
            }
        }.toImmutableList()
    }
    val submittedBlocks = remember(allowed, formStates) {
        allowed.filter {
            formStates[it.id] is FormSubmitState.Accepted ||
                formStates[it.id] is FormSubmitState.AlreadySubmitted ||
                it.isSubmitted
        }.toImmutableList()
    }
    val framedBlocks = remember(live.genUiBlocks, formStates) {
        live.genUiBlocks.filter { block ->
            val allowedBlock = block as? GenUiGateResult.Allowed
            allowedBlock == null || (
                !allowedBlock.isSubmitted &&
                    (allowedBlock.kind != GenUiAllowedKind.FORM || allowedBlock.isOpen) &&
                    formStates[allowedBlock.id] !is FormSubmitState.Accepted &&
                    formStates[allowedBlock.id] !is FormSubmitState.AlreadySubmitted
                )
        }.toImmutableList()
    }
    val onOpenFormSheet = remember(bot?.botId) { { id: String -> sheetFormId = id } }
    val composedReply: (GenUiGateResult.Allowed) -> ((String) -> Unit)? = { card ->
        if (composerLockReason == null && "${bot?.botId}:${card.id}" !in answeredCards) {
            { reply -> onCardReply(card.id, reply) }
        } else {
            null
        }
    }

    val onStopWorking: (() -> Unit)? = if (
        canTogglePause &&
        onStopConversation != null &&
        stopTarget != null &&
        !live.isTogglingBotState &&
        bot?.isPaused == false &&
        !isConversationStopInProgress
    ) {
        { onStopConversation(stopTarget) }
    } else {
        null
    }

    val searchReady = bot != null && bot.botId == live.bot?.botId
    val searchInputFocusRequester = remember(bot?.botId, live.conversationId) { FocusRequester() }
    val searchOpenButtonFocusRequester = remember(bot?.botId, live.conversationId) { FocusRequester() }
    var pendingRestoreSearchFocus by remember(bot?.botId, live.conversationId) { mutableStateOf(false) }
    var search by remember(bot?.botId, live.conversationId, searchReady) { mutableStateOf<String?>(null) }
    var activeMatchIndex by remember(bot?.botId, live.conversationId, searchReady) { mutableStateOf(-1) }
    var searchJumpSignal by remember(bot?.botId, live.conversationId, searchReady) { mutableStateOf(0) }
    var didJumpInSearch by remember(bot?.botId, live.conversationId, searchReady) { mutableStateOf(false) }
    var savedScrollBeforeSearch by remember(bot?.botId, live.conversationId, searchReady) {
        mutableStateOf<Pair<Int, Int>?>(null)
    }
    var currentListScroll by remember(bot?.botId, live.conversationId) { mutableStateOf(0 to 0) }
    var restoreScrollKey by remember(bot?.botId, live.conversationId) { mutableStateOf<String?>(null) }
    var restoreScrollTarget by remember(bot?.botId, live.conversationId) { mutableStateOf<Pair<Int, Int>?>(null) }
    var restoreScrollSignal by remember(bot?.botId, live.conversationId) { mutableStateOf(0) }
    var moreMenuOpen by remember(bot?.botId) { mutableStateOf(false) }
    var showBotSettingsSheet by remember(bot?.botId) { mutableStateOf(false) }
    var showDeleteConfirm by remember(bot?.botId) { mutableStateOf(false) }
    val canDeleteBot = bot != null && BotControlPolicy.canDeleteBot(
        scope = effectiveControlScope,
        estopActive = estopActive,
        hostMode = hostMode,
    )
    val toggleEnabled = canTogglePause && !live.isTogglingBotState && !live.isDeletingBot
    var showPauseConfirm by remember(bot?.botId, bot?.displayName, bot?.policyEpoch, bot?.isPaused, toggleEnabled) {
        mutableStateOf(false)
    }
    val toggleLabel = when {
        live.isTogglingBotState -> "상태 바꾸는 중…"
        bot?.isPaused == true -> "봇 재개"
        else -> "봇 일시 정지"
    }
    val deleteEnabled = canDeleteBot && !live.isDeletingBot && !live.isTogglingBotState
    fun requestToggleBotPaused() {
        val current = bot ?: return
        if (!toggleEnabled) return
        if (current.isPaused) {
            onToggleBotPaused(false)
        } else {
            showPauseConfirm = true
        }
    }
    val toggleBlockedReason: String? = when {
        grantedScope.isNullOrBlank() -> "연결 권한을 확인하는 중이에요."
        !MobileScope.isMobileOwner(effectiveControlScope) -> "보기만 권한에서는 바꿀 수 없어요."
        estopActive -> "전체 봇 멈춤 중에는 바꿀 수 없어요."
        hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING || hostMode == HostMode.UNKNOWN -> "지금 상태에서는 바꿀 수 없어요."
        bot?.isPaused == true && hostMode == HostMode.BOOT_HOLD -> "재개 대기 중에는 봇을 다시 켤 수 없어요."
        else -> null
    }
    val deleteBlockedReason: String? = when {
        grantedScope.isNullOrBlank() -> "연결 권한을 확인하는 중이에요."
        !MobileScope.isMobileOwner(effectiveControlScope) -> "보기만 권한에서는 바꿀 수 없어요."
        estopActive -> "전체 봇 멈춤 중에는 바꿀 수 없어요."
        hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING || hostMode == HostMode.UNKNOWN -> "지금 상태에서는 바꿀 수 없어요."
        else -> null
    }
    val query = search?.trim()
    val isSearchFiltering = !query.isNullOrEmpty()
    val shown = remember(timelineRows, query) {
        if (query.isNullOrEmpty()) timelineRows else timelineRows.filter { row ->
            when (row) {
                is BotThreadTimelineRow.Chat -> row.message.content.contains(query, ignoreCase = true)
                is BotThreadTimelineRow.StreamMessage -> row.content.contains(query, ignoreCase = true)
                is BotThreadTimelineRow.ToolCall -> false
            }
        }.toImmutableList()
    }
    val searchableRows = remember(shown) {
        shown.filter { it !is BotThreadTimelineRow.ToolCall }
    }
    val hasSearchMatches = !query.isNullOrEmpty() && searchableRows.isNotEmpty()
    val validActiveMatchIndex = activeMatchIndex.takeIf { hasSearchMatches && it in searchableRows.indices } ?: -1
    val activeSearchMatchId = if (validActiveMatchIndex >= 0) searchableRows[validActiveMatchIndex].id else null
    fun openSearch() {
        moreMenuOpen = false
        pendingRestoreSearchFocus = false
        restoreScrollKey = null
        restoreScrollTarget = null
        savedScrollBeforeSearch = currentListScroll
        didJumpInSearch = false
        activeMatchIndex = -1
        search = ""
    }
    fun updateSearch(next: String) {
        search = next
        activeMatchIndex = -1
    }
    fun closeSearch() {
        val saved = savedScrollBeforeSearch
        val jumped = didJumpInSearch
        val jumpedKey = if (jumped) activeSearchMatchId else null
        search = null
        activeMatchIndex = -1
        didJumpInSearch = false
        savedScrollBeforeSearch = null
        pendingRestoreSearchFocus = true
        if (jumpedKey != null) {
            restoreScrollKey = jumpedKey
            restoreScrollTarget = null
            restoreScrollSignal += 1
        } else if (!jumped && saved != null) {
            restoreScrollKey = null
            restoreScrollTarget = saved
            restoreScrollSignal += 1
        }
    }
    BackHandler(enabled = search != null) { closeSearch() }
    fun stepSearch(delta: Int) {
        if (!hasSearchMatches) return
        val size = searchableRows.size
        val nextIndex = when {
            validActiveMatchIndex < 0 && delta >= 0 -> 0
            validActiveMatchIndex < 0 && delta < 0 -> size - 1
            else -> (validActiveMatchIndex + delta + size) % size
        }
        activeMatchIndex = nextIndex
        didJumpInSearch = true
        searchJumpSignal += 1
    }
    Box(modifier = modifier.fillMaxSize().background(tokens.bg)) {
    Column(modifier = Modifier.fillMaxSize().background(tokens.bg).imePadding()) {
        val value = search
        val config = LocalConfiguration.current
        val headerMinHeight = backHeaderMinHeight(config.screenWidthDp, config.screenHeightDp)
        if (value == null) {
            LaunchedEffect(pendingRestoreSearchFocus, searchReady) {
                if (pendingRestoreSearchFocus && searchReady) {
                    try {
                        withFrameNanos { }
                        runCatching { searchOpenButtonFocusRequester.requestFocus() }
                    } finally {
                        pendingRestoreSearchFocus = false
                    }
                }
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = headerMinHeight)
                    .padding(horizontal = AgentFlowSpacing.s2u)
                    .testTag("bot-thread-header-bar"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                IconButton(
                    onClick = onBack,
                    modifier = Modifier.size(NaraTouchMetrics.touchTarget),
                ) {
                    Icon(
                        imageVector = DsIcons.Back,
                        contentDescription = "뒤로",
                        tint = tokens.fg2,
                        modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                    )
                }
                if (bot != null) {
                    NaraBotFace(
                        seed = bot.identitySeed,
                        state = bot.characterState,
                        size = AgentFlowComponentSize.avatarSm,
                        ground = tokens.bg,
                    )
                }
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    Text(
                        text = bot?.displayName?.takeIf { it.isNotBlank() } ?: "봇",
                        style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                        color = tokens.fg,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    bot?.characterState?.labelKo?.takeIf { it.isNotBlank() }?.let { statusText ->
                        Text(
                            text = statusText,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                if (bot != null) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        if (searchReady) {
                            IconButton(
                                onClick = ::openSearch,
                                modifier = Modifier
                                    .size(NaraTouchMetrics.touchTarget)
                                    .focusRequester(searchOpenButtonFocusRequester)
                                    .focusProperties { canFocus = true }
                                    .testTag("bot-search-open-btn"),
                            ) {
                                Icon(DsIcons.Search, contentDescription = "대화 검색", tint = tokens.fg2)
                            }
                        }
                        Box {
                            IconButton(
                                onClick = { moreMenuOpen = true },
                                modifier = Modifier
                                    .size(NaraTouchMetrics.touchTarget)
                                    .testTag("bot-header-more-btn"),
                            ) {
                                Icon(DsIcons.Dots, contentDescription = "봇 더보기", tint = tokens.fg2)
                            }
                            DropdownMenu(
                                expanded = moreMenuOpen,
                                onDismissRequest = { moreMenuOpen = false },
                                shape = RoundedCornerShape(AgentFlowRadius.md),
                                containerColor = tokens.sheetBg,
                                border = BorderStroke(AgentFlowBorder.hairline, tokens.line),
                                modifier = Modifier.testTag("bot-header-more-menu"),
                            ) {
                                DropdownMenuItem(
                                    text = {
                                        Text(
                                            text = "봇 설정",
                                            color = tokens.fg,
                                        )
                                    },
                                    onClick = {
                                        moreMenuOpen = false
                                        showBotSettingsSheet = true
                                    },
                                    modifier = Modifier
                                        .heightIn(min = NaraTouchMetrics.touchTarget)
                                        .testTag("bot-menu-settings"),
                                )
                                DropdownMenuItem(
                                    text = {
                                        Column {
                                            Text(
                                                text = toggleLabel,
                                                color = if (toggleEnabled) tokens.fg else tokens.fg4,
                                            )
                                            if (!toggleEnabled && !live.isTogglingBotState && !live.isDeletingBot && toggleBlockedReason != null) {
                                                Text(
                                                    text = toggleBlockedReason,
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = tokens.fg3,
                                                )
                                            }
                                        }
                                    },
                                    enabled = toggleEnabled,
                                    onClick = {
                                        moreMenuOpen = false
                                        requestToggleBotPaused()
                                    },
                                    modifier = Modifier
                                        .heightIn(min = NaraTouchMetrics.touchTarget)
                                        .testTag("bot-menu-toggle-pause"),
                                )
                                NaraStraightDivider()
                                DropdownMenuItem(
                                    text = {
                                        Column {
                                            Text(
                                                text = if (live.isDeletingBot) "삭제 중…" else "봇 삭제",
                                                color = if (deleteEnabled) tokens.accessibleToneTextColor(StatusTone.REFUSAL) else tokens.fg4,
                                            )
                                            if (!deleteEnabled && !live.isDeletingBot && !live.isTogglingBotState && deleteBlockedReason != null) {
                                                Text(
                                                    text = deleteBlockedReason,
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = tokens.fg3,
                                                )
                                            }
                                        }
                                    },
                                    enabled = deleteEnabled,
                                    onClick = {
                                        moreMenuOpen = false
                                        showDeleteConfirm = true
                                    },
                                    modifier = Modifier
                                        .heightIn(min = NaraTouchMetrics.touchTarget)
                                        .testTag("bot-menu-delete"),
                                )
                            }
                        }
                    }
                }
            }
            NaraStraightDivider()
        } else {
            LaunchedEffect(Unit) {
                withFrameNanos { }
                runCatching { searchInputFocusRequester.requestFocus() }
            }
            val searchPillShape = RoundedCornerShape(AgentFlowRadius.pill)
            val searchCountLabel = if (validActiveMatchIndex >= 0) {
                "${validActiveMatchIndex + 1} / ${searchableRows.size}"
            } else {
                "${searchableRows.size}건"
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = headerMinHeight)
                    .padding(start = AgentFlowSpacing.s2u, end = AgentFlowSpacing.s1u)
                    .testTag("bot-search-bar"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = NaraTouchMetrics.minTouchTarget)
                        .clip(searchPillShape)
                        .background(tokens.s1, searchPillShape)
                        .border(AgentFlowBorder.hairline, tokens.line, searchPillShape)
                        .padding(start = AgentFlowSpacing.s2_5u, end = AgentFlowSpacing.s1_5u),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                        if (value.isEmpty()) {
                            Text(
                                text = "대화에서 찾기",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg3,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        BasicTextField(
                            value = value,
                            onValueChange = ::updateSearch,
                            singleLine = true,
                            textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                            cursorBrush = SolidColor(tokens.fg),
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                            keyboardActions = KeyboardActions(onSearch = { stepSearch(1) }),
                            modifier = Modifier
                                .fillMaxWidth()
                                .focusRequester(searchInputFocusRequester)
                                .onPreviewKeyEvent { event ->
                                    if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                                    if (event.isAltPressed || event.isCtrlPressed || event.isMetaPressed) return@onPreviewKeyEvent false
                                    when (event.key) {
                                        Key.Escape -> {
                                            closeSearch()
                                            true
                                        }
                                        Key.Enter, Key.NumPadEnter -> {
                                            stepSearch(if (event.isShiftPressed) -1 else 1)
                                            true
                                        }
                                        else -> false
                                    }
                                }
                                .semantics { contentDescription = "대화에서 찾기" }
                                .testTag("bot-search-input"),
                        )
                    }
                    if (value.isNotEmpty()) {
                        Box(
                            modifier = Modifier
                                .size(AgentFlowSpacing.s6u)
                                .clip(CircleShape)
                                .clickable(role = Role.Button, onClickLabel = "검색어 지우기") { updateSearch("") }
                                .testTag("bot-search-clear"),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                imageVector = DsIcons.Close,
                                contentDescription = "검색어 지우기",
                                tint = tokens.fg3,
                                modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                            )
                        }
                    }
                }
                Text(
                    text = searchCountLabel,
                    color = tokens.fg2,
                    style = MaterialTheme.typography.labelMedium,
                    maxLines = 1,
                    softWrap = false,
                    modifier = Modifier.testTag("bot-search-count"),
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    IconButton(
                        onClick = { stepSearch(-1) },
                        enabled = hasSearchMatches,
                        modifier = Modifier
                            .size(NaraTouchMetrics.touchTarget)
                            .testTag("bot-search-prev"),
                    ) {
                        Icon(
                            imageVector = DsIcons.ChevronUp,
                            contentDescription = "이전 결과",
                            tint = if (hasSearchMatches) tokens.fg2 else tokens.fg4,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    }
                    IconButton(
                        onClick = { stepSearch(1) },
                        enabled = hasSearchMatches,
                        modifier = Modifier
                            .size(NaraTouchMetrics.touchTarget)
                            .testTag("bot-search-next"),
                    ) {
                        Icon(
                            imageVector = DsIcons.ChevronDown,
                            contentDescription = "다음 결과",
                            tint = if (hasSearchMatches) tokens.fg2 else tokens.fg4,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    }
                    IconButton(
                        onClick = ::closeSearch,
                        modifier = Modifier
                            .size(NaraTouchMetrics.touchTarget)
                            .testTag("bot-search-close"),
                    ) {
                        Icon(
                            imageVector = DsIcons.Close,
                            contentDescription = "대화 검색 닫기",
                            tint = tokens.fg2,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    }
                }
            }
            NaraStraightDivider()
        }
        val connection = conversationConnection(stream.connectionStatus, live.isLiveAttached)
        val messageToastHostState = remember { SnackbarHostState() }
        val messageToastScope = rememberCoroutineScope()
        val showMessageToast: (Boolean, String) -> Unit = { ok, msg ->
            messageToastScope.launch {
                showNaraMessageToast(messageToastHostState, msg, isError = !ok)
            }
        }
        val canQuoteBotReply = bot != null &&
            composerLockReason == null &&
            connection == ConversationConnection.CONNECTED
        Box(modifier = Modifier.weight(1f).fillMaxWidth().testTag("bot-thread-body")) {
        BotThreadMessageList(
            bot = bot,
            connection = connection,
            workingCard = workingCard,
            onRetryWorking = if (canTogglePause && !live.isTogglingBotState && bot?.isPaused == true) {
                { onToggleBotPaused(false) }
            } else {
                null
            },
            historyError = live.historyError,
            isLoadingHistory = live.isLoadingHistory,
            timelineRows = shown,
            submittedBlocks = submittedBlocks,
            framedBlocks = framedBlocks,
            hasAllowedBlocks = allowed.isNotEmpty(),
            hasProgressItems = remember(allowed) { allowed.any { it.payload.progressItems.isNotEmpty() } },
            approvals = visibleApprovals,
            inbox = inbox,
            nowMs = nowMs,
            dispatchInbox = dispatchInbox,
            formStates = formStates,
            sentValues = sentValues,
            inlineFormId = inlineForm?.id,
            inlineValues = inlineValues,
            onOpenFormSheet = onOpenFormSheet,
            composedReply = composedReply,
            onOpenApproval = onOpenApproval,
            mcpInstalls = live.mcpInstalls,
            mcpBusyInstallIds = live.mcpBusyInstallIds,
            mcpError = live.mcpError,
            mcpErrorSource = live.mcpErrorSource,
            canToggleMcp = canToggleMcp,
            onToggleMcpInstall = onToggleMcpInstall,
            mcpToggleAvailable = mcpToggleAvailable,
            scope = scope,
            estopActive = estopActive,
            hostMode = hostMode,
            browserCapability = live.browserCapability,
            browserActivity = stream.browserActivity,
            dismissedWallKeys = live.dismissedWallKeys,
            browserScreenshotsFlow = browserScreenshotsFlow,
            isResolvingBrowserWall = live.isResolvingBrowserWall,
            onLoadBrowserScreenshot = onLoadBrowserScreenshot,
            onResolveBrowserWall = onResolveBrowserWall,
            routines = live.routines,
            busyRoutineIds = live.busyRoutineIds,
            isSavingRoutine = live.isSavingRoutine,
            onToggleRoutinePaused = onToggleRoutinePaused,
            onCreateRoutine = onCreateRoutine,
            onUpdateRoutine = onUpdateRoutine,
            onDeleteRoutine = onDeleteRoutine,
            onDeleteRoutineWithDone = onDeleteRoutineWithDone,
            onRunRoutineNow = onRunRoutineNow,
            schedulePreviewState = schedulePreviewState,
            onRequestSchedulePreview = onRequestSchedulePreview,
            onClearSchedulePreview = onClearSchedulePreview,
            routineErrorRoutineId = live.routineErrorRoutineId,
            routineErrorMessage = live.routineErrorMessage,
            routineErrorSeq = live.routineErrorSeq,
            workflows = live.workflows,
            busyWorkflowRunIds = live.busyWorkflowRunIds,
            onResolveWorkflowHandoff = onResolveWorkflowHandoff,
            onLoadWorkflowRunSteps = onLoadWorkflowRunSteps,
            qaRequests = qaRequests,
            isMutatingQa = isMutatingQa,
            onApproveQa = onApproveQa,
            onDiscardQa = onDiscardQa,
            onRerunQaPlatform = onRerunQaPlatform,
            onOpenQaDetail = onOpenQaDetail,
            integrations = live.integrations,
            automations = live.automations,
            resumableSessions = resumableSessions,
            resumingSessionIds = resumingSessionIds,
            onResumeSession = onResumeSession,
            botParitySlot = botParitySlot,
            activeConversationId = live.conversationId,
            liveBotId = live.bot?.botId,
            isHistoryForbidden = live.isHistoryForbidden,
            authExpired = authExpired,
            onFollowUpQuote = if (canQuoteBotReply) {
                { quote ->
                    onEditChatInput(appendQuotedReply(composerStateFlow.value.input, quote))
                }
            } else {
                null
            },
            onToast = showMessageToast,
            activeSearchMatchId = activeSearchMatchId,
            searchJumpSignal = searchJumpSignal,
            isSearchFiltering = isSearchFiltering,
            restoreScrollKey = restoreScrollKey,
            restoreScrollTarget = restoreScrollTarget,
            restoreScrollSignal = restoreScrollSignal,
            onScrollPositionChanged = { idx, off ->
                currentListScroll = idx to off
            },
            modifier = Modifier.fillMaxSize(),
        )
        NaraMessageToastHost(
            hostState = messageToastHostState,
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
        )
        }
        if (
            inlineForm != null &&
            inlineValues != null &&
            formStates[inlineForm.id] !is FormSubmitState.Accepted &&
            formStates[inlineForm.id] !is FormSubmitState.AlreadySubmitted
        ) {
            InlineGenUiSubmitBar(
                inlineForm = inlineForm,
                inlineValues = inlineValues,
                formState = formStates[inlineForm.id] ?: FormSubmitState.Idle,
                lockReason = composerLockReason ?: genUiLockReason(live.genUiHold, inlineForm),
                onSubmit = { submit(inlineForm, inlineValues) },
            )
        }
        if (bot != null) {
            val stopError = activeConversationStop
                ?.takeIf { it.phase == BotStopPhase.UNCONFIRMED }
                ?.error
                ?.takeIf { it.isNotBlank() }
            if (stopError != null) {
                NoticeBox(
                    title = "답변 중지 확인 실패",
                    body = stopError,
                    tone = NoticeTone.DANGER,
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u),
                )
            }
            if (timelineRows.isEmpty() && live.mcpPreviewServers.isNotEmpty()) {
                McpPreSendPreviewTray(servers = live.mcpPreviewServers)
            }
            BotChatComposerSlot(
                connection = connection,
                onReconnect = onReconnect,
                conversationId = live.conversationId,
                composerStateFlow = composerStateFlow,
                placeholder = "${bot.displayName}에게 말하기",
                botId = bot.botId,
                botModel = bot.model,
                lockReason = composerLockReason,
                canSelectModel = MobileScope.isMobileOwner(scope),
                canAttach = MobileScope.isMobileOwner(scope) &&
                    !estopActive &&
                    hostMode != HostMode.QUARANTINE &&
                    hostMode != HostMode.ADOPTING &&
                    hostMode != HostMode.UNKNOWN,
                onLoadModels = onLoadModels,
                onSelectModel = onSelectModel,
                onRefreshModels = onRefreshModels,
                onEdit = onEditChatInput,
                onAddAttachment = onAddChatAttachment,
                onRemoveAttachment = onRemoveChatAttachment,
                onAttachmentError = onChatAttachmentError,
                onToggleDeepDrill = onToggleDeepDrill,
                onSend = onSendChatMessage,
                isRunning = isBotWorkingCardStoppable(workingCard, isTurnActive),
                isStopping = isConversationStopInProgress,
                onStop = onStopWorking,
            )
        }
    }

    if (sheetForm != null) {
        val values = rememberGenUiFormValues("${bot?.botId.orEmpty()}:${sheetForm.id}", sheetForm.payload.fields)
        AgentFlowModalBottomSheet(onDismissRequest = { sheetFormId = null }) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .sheetScrollBarrier()
                    .verticalScroll(rememberScrollState())
                    .navigationBarsPadding()
                    .imePadding()
                    .padding(horizontal = AgentFlowSpacing.s5u)
                    .padding(bottom = AgentFlowSpacing.s7u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                ScreenTitle(sheetForm.title.ifBlank { "정보 입력" })
                Text(
                    "${bot?.displayName.orEmpty()} 봇이 그린 화면",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
                GenUiFormFields(sheetForm.payload.fields, values)
                val sheetState = formStates[sheetForm.id] ?: FormSubmitState.Idle
                (sheetState as? FormSubmitState.Failed)?.let { NoticeBox("보내지 못했습니다", it.message, tone = NoticeTone.DANGER) }
                Text("보내면 승인 카드로 올라갑니다", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                GenUiSubmitAction(
                    form = sheetForm,
                    values = values,
                    formState = sheetState,
                    lockReason = composerLockReason ?: genUiLockReason(live.genUiHold, sheetForm),
                    onSubmit = { submit(sheetForm, values) },
                )
            }
        }
    }

    if (showBotSettingsSheet && bot != null) {
        BackHandler { showBotSettingsSheet = false }
        val modelLabel = listOfNotNull(bot.provider?.takeIf { it.isNotBlank() }, bot.model?.takeIf { it.isNotBlank() })
            .joinToString(" · ")
        val writeModeLabel = when (bot.writeMode?.trim()?.lowercase()) {
            "workspace_write" -> "작업 공간 쓰기"
            "read_only" -> "읽기 전용"
            else -> null
        }
        NaraOverlay(
            title = "봇 설정",
            subtitle = bot.displayName,
            overlayId = "bot-settings:${bot.botId}",
            onDismiss = { showBotSettingsSheet = false },
            modifier = Modifier.testTag("bot-settings-screen"),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .testTag("bot-settings-sheet"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                NaraRow(title = "상태", subtitle = bot.characterState.labelKo)
                if (bot.role.isNotBlank()) {
                    NaraRow(title = "역할", subtitle = bot.role)
                }
                if (modelLabel.isNotBlank()) {
                    NaraRow(title = "모델", subtitle = modelLabel)
                }
                NaraRow(
                    title = "실행 방식",
                    subtitle = if (bot.isTwoStageDeepExecution) "2단계 깊은 실행" else "기본 실행",
                )
                if (writeModeLabel != null) {
                    NaraRow(title = "쓰기 권한", subtitle = writeModeLabel)
                }
                NaraRow(title = "봇 ID", subtitle = bot.slug.ifBlank { bot.botId })
                NaraStraightDivider()
                SecondaryActionButton(
                    label = toggleLabel,
                    onClick = {
                        if (!bot.isPaused) {
                            showBotSettingsSheet = false
                        }
                        requestToggleBotPaused()
                    },
                    enabled = toggleEnabled,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("bot-settings-toggle-pause"),
                )
                if (!toggleEnabled && !live.isTogglingBotState && !live.isDeletingBot && toggleBlockedReason != null) {
                    Text(
                        text = toggleBlockedReason,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                }
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = NaraTouchMetrics.touchTarget)
                        .clip(RoundedCornerShape(AgentFlowRadius.md))
                        .clickable(
                            enabled = deleteEnabled,
                            role = Role.Button,
                        ) {
                            showBotSettingsSheet = false
                            showDeleteConfirm = true
                        }
                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2_5u)
                        .testTag("bot-settings-delete"),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = if (live.isDeletingBot) "삭제 중…" else "봇 삭제",
                        style = MaterialTheme.typography.labelLarge,
                        color = if (deleteEnabled) tokens.accessibleToneTextColor(StatusTone.REFUSAL) else tokens.fg4,
                    )
                }
                if (!deleteEnabled && !live.isDeletingBot && !live.isTogglingBotState && deleteBlockedReason != null && deleteBlockedReason != toggleBlockedReason) {
                    Text(
                        text = deleteBlockedReason,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                }
            }
        }
    }

    if (showPauseConfirm && bot != null && !bot.isPaused && toggleEnabled) {
        val name = bot.displayName.trim().ifEmpty { "이 봇" }
        NaraConfirmDanger(
            model = NaraConfirmDangerModel(
                title = "이 봇 멈추기",
                summary = "${name}에만 적용합니다. 다른 봇과 예약 설정은 그대로 유지됩니다.",
                confirmLabel = "멈추기",
                cancelLabel = "취소",
                testTag = "bot-pause-confirm",
            ),
            onConfirm = {
                if (showPauseConfirm) {
                    showPauseConfirm = false
                    onToggleBotPaused(true)
                }
            },
            onCancel = { showPauseConfirm = false },
        )
    }

    if (showDeleteConfirm && bot != null && canDeleteBot) {
        val botTarget = bot.displayName.trim()
        val botSubject = when {
            botTarget.isEmpty() -> stringResource(R.string.bot_subject_fallback)
            botTarget.endsWith("봇") -> botTarget
            else -> stringResource(R.string.bot_subject_named, botTarget)
        }
        NaraConfirmDanger(
            model = NaraConfirmDangerModel(
                title = stringResource(R.string.bot_delete_confirm_title),
                summary = stringResource(R.string.bot_delete_confirm_body, botSubject),
                confirmLabel = stringResource(R.string.bot_delete_confirm_action),
                cancelLabel = stringResource(R.string.bot_delete_cancel_action),
                testTag = "bot-delete-confirm",
            ),
            onConfirm = {
                showDeleteConfirm = false
                onDeleteBot()
            },
            onCancel = { showDeleteConfirm = false },
        )
    }
    }
}

internal fun shouldClearBotTurnJumpScope(
    botId: String?,
    liveBotId: String?,
    isHistoryForbidden: Boolean,
    scopeKey: String?,
): Boolean {
    if (botId.isNullOrBlank() || liveBotId.isNullOrBlank() || botId != liveBotId) return false
    if (!isHistoryForbidden) return false
    return !scopeKey.isNullOrBlank() && isValidTurnJumpScopeKey(scopeKey)
}

@Composable
private fun BotThreadMessageList(
    bot: BotSummary?,
    connection: ConversationConnection,
    workingCard: WorkingCardModel?,
    onRetryWorking: (() -> Unit)?,
    historyError: String?,
    isLoadingHistory: Boolean,
    timelineRows: ImmutableList<BotThreadTimelineRow>,
    submittedBlocks: ImmutableList<GenUiGateResult.Allowed>,
    framedBlocks: ImmutableList<GenUiGateResult>,
    hasAllowedBlocks: Boolean,
    hasProgressItems: Boolean,
    approvals: ImmutableList<BotApprovalItem>,
    inbox: InboxUiState,
    nowMs: Long,
    dispatchInbox: (InboxUiIntent) -> Unit,
    formStates: ImmutableMap<String, FormSubmitState>,
    sentValues: SnapshotStateMap<String, Map<String, String>>,
    inlineFormId: String?,
    inlineValues: SnapshotStateMap<String, String>?,
    onOpenFormSheet: (String) -> Unit,
    composedReply: (GenUiGateResult.Allowed) -> ((String) -> Unit)?,
    onOpenApproval: (String) -> Unit,
    mcpInstalls: ImmutableList<McpInstallSummary>,
    mcpBusyInstallIds: Set<String>,
    mcpError: String?,
    mcpErrorSource: McpFailureSource? = null,
    canToggleMcp: Boolean,
    onToggleMcpInstall: (String, Boolean) -> Unit,
    mcpToggleAvailable: Boolean,
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    browserCapability: BotBrowserCapabilityState,
    browserActivity: BotBrowserActivityState,
    dismissedWallKeys: ImmutableSet<String>,
    browserScreenshotsFlow: StateFlow<ImmutableMap<String, EvidenceViewModel.ImageState>>,
    isResolvingBrowserWall: Boolean,
    onLoadBrowserScreenshot: (String, String) -> Unit,
    onResolveBrowserWall: (String, String?, String) -> Unit,
    routines: ImmutableList<BotRoutineSummary>,
    busyRoutineIds: ImmutableSet<String>,
    isSavingRoutine: Boolean = false,
    onToggleRoutinePaused: (String, Boolean) -> Unit,
    onCreateRoutine: (RoutineWriteSpec, () -> Unit) -> Unit = { _, _ -> },
    onUpdateRoutine: (String, RoutineWriteSpec, () -> Unit) -> Unit = { _, _, _ -> },
    onDeleteRoutine: (String) -> Unit = {},
    onDeleteRoutineWithDone: ((String, () -> Unit) -> Unit)? = null,
    onRunRoutineNow: (String) -> Unit = {},
    schedulePreviewState: SchedulePreviewState = SchedulePreviewState(),
    onRequestSchedulePreview: (SchedulePreviewRequest?, Boolean) -> Unit = { _, _ -> },
    onClearSchedulePreview: () -> Unit = {},
    routineErrorRoutineId: String? = null,
    routineErrorMessage: String? = null,
    routineErrorSeq: Int = 0,
    workflows: ImmutableList<WorkflowRunSummary>,
    busyWorkflowRunIds: ImmutableSet<String>,
    onResolveWorkflowHandoff: (String, String, Boolean) -> Unit,
    onLoadWorkflowRunSteps: (suspend (String) -> Result<com.agentflow.mobile.core.model.WorkflowRunStepsDetail>)? = null,
    qaRequests: ImmutableList<QaRequest>,
    isMutatingQa: Boolean,
    onApproveQa: (QaRequest) -> Unit,
    onDiscardQa: (QaRequest) -> Unit,
    onRerunQaPlatform: (String, QaPlatform) -> Unit,
    onOpenQaDetail: (QaRequest) -> Unit,
    integrations: ImmutableList<BotIntegrationSummary> = persistentListOf(),
    automations: ImmutableList<BotAutomationSummary> = persistentListOf(),
    resumableSessions: ImmutableList<ResumableSession> = persistentListOf(),
    resumingSessionIds: ImmutableSet<String> = persistentSetOf(),
    onResumeSession: (String) -> Unit = {},
    botParitySlot: (@Composable () -> Unit)? = null,
    activeConversationId: String? = null,
    liveBotId: String? = null,
    isHistoryForbidden: Boolean = false,
    authExpired: Boolean = false,
    onFollowUpQuote: ((String) -> Unit)? = null,
    onToast: ((ok: Boolean, message: String) -> Unit)? = null,
    activeSearchMatchId: String? = null,
    searchJumpSignal: Int = 0,
    isSearchFiltering: Boolean = false,
    restoreScrollKey: String? = null,
    restoreScrollTarget: Pair<Int, Int>? = null,
    restoreScrollSignal: Int = 0,
    onScrollPositionChanged: ((Int, Int) -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    var showCreateRoutineSheet by remember { mutableStateOf(false) }
    var createRoutineSessionSeq by remember { mutableStateOf(0) }
    var selectedRoutineKey by remember { mutableStateOf<Pair<String, String>?>(null) }
    var editingRoutineSnapshot by remember { mutableStateOf<BotRoutineSummary?>(null) }
    var editRoutineSessionSeq by remember { mutableStateOf(0) }
    var routineEditorErrorBaseline by remember { mutableStateOf(0) }
    var pendingPauseRoutineKey by remember { mutableStateOf<Pair<String, String>?>(null) }
    var deletingRoutineKey by remember { mutableStateOf<Pair<String, String>?>(null) }
    var pendingRunRoutineKey by remember { mutableStateOf<Pair<String, String>?>(null) }
    val selectedRoutine = selectedRoutineKey?.let { (botId, routineId) ->
        routines.firstOrNull { it.botId == botId && it.routineId == routineId }
    }
    val pendingPauseRoutine = pendingPauseRoutineKey?.let { (botId, routineId) ->
        routines.firstOrNull { it.botId == botId && it.routineId == routineId }
    }
    val deletingRoutine = deletingRoutineKey?.let { (botId, routineId) ->
        routines.firstOrNull { it.botId == botId && it.routineId == routineId }
    }
    val pendingRunRoutine = pendingRunRoutineKey?.let { (botId, routineId) ->
        routines.firstOrNull { it.botId == botId && it.routineId == routineId }
    }
    val deviceTimezone = remember {
        SchedulePreview.deviceDefaultIanaTimezone().orEmpty()
    }
    LaunchedEffect(routines, selectedRoutineKey) {
        if (selectedRoutineKey != null && selectedRoutine == null) {
            selectedRoutineKey = null
        }
    }
    LaunchedEffect(showCreateRoutineSheet, selectedRoutineKey, editingRoutineSnapshot) {
        if (!showCreateRoutineSheet && selectedRoutineKey == null && editingRoutineSnapshot == null) {
            onClearSchedulePreview()
        }
    }
    LaunchedEffect(estopActive, hostMode, scope) {
        if (pendingPauseRoutine != null && !BotControlPolicy.canToggleRoutine(scope, estopActive, hostMode, pendingPauseRoutine.paused)) {
            pendingPauseRoutineKey = null
        }
        if (pendingRunRoutine != null && !BotControlPolicy.canRunRoutineNow(scope, estopActive, hostMode)) {
            pendingRunRoutineKey = null
        }
        if (deletingRoutine != null && !BotControlPolicy.canManageRoutines(scope, estopActive, hostMode)) {
            deletingRoutineKey = null
        }
    }
    val botChatMessages = remember(timelineRows) {
        timelineRows.filterIsInstance<BotThreadTimelineRow.Chat>().map { it.message }
    }
    val botTranscriptEntries = remember(botChatMessages, bot?.displayName) {
        val botName = bot?.displayName?.trim().orEmpty().ifBlank { "봇" }
        botChatMessages.mapNotNull { msg ->
            if (msg.content.isBlank()) return@mapNotNull null
            val speaker = when (msg.role) {
                BotChatRole.USER -> "나"
                BotChatRole.ASSISTANT -> botName
                BotChatRole.SYSTEM -> "시스템"
                BotChatRole.TOOL -> "도구"
            }
            val time = if (msg.createdAtEpochMs > 0L) {
                runCatching {
                    java.time.Instant.ofEpochMilli(msg.createdAtEpochMs)
                        .atZone(java.time.ZoneId.systemDefault())
                        .format(java.time.format.DateTimeFormatter.ofPattern("HH:mm"))
                }.getOrDefault("")
            } else {
                ""
            }
            NaraTranscriptEntry(
                role = msg.role.name.lowercase(),
                speaker = speaker,
                time = time,
                text = msg.content,
            )
        }
    }
    val botTurnJumpItems = remember(botChatMessages, bot?.displayName) {
        extractBotTurnJumpItems(botChatMessages, bot?.displayName.orEmpty())
    }
    val botTurnJumpScopeKey = remember(bot?.botId) {
        turnJumpScopeForBot(bot?.botId.orEmpty())
    }
    val botConversationKey = remember(bot?.botId, activeConversationId) {
        "${bot?.botId.orEmpty()}:${activeConversationId.orEmpty()}"
    }
    val turnJumpBookmarkStore = LocalTurnJumpBookmarkStore.current
    LaunchedEffect(isHistoryForbidden, botTurnJumpScopeKey, liveBotId) {
        if (shouldClearBotTurnJumpScope(bot?.botId, liveBotId, isHistoryForbidden, botTurnJumpScopeKey)) {
            turnJumpBookmarkStore.clearScope(botTurnJumpScopeKey)
        }
    }
    val canShowBotTurnJumpRail = com.agentflow.mobile.core.designsystem.components.nara.TurnJumpRailDefaults.SHOW_ON_MOBILE &&
        bot != null &&
        bot.botId.isNotBlank() &&
        bot.botId == liveBotId &&
        !isHistoryForbidden &&
        !authExpired
    ChatScreenList(
        conversationKey = bot?.botId,
        hasMessages = workingCard != null || timelineRows.isNotEmpty(),
        modifier = modifier.then(if (bot == null) Modifier.navigationBarsPadding() else Modifier),
        bottomPadding = if (bot == null) AgentFlowSpacing.s8u else AgentFlowSpacing.s6u,
        overlayContent = { listState, resolveKeyIndex, onBeforeJump ->
            val currentOnScrollPositionChanged by rememberUpdatedState(onScrollPositionChanged)
            LaunchedEffect(listState, isSearchFiltering) {
                if (isSearchFiltering) return@LaunchedEffect
                snapshotFlow { listState.firstVisibleItemIndex to listState.firstVisibleItemScrollOffset }
                    .distinctUntilChanged()
                    .collect { (idx, off) -> currentOnScrollPositionChanged?.invoke(idx, off) }
            }
            LaunchedEffect(activeSearchMatchId, searchJumpSignal) {
                val key = activeSearchMatchId ?: return@LaunchedEffect
                if (searchJumpSignal <= 0) return@LaunchedEffect
                val index = resolveKeyIndex(key) ?: return@LaunchedEffect
                onBeforeJump()
                listState.scrollToItem(index)
            }
            LaunchedEffect(restoreScrollSignal) {
                val targetKey = restoreScrollKey
                val targetPos = restoreScrollTarget
                if (restoreScrollSignal <= 0 || (targetKey == null && targetPos == null)) return@LaunchedEffect
                onBeforeJump()
                snapshotFlow { listState.layoutInfo.totalItemsCount }
                    .first { count -> count >= timelineRows.size && count > 0 }
                withFrameNanos { }
                val targetIndex = targetKey?.let(resolveKeyIndex)
                if (targetIndex != null) {
                    listState.scrollToItem(targetIndex)
                } else if (targetPos != null) {
                    val maxIndex = (listState.layoutInfo.totalItemsCount - 1).coerceAtLeast(0)
                    val safeIndex = targetPos.first.coerceAtMost(maxIndex)
                    val safeOffset = if (safeIndex == targetPos.first) targetPos.second else 0
                    listState.scrollToItem(safeIndex, safeOffset)
                }
                currentOnScrollPositionChanged?.invoke(
                    listState.firstVisibleItemIndex,
                    listState.firstVisibleItemScrollOffset,
                )
            }
            if (canShowBotTurnJumpRail) {
                NaraTurnJumpRail(
                    items = botTurnJumpItems,
                    listState = listState,
                    scopeKey = botTurnJumpScopeKey,
                    conversationKey = botConversationKey,
                    authExpired = authExpired,
                    scopeRevoked = isHistoryForbidden,
                    resolveItemIndex = { item -> resolveKeyIndex("chat-${item.id}") },
                    scrollKeyForItem = { item -> "chat-${item.id}" },
                    onBeforeJump = onBeforeJump,
                )
            }
        },
    ) {
        if (bot == null) {
            item(key = "missing-bot", contentType = "notice") {
                NoticeBox("이 봇은 더 이상 목록에 없습니다", "")
            }
            return@ChatScreenList
        }
        item(key = "bot-header", contentType = "bot-header") {
            BotThreadHeader(
                bot = bot,
                connection = connection,
            )
        }
        if (resumableSessions.isNotEmpty()) {
            items(
                items = resumableSessions,
                key = { "thread-resume-" + it.id },
                contentType = { "resume-recovery" },
            ) { session ->
                RestartRecoveryCard(
                    session = session,
                    isResuming = session.id in resumingSessionIds,
                    canResume = MobileScope.isMobileOwner(scope),
                    onResume = { onResumeSession(session.id) },
                )
            }
        }
        if (browserCapability.readEnabled) {
            item(key = "browser-cap", contentType = "browser-cap") {
                BotBrowserCapabilityRow(capability = browserCapability)
            }
        }
        if (botParitySlot != null) {
            item(key = "bot-parity", contentType = "bot-parity") {
                botParitySlot()
            }
        }
        if (browserActivity.hasActivity) {
            item(key = "browser-activity", contentType = "browser-activity") {
                BotBrowserActivityCard(
                    botId = bot.botId,
                    activity = browserActivity,
                    dismissedWallKeys = dismissedWallKeys,
                    screenshotsFlow = browserScreenshotsFlow,
                    scope = scope,
                    estopActive = estopActive,
                    hostMode = hostMode,
                    isResolvingWall = isResolvingBrowserWall,
                    onLoadScreenshot = onLoadBrowserScreenshot,
                    onResolveWall = onResolveBrowserWall,
                )
            }
        }
        if (historyError != null) {
            item(key = "history-error", contentType = "notice") {
                NoticeBox("대화 기록 알림", historyError, tone = NoticeTone.WARN)
            }
        }
        items(
            items = submittedBlocks,
            key = { "sent-" + it.id },
            contentType = { "submitted-form" },
        ) { block ->
            val submitState = formStates[block.id]
            val approvalId = (submitState as? FormSubmitState.Accepted)?.approvalId
                ?: block.approvalId
                ?: approvals.firstOrNull { it.actionId == "genui:${block.blockId}" }?.approvalId
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                BandedFrame(botName = bot.displayName) {
                    val frameTitle = when (submitState) {
                        is FormSubmitState.Accepted -> "보낸 값"
                        is FormSubmitState.AlreadySubmitted -> "이미 제출된 양식"
                        else -> "제출된 양식"
                    }
                    Text(frameTitle, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    if (submitState is FormSubmitState.Accepted) {
                        sentValues[block.id]?.let { values ->
                            block.payload.fields.forEach { field ->
                                val value = (values[field.id] ?: field.value).trim()
                                if (value.isNotEmpty()) KeyValueRow(field.label, value)
                            }
                        }
                    }
                    when (submitState) {
                        is FormSubmitState.Accepted -> Text("최초 제출 접수됨 · 승인 대기", style = MaterialTheme.typography.labelLarge, color = tokens.done)
                        is FormSubmitState.AlreadySubmitted -> Text("이미 제출됨 · 중복 차단", style = MaterialTheme.typography.labelLarge, color = tokens.ember)
                        else -> Text("제출 기록됨 · 재전송 불가", style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
                    }
                }
                val pending = approvalId != null && approvals.any { it.approvalId == approvalId }
                val guidance = when (submitState) {
                    is FormSubmitState.Accepted -> if (pending) {
                        "보낸 값이 승인 카드로 올라갔습니다. 아래 승인 대기에서 결정합니다."
                    } else {
                        "승인 카드가 만들어졌습니다. 다음 스냅샷에서 나타납니다."
                    }
                    is FormSubmitState.AlreadySubmitted -> if (pending) {
                        "${submitState.message} 새 요청을 만들지 않았으며 아래 승인 대기 카드에서 결정합니다."
                    } else {
                        "${submitState.message} 새 요청을 만들지 않았으며 확인 화면에서 기존 승인 상태를 확인하세요."
                    }
                    else -> if (pending) {
                        "이미 제출된 양식입니다. 실행은 아래 승인 대기 카드에서 결정합니다."
                    } else {
                        "이미 제출된 양식입니다. 실행 승인은 확인 화면의 승인 카드에서 따로 결정합니다."
                    }
                }
                Text(guidance, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                if (approvalId != null) {
                    val openAction = remember(approvalId, onOpenApproval) { { onOpenApproval(approvalId) } }
                    SecondaryActionButton("승인 카드 열기", openAction, Modifier.fillMaxWidth(), enabled = pending)
                }
            }
        }
        if (approvals.isNotEmpty()) {
            item(key = "approvals-header", contentType = "section") { SectionLabel("확인 대기") }
            items(
                items = approvals,
                key = { "apr-" + it.approvalId },
                contentType = { "approval-panel" },
            ) { approval ->
                ApprovalPanel(
                    item = approval,
                    inbox = inbox,
                    nowMs = nowMs,
                    dispatch = dispatchInbox,
                    scope = scope,
                    estopActive = estopActive,
                    hostMode = hostMode,
                    modifier = Modifier.hidesScrollToEnd(true),
                )
            }
            if (hasAllowedBlocks) {
                item(key = "authority-note", contentType = "caption") {
                    Text(
                        "위는 봇이 그렸고 아래는 앱이 그렸습니다. 띠가 있으면 봇이 그린 화면입니다.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            }
        }
        if (qaRequests.isNotEmpty()) {
            items(
                items = qaRequests,
                key = { "qa-card-" + it.requestId },
                contentType = { "bot-qa-card" },
            ) { req ->
                BotThreadInlineQaCard(
                    request = req,
                    scope = scope,
                    isMutating = isMutatingQa,
                    onApprove = { onApproveQa(req) },
                    onDiscard = { onDiscardQa(req) },
                    onRerunPlatform = { platform -> onRerunQaPlatform(req.requestId, platform) },
                    onOpenDetail = { onOpenQaDetail(req) },
                )
            }
        }
        formStates.entries.firstOrNull { it.value is FormSubmitState.Failed }?.let { (blockId, failed) ->
            item(key = "form-err-$blockId", contentType = "notice") {
                NoticeBox("보내지 못했습니다", (failed as FormSubmitState.Failed).message, tone = NoticeTone.DANGER)
            }
        }
        if (hasProgressItems) {
            item(key = "progress-note", contentType = "caption") {
                Text(
                    "화면이 좁아 아바타는 뺐습니다. 이름과 진행 막대만으로 진행 상황을 볼 수 있습니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
        }
        items(
            items = framedBlocks,
            key = { block ->
                when (block) {
                    is GenUiGateResult.Allowed -> "gen-" + block.id
                    is GenUiGateResult.DegradedToProse -> "gen-" + block.id
                }
            },
            contentType = { block ->
                when (block) {
                    is GenUiGateResult.Allowed -> "genui-allowed"
                    is GenUiGateResult.DegradedToProse -> "genui-prose"
                }
            },
        ) { block ->
            GenUiFrame(
                result = block,
                formValues = (block as? GenUiGateResult.Allowed)
                    ?.takeIf { it.id == inlineFormId }
                    ?.let { inlineValues },
                onOpenFormSheet = onOpenFormSheet,
                onComposedReply = (block as? GenUiGateResult.Allowed)?.let(composedReply),
                modifier = Modifier.hidesScrollToEnd(
                    block is GenUiGateResult.Allowed && block.kind == GenUiAllowedKind.FORM && block.isOpen,
                ),
            )
        }
        if (timelineRows.isEmpty() && framedBlocks.isEmpty() && approvals.isEmpty() && qaRequests.isEmpty()) {
            item(key = "empty-chat", contentType = "notice") {
                if (isLoadingHistory) {
                    ConversationLoadingSkeleton()
                } else {
                    NoticeBox(
                        title = "대화를 시작해 보세요",
                        body = "아래 입력창에서 ${bot.displayName}에게 질문하거나 작업을 바로 요청할 수 있습니다.",
                    )
                }
            }
        }
        if (workflows.isNotEmpty()) {
            item(key = "workflows-section", contentType = "section") { SectionLabel("진행 중인 워크플로우") }
            items(
                items = workflows,
                key = { "wf-" + it.workflowRunId },
                contentType = { "workflow-run" },
            ) { run ->
                WorkflowRunCard(
                    run = run,
                    canResolve = BotControlPolicy.canResolveWorkflowHandoff(scope, estopActive, hostMode),
                    isBusy = run.workflowRunId in busyWorkflowRunIds,
                    scope = scope,
                    estopActive = estopActive,
                    onApprove = { handoffId -> onResolveWorkflowHandoff(run.workflowRunId, handoffId, true) },
                    onReject = { handoffId -> onResolveWorkflowHandoff(run.workflowRunId, handoffId, false) },
                    onLoadSteps = onLoadWorkflowRunSteps,
                )
            }
        }
        val canManageRoutines = BotControlPolicy.canManageRoutines(scope, estopActive, hostMode)
        val showRoutineControls = MobileScope.isMobileOwner(scope)
        if (routines.isNotEmpty() || showRoutineControls) {
            item(key = "routines-section", contentType = "section") {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    SectionLabel("예약 스케줄")
                    if (canManageRoutines) {
                        TextAction(
                            label = "+ 스케줄 추가",
                            onClick = {
                                routineEditorErrorBaseline = routineErrorSeq
                                createRoutineSessionSeq += 1
                                showCreateRoutineSheet = true
                            },
                            modifier = Modifier.testTag("bot-add-routine-button"),
                        )
                    }
                }
            }
            if (hostMode == HostMode.BOOT_HOLD) {
                item(key = "routines-boothold-notice", contentType = "notice") {
                    NoticeBox(
                        title = "재개 대기 중 예약 실행 보류",
                        body = "재부팅 뒤 재개 대기 상태에서는 예약 작업이 자동으로 실행되지 않습니다.",
                        tone = NoticeTone.WARN,
                    )
                }
            }
            if (routines.isEmpty()) {
                item(key = "routines-empty", contentType = "notice") {
                    NoticeBox(
                        title = "등록된 예약 스케줄이 없습니다",
                        body = "'+ 스케줄 추가'를 눌러 원하는 시각에 자동 실행과 딥 드릴 심화 분석을 예약하세요.",
                        tone = NoticeTone.INFO,
                    )
                }
            }
            items(
                items = routines,
                key = { "rt-" + it.routineId },
                contentType = { "routine-row" },
            ) { routine ->
                ScheduleRoutineCard(
                    routine = routine,
                    nowMs = nowMs,
                    showControls = false,
                    canToggle = false,
                    canManage = false,
                    canRunNow = false,
                    isBusy = routine.routineId in busyRoutineIds,
                    onOpenBot = { selectedRoutineKey = routine.botId to routine.routineId },
                )
            }
        }
        if (mcpInstalls.isNotEmpty() || mcpError != null) {
            item(key = "mcp-section", contentType = "section") { SectionLabel("연결된 MCP 도구") }
            if (mcpError != null) {
                item(key = "mcp-error", contentType = "notice") {
                    NoticeBox(
                        mcpErrorBannerTitle(mcpErrorSource),
                        mcpError,
                        tone = NoticeTone.DANGER,
                    )
                }
            }
            val showMcpToggle = mcpToggleAvailable && canToggleMcp
            items(
                items = mcpInstalls,
                key = { "mcp-" + it.installId },
                contentType = { "mcp-row" },
            ) { install ->
                val attached = install.isAttached(bot.botId)
                val busy = install.installId in mcpBusyInstallIds
                DsCard(modifier = Modifier.testTag("mcp-row-${install.installId}")) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                        ) {
                            Text(
                                install.titleKo,
                                style = MaterialTheme.typography.titleMedium,
                                color = if (attached) tokens.fg else tokens.fg2,
                            )
                            Text(
                                install.botStatusDetailKo(bot.botId),
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg3,
                            )
                        }
                        if (showMcpToggle) {
                            DsSwitch(
                                checked = attached,
                                onCheckedChange = { next -> onToggleMcpInstall(install.installId, next) },
                                enabled = !busy,
                            )
                        } else {
                            StatusPill(
                                text = install.attachmentLabelKo(bot.botId),
                                tone = install.attachmentTone(bot.botId),
                            )
                        }
                    }
                }
            }
            if (!showMcpToggle) {
                item(key = "mcp-readonly-hint", contentType = "notice") {
                    Text(
                        "MCP 연결은 데스크톱에서 바꿀 수 있습니다.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            }
        }
        if (integrations.isNotEmpty()) {
            item(key = "integrations-section", contentType = "section") { SectionLabel("연결된 통합 및 MCP") }
            items(
                items = integrations,
                key = { "int-" + it.id },
                contentType = { "integration-row" },
            ) { integration ->
                BotIntegrationRowCard(integration = integration)
            }
        }
        if (automations.isNotEmpty()) {
            item(key = "automations-section", contentType = "section") { SectionLabel("봇 자동화") }
            items(
                items = automations,
                key = { "auto-" + it.id },
                contentType = { "automation-row" },
            ) { automation ->
                BotAutomationRowCard(automation = automation)
            }
        }
        item(key = "diagnostics", contentType = "diagnostics") {
            val entries = remember(bot.botId, bot.slug, bot.policyEpoch, bot.activeRunId, bot.executionMode) {
                buildList {
                    add(AuthorityEntry("botId", bot.botId))
                    add(AuthorityEntry("slug", bot.slug))
                    add(AuthorityEntry("executionMode", bot.executionMode.wire))
                    add(AuthorityEntry("policyEpoch", bot.policyEpoch.toString()))
                    bot.activeRunId?.let { add(AuthorityEntry("activeRunId", it)) }
                }
            }
            CollapsibleDiagnosticsCard(entries = entries)
        }
        items(
            items = timelineRows,
            key = { it.id },
            contentType = { it.contentType },
        ) { row ->
            val isHighlightedMatch = activeSearchMatchId != null && row.id == activeSearchMatchId
            val matchShape = RoundedCornerShape(AgentFlowRadius.md)
            val rowModifier = if (isHighlightedMatch) {
                Modifier
                    .fillMaxWidth()
                    .clip(matchShape)
                    .background(tokens.hov, matchShape)
                    .border(AgentFlowBorder.hairline, tokens.ring, matchShape)
                    .padding(AgentFlowSpacing.s1u)
                    .testTag("bot-search-active-match")
            } else {
                Modifier.fillMaxWidth()
            }
            Box(modifier = rowModifier) {
                BotTimelineRowItem(
                    row = row,
                    botId = bot.botId,
                    botDisplayName = bot.displayName,
                    transcriptEntries = botTranscriptEntries,
                    onFollowUpQuote = onFollowUpQuote,
                    onToast = onToast,
                )
            }
        }
        if (workingCard != null) {
            item(key = "bot-working-card", contentType = "working-card") {
                WorkingCard(
                    model = workingCard,
                    onStop = null,
                    onRetry = onRetryWorking,
                )
            }
        }
    }
    val manageBlockedReason = scheduleManageBlockedReason(scope, estopActive, hostMode)
    val canManageBotRoutines = BotControlPolicy.canManageRoutines(scope, estopActive, hostMode)
    val canRunBotRoutineNow = BotControlPolicy.canRunRoutineNow(scope, estopActive, hostMode)
    selectedRoutine?.takeIf {
        editingRoutineSnapshot == null &&
            pendingRunRoutine == null &&
            pendingPauseRoutine == null &&
            deletingRoutine == null
    }?.let { routine ->
        val canToggle = BotControlPolicy.canToggleRoutine(
            scope = scope,
            estopActive = estopActive,
            hostMode = hostMode,
            currentlyPaused = routine.paused,
        )
        RoutineDetailSheet(
            routine = routine,
            defaultTimezone = deviceTimezone,
            nowMs = nowMs,
            canToggle = canToggle,
            canManage = canManageBotRoutines,
            canRunNow = canRunBotRoutineNow,
            canPreview = MobileScope.isMobileOwner(scope),
            isBusy = routine.routineId in busyRoutineIds,
            blockedReason = routineToggleBlockedReason(
                scope = scope,
                estopActive = estopActive,
                hostMode = hostMode,
                currentlyPaused = routine.paused,
            ),
            errorMessage = routineErrorMessage?.takeIf { routineErrorRoutineId == routine.routineId },
            previewState = schedulePreviewState,
            onRequestPreview = onRequestSchedulePreview,
            onClearPreview = onClearSchedulePreview,
            onSwitchTimezoneRule = { nextRule ->
                val switchingToLocal = nextRule == "local"
                val canonicalTz = SchedulePreview.normalizeTimezone(routine.timezone)
                if (!switchingToLocal || SchedulePreview.isValidIanaTimezone(canonicalTz)) {
                    onUpdateRoutine(
                        routine.routineId,
                        RoutineWriteSpec(
                            title = routine.title,
                            promptMd = routine.promptMd.orEmpty(),
                            timezone = if (switchingToLocal) canonicalTz else "",
                            timezoneRule = nextRule,
                            includePaused = false,
                            includeSchedule = false,
                            includeTimezone = switchingToLocal,
                            includeTimezoneRule = true,
                            includeDeepDrill = false,
                            includeMetadata = false,
                        ),
                    ) {}
                }
            },
            onOpenBot = { selectedRoutineKey = null },
            onToggle = {
                if (routine.paused) {
                    onToggleRoutinePaused(routine.routineId, false)
                } else {
                    pendingPauseRoutineKey = routine.botId to routine.routineId
                }
            },
            onEdit = {
                routineEditorErrorBaseline = routineErrorSeq
                editRoutineSessionSeq += 1
                editingRoutineSnapshot = routine
            },
            onRunNow = { pendingRunRoutineKey = routine.botId to routine.routineId },
            onDelete = { deletingRoutineKey = routine.botId to routine.routineId },
            onDismiss = { selectedRoutineKey = null },
        )
    }
    if (showCreateRoutineSheet && bot != null) {
        val visibleEditorError = routineErrorMessage?.takeIf { routineErrorSeq > routineEditorErrorBaseline }
        RoutineEditorSheet(
            titleLabel = "새 일정 만들기",
            bots = persistentListOf(bot),
            initialBotId = bot.botId,
            lockBot = true,
            initialRoutine = null,
            isSaving = isSavingRoutine,
            defaultTimezone = deviceTimezone,
            nowMs = nowMs,
            canManage = canManageBotRoutines,
            canPreview = MobileScope.isMobileOwner(scope),
            previewState = schedulePreviewState,
            onRequestPreview = onRequestSchedulePreview,
            onClearPreview = onClearSchedulePreview,
            permissionMessage = manageBlockedReason,
            errorMessage = visibleEditorError,
            sessionKey = "bot-create-$createRoutineSessionSeq-${bot.botId}",
            onDismiss = {
                onClearSchedulePreview()
                showCreateRoutineSheet = false
            },
            onSubmit = { _, spec ->
                onCreateRoutine(
                    spec.copy(
                        paused = true,
                        timezoneRule = "local",
                        includeTimezoneRule = true,
                    ),
                ) {
                    onClearSchedulePreview()
                    showCreateRoutineSheet = false
                }
            },
        )
    }
    editingRoutineSnapshot?.let { routine ->
        if (bot != null) {
            val visibleEditorError = routineErrorMessage?.takeIf { routineErrorSeq > routineEditorErrorBaseline }
            RoutineEditorSheet(
                titleLabel = "일정 편집",
                bots = persistentListOf(bot),
                initialBotId = routine.botId,
                lockBot = true,
                initialRoutine = routine,
                isSaving = isSavingRoutine,
                defaultTimezone = deviceTimezone,
                nowMs = nowMs,
                canManage = canManageBotRoutines,
                canPreview = MobileScope.isMobileOwner(scope),
                previewState = schedulePreviewState,
                onRequestPreview = onRequestSchedulePreview,
                onClearPreview = onClearSchedulePreview,
                permissionMessage = manageBlockedReason,
                errorMessage = visibleEditorError,
                sessionKey = "bot-edit-$editRoutineSessionSeq-${routine.botId}-${routine.routineId}",
                onDismiss = {
                    onClearSchedulePreview()
                    editingRoutineSnapshot = null
                },
                onSubmit = { _, spec ->
                    onUpdateRoutine(routine.routineId, spec.copy(includePaused = false)) {
                        onClearSchedulePreview()
                        editingRoutineSnapshot = null
                    }
                },
            )
        }
    }
    pendingPauseRoutine?.let { target ->
        val spec = NaraAlertSpec(
            title = "이 일정 일시정지",
            body = "'${target.title}' 일정에만 적용합니다. 이미 시작한 실행과 다른 봇·일정의 상태는 바뀌지 않습니다.",
            confirmLabel = "일시정지",
            cancelLabel = "취소",
            onConfirm = {
                onToggleRoutinePaused(target.routineId, true)
                pendingPauseRoutineKey = null
            },
            onDismiss = { pendingPauseRoutineKey = null },
        )
        NaraAlert(spec = spec, onConfirm = spec.onConfirm, onDismiss = spec.onDismiss)
    }
    deletingRoutine?.let { target ->
        val spec = NaraAlertSpec(
            title = "스케줄을 삭제할까요?",
            body = "'${target.title}' 스케줄을 삭제합니다. 다른 봇과 일정에는 영향을 주지 않습니다.",
            confirmLabel = "삭제",
            cancelLabel = "취소",
            onConfirm = {
                val closeDetail = {
                    if (selectedRoutineKey == (target.botId to target.routineId)) {
                        selectedRoutineKey = null
                    }
                }
                deletingRoutineKey = null
                if (onDeleteRoutineWithDone != null) {
                    onDeleteRoutineWithDone(target.routineId, closeDetail)
                } else {
                    onDeleteRoutine(target.routineId)
                    closeDetail()
                }
            },
            onDismiss = { deletingRoutineKey = null },
        )
        NaraAlert(spec = spec, onConfirm = spec.onConfirm, onDismiss = spec.onDismiss)
    }
    pendingRunRoutine?.let { target ->
        RoutinePreRunNoticeDialog(
            routine = target,
            onConfirm = {
                onRunRoutineNow(target.routineId)
                pendingRunRoutineKey = null
            },
            onDismiss = { pendingRunRoutineKey = null },
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun BotThreadHeader(
    bot: BotSummary,
    connection: ConversationConnection,
) {
    val tokens = AgentFlowTokens.colors
    val hasRole = bot.role.isNotBlank()
    val showConnection = connection != ConversationConnection.CONNECTED
    if (!hasRole && !showConnection) return
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        if (hasRole) {
            Text(
                text = bot.role,
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
            )
        }
        if (showConnection) {
            ConversationConnectionLine(connection)
        }
    }
}

@Composable
internal fun WorkflowRunCard(
    run: WorkflowRunSummary,
    canResolve: Boolean,
    isBusy: Boolean,
    scope: String,
    estopActive: Boolean,
    onApprove: (String) -> Unit,
    onReject: (String) -> Unit,
    onLoadSteps: (suspend (String) -> Result<com.agentflow.mobile.core.model.WorkflowRunStepsDetail>)? = null,
    initialExpanded: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    val needsOwner = run.status.requiresOwnerAction
    val barShape = RoundedCornerShape(AgentFlowRadius.pill)
    var replayExpanded by remember(run.workflowRunId) { mutableStateOf(initialExpanded) }
    var replayLoading by remember(run.workflowRunId) { mutableStateOf(false) }
    var replayError by remember(run.workflowRunId) { mutableStateOf<String?>(null) }
    var loadedDetail by remember(run.workflowRunId) { mutableStateOf<com.agentflow.mobile.core.model.WorkflowRunStepsDetail?>(null) }
    var loadedSyncKey by remember(run.workflowRunId) { mutableStateOf<String?>(null) }
    var reloadNonce by remember(run.workflowRunId) { mutableStateOf(0) }
    val runSyncKey = remember(
        run.workflowRunId,
        run.status,
        run.completedSteps,
        run.currentStepIndex,
        run.updatedAtEpochMs,
        run.pendingHandoff?.handoffId,
        run.pendingHandoff?.state,
    ) {
        "${run.workflowRunId}:${run.status.name}:${run.completedSteps}:${run.currentStepIndex}:${run.updatedAtEpochMs}:${run.pendingHandoff?.handoffId.orEmpty()}:${run.pendingHandoff?.state.orEmpty()}"
    }
    val currentOnLoadSteps by rememberUpdatedState(onLoadSteps)
    val hasLoadSteps = onLoadSteps != null
    LaunchedEffect(replayExpanded, runSyncKey, reloadNonce, hasLoadSteps) {
        val loader = currentOnLoadSteps
        if (!replayExpanded || loader == null) return@LaunchedEffect
        if (loadedSyncKey == runSyncKey && loadedDetail != null) return@LaunchedEffect
        replayLoading = true
        replayError = null
        loader(run.workflowRunId)
            .onSuccess { detail ->
                loadedDetail = detail
                loadedSyncKey = runSyncKey
                replayError = null
            }
            .onFailure { err ->
                replayError = err.message ?: "실행 단계를 불러오지 못했습니다."
            }
        replayLoading = false
    }
    val activeSnapshot = loadedDetail?.snapshot ?: run.snapshot
    val activeSteps = loadedDetail?.steps ?: run.steps
    NaraAskCard(modifier = Modifier.hidesScrollToEnd(needsOwner).testTag("workflow-run-card-${run.workflowRunId}")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                Text(run.displayTitle, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                Text(
                    "${run.runVersionLabel} · ${run.completedSteps} / ${run.stepCount} 단계",
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg3,
                    modifier = Modifier.testTag("workflow-run-meta-${run.workflowRunId}"),
                )
            }
            StatusPill(workflowRunProgressLabel(run), run.status.tone)
        }
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(AgentFlowSpacing.s1_5u)
                .clip(barShape)
                .background(tokens.sunk, barShape)
                .border(AgentFlowBorder.hairline, tokens.line, barShape),
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth(run.progressFraction.coerceAtLeast(0.04f))
                    .height(AgentFlowSpacing.s1_5u)
                    .background(tokens.toneColor(run.status.tone), barShape),
            )
        }
        if (onLoadSteps != null || activeSnapshot != null || activeSteps.isNotEmpty()) {
            SecondaryActionButton(
                label = if (replayExpanded) "단계 접기" else "실행 상세 보기",
                onClick = {
                    val nextOpen = !replayExpanded
                    replayExpanded = nextOpen
                    if (nextOpen && replayError != null) {
                        reloadNonce += 1
                    }
                },
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("workflow-run-replay-toggle-${run.workflowRunId}"),
            )
            if (replayExpanded) {
                WorkflowRunReplaySection(
                    run = run,
                    snapshot = activeSnapshot,
                    steps = activeSteps,
                    loading = replayLoading,
                    errorMessage = replayError,
                )
            }
        }
        val handoff = run.pendingHandoff
        if (needsOwner && handoff != null) {
            if (handoff.questionOrGoal.isNotBlank()) {
                Text(
                    text = handoff.questionOrGoal,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
            }
            if (!canResolve) {
                val blockedReason = when {
                    estopActive -> "전체 봇 멈춤 중에는 승인·거절할 수 없습니다."
                    !MobileScope.isMobileOwner(scope) -> "보기만 권한에서는 승인·거절할 수 없습니다."
                    else -> "현재 호스트 상태에서는 처리할 수 없습니다."
                }
                Text(blockedReason, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
            } else {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                ) {
                    PrimaryActionButton(
                        label = "승인",
                        onClick = { onApprove(handoff.handoffId) },
                        enabled = !isBusy,
                        modifier = Modifier.fillMaxWidth(),
                        icon = DsIcons.Check,
                    )
                    SecondaryActionButton(
                        label = "거절",
                        onClick = { onReject(handoff.handoffId) },
                        enabled = !isBusy,
                        modifier = Modifier.fillMaxWidth(),
                        icon = DsIcons.Close,
                    )
                }
            }
        }
    }
}

internal fun isBotWorkingCardStoppable(
    workingCard: WorkingCardModel?,
    isTurnActive: Boolean,
): Boolean = when (workingCard?.status) {
    WorkingStatus.RUNNING -> !workingCard.isWaiting
    WorkingStatus.LATE -> true
    WorkingStatus.STOPPED, WorkingStatus.FAILED, WorkingStatus.DONE -> false
    null -> isTurnActive
}

internal fun buildBotWorkingCardModel(
    bot: BotSummary,
    stream: AgUiStreamState,
    nowMs: Long,
    runStartedAtMs: Long,
): WorkingCardModel? {
    val hasRunActivity = stream.isRunning ||
        stream.lastOutcome != null ||
        stream.lastError != null ||
        stream.activeSteps.isNotEmpty() ||
        stream.completedSteps.isNotEmpty() ||
        stream.toolCalls.isNotEmpty() ||
        !stream.liveProgressLabel.isNullOrBlank() ||
        bot.cardState == CardState.WORKING ||
        bot.activeRunSummary.isNotBlank()
    if (!hasRunActivity) return null

    val streamingMsg = stream.messages.lastOrNull { !it.completed && it.role == AgUiRole.ASSISTANT }
    val streamingText = streamingMsg?.content?.takeIf { it.isNotBlank() }
    val isFailed = stream.lastError != null || bot.cardState == CardState.BLOCKED
    val isDone = !isFailed && !stream.isRunning && stream.lastOutcome != null && bot.cardState != CardState.WORKING
    val isStopped = !isFailed && !isDone && bot.isPaused
    val silentMs = if (stream.lastEventTimestamp > 0L) (nowMs - stream.lastEventTimestamp).coerceAtLeast(0L) else 0L
    val isLate = !isFailed && !isDone && !isStopped && silentMs >= WORKING_LATE_THRESHOLD_MS

    val status = when {
        isFailed -> WorkingStatus.FAILED
        isStopped -> WorkingStatus.STOPPED
        isDone -> WorkingStatus.DONE
        isLate -> WorkingStatus.LATE
        else -> WorkingStatus.RUNNING
    }

    val steps = buildList {
        stream.completedSteps.forEachIndexed { idx, name ->
            add(
                WorkingStep(
                    id = "done-step-$idx-$name",
                    kind = inferWorkingStepKind(name),
                    label = WorkingCopy.sanitizeStepLabel(name),
                    state = WorkingStepState.DONE,
                ),
            )
        }
        stream.toolCalls.forEach { call ->
            val kind = inferWorkingStepKind(call.toolCallName)
            val stepState = when {
                call.completed -> WorkingStepState.DONE
                status == WorkingStatus.STOPPED -> WorkingStepState.SKIPPED
                status == WorkingStatus.FAILED -> WorkingStepState.FAILED
                else -> WorkingStepState.RUNNING
            }
            val label = formatToolCallStepLabel(call.toolCallName, stepState)
            val detail = call.argsBuffer
                .takeIf { it.isNotBlank() }
                ?.let(TextFidelity::preserveTranscriptBlock)
                ?: call.resultContent
                    ?.takeIf { it.isNotBlank() }
                    ?.let(TextFidelity::preserveTranscriptBlock)
                    .orEmpty()
            add(
                WorkingStep(
                    id = "tool-${call.toolCallId}",
                    kind = kind,
                    label = label,
                    detail = detail,
                    state = stepState,
                ),
            )
        }
        stream.activeSteps.forEachIndexed { idx, name ->
            add(
                WorkingStep(
                    id = "active-step-$idx-$name",
                    kind = inferWorkingStepKind(name),
                    label = WorkingCopy.sanitizeStepLabel(name),
                    state = if (status == WorkingStatus.STOPPED) WorkingStepState.SKIPPED else WorkingStepState.RUNNING,
                ),
            )
        }
        if (isEmpty() && bot.activeRunSummary.isNotBlank()) {
            add(
                WorkingStep(
                    id = "summary-step",
                    kind = inferWorkingStepKind(bot.activeRunSummary),
                    label = WorkingCopy.sanitizeStepLabel(bot.activeRunSummary),
                    state = when (status) {
                        WorkingStatus.DONE -> WorkingStepState.DONE
                        WorkingStatus.STOPPED -> WorkingStepState.SKIPPED
                        WorkingStatus.FAILED -> WorkingStepState.FAILED
                        WorkingStatus.RUNNING, WorkingStatus.LATE -> WorkingStepState.RUNNING
                    },
                ),
            )
        }
        if (isEmpty() && status != WorkingStatus.DONE) {
            add(
                WorkingStep(
                    id = "thinking-default",
                    kind = WorkingStepKind.THINKING,
                    label = WorkingCopy.STEP_DEFAULT_THINKING,
                    state = if (status == WorkingStatus.STOPPED) WorkingStepState.SKIPPED else WorkingStepState.RUNNING,
                ),
            )
        }
    }

    val stage = when {
        status == WorkingStatus.DONE -> WorkingStage.DONE
        !streamingText.isNullOrBlank() -> WorkingStage.WRITING
        stream.toolCalls.isNotEmpty() || stream.activeSteps.isNotEmpty() || bot.activeRunSummary.isNotBlank() ->
            WorkingStage.USING_TOOL
        else -> WorkingStage.THINKING
    }

    val commandCount = steps.count { it.kind == WorkingStepKind.COMMAND }
    val fileCount = steps.count { it.kind == WorkingStepKind.FILE_READ }
    val fullCommand = stream.toolCalls
        .lastOrNull { it.argsBuffer.isNotBlank() }
        ?.argsBuffer
        ?.let(TextFidelity::preserveTranscriptBlock)
    val note = when (status) {
        WorkingStatus.LATE -> WorkingCopy.lateNote((silentMs / 1000L).coerceAtLeast(WORKING_LATE_THRESHOLD_MS / 1000L))
        WorkingStatus.FAILED -> WorkingNote(
            kind = WorkingNoteKind.BAD,
            leadBold = "실행이 멈췄습니다.",
            body = stream.lastError?.takeIf { it.isNotBlank() } ?: "명령 또는 도구 실행을 완료하지 못했습니다.",
        )
        WorkingStatus.STOPPED -> WorkingNote(
            kind = WorkingNoteKind.INFO,
            leadBold = "",
            body = "진행을 멈췄습니다. 여기까지 한 내용은 그대로 남습니다.",
        )
        else -> null
    }

    val liveHeartbeatLabel = stream.liveProgressLabel
        ?.takeIf { status == WorkingStatus.RUNNING }
        ?.let { WorkingCopy.sanitizeStepLabel(it, fallback = "") }
        ?.takeIf { it.isNotBlank() }

    val elapsedMs = (nowMs - runStartedAtMs).coerceAtLeast(0L)
    return WorkingCardModel(
        id = "working-${bot.botId}-${stream.activeRunId ?: bot.activeRunId ?: "turn"}",
        bot = WorkingBotSubject.fromSeed(bot.displayName, bot.identitySeed),
        plain = false,
        stage = stage,
        status = status,
        elapsedMs = elapsedMs,
        steps = steps,
        streamingText = streamingText,
        note = note,
        doneSummary = if (status == WorkingStatus.DONE) WorkingCopy.doneSummary(commandCount, fileCount) else null,
        details = if (fullCommand != null) WorkingDetails(fullCommand = fullCommand) else null,
        liveHeartbeatLabel = liveHeartbeatLabel,
    )
}

internal fun buildRoomWorkingItems(
    room: RoomSummary,
    bots: List<ThreadBot>,
): List<WorkingCardModel> {
    if (room.chainStatus != "running") return emptyList()
    val botsById = bots.associateBy { it.botId }
    val participating = if (room.members.isNotEmpty()) {
        room.members.mapNotNull { botsById[it] }
    } else {
        bots.take(room.memberCount.coerceAtLeast(1))
    }
    if (participating.isEmpty()) return emptyList()
    return participating.mapIndexed { index, bot ->
        val isActive = bot.cardState == CardState.WORKING
        val isDone = bot.cardState == CardState.READY_TO_MERGE || bot.cardState == CardState.MERGED
        val isFailed = bot.cardState == CardState.BLOCKED
        val isWaiting = !isActive && !isDone && !isFailed
        val status = when {
            isFailed -> WorkingStatus.FAILED
            isDone -> WorkingStatus.DONE
            else -> WorkingStatus.RUNNING
        }
        val stage = when {
            isDone -> WorkingStage.DONE
            isWaiting -> WorkingStage.WAITING
            else -> WorkingStage.USING_TOOL
        }
        val stepLabel = WorkingCopy.sanitizeStepLabel(
            bot.subtitle,
            fallback = if (isWaiting) "차례를 기다리는 중" else "${room.turnSeq}/${room.maxHops}단계 실행 중",
        )
        WorkingCardModel(
            id = "room-${room.roomId}-${bot.botId}",
            bot = WorkingBotSubject.fromSeed(bot.displayName, bot.identitySeed),
            plain = false,
            stage = stage,
            status = status,
            elapsedMs = ((index + 1) * 1_000L),
            steps = if (isDone || isWaiting) {
                emptyList()
            } else {
                listOf(
                    WorkingStep(
                        id = "room-step-${bot.botId}",
                        kind = WorkingStepKind.GENERIC,
                        label = stepLabel,
                        state = if (isFailed) WorkingStepState.FAILED else WorkingStepState.RUNNING,
                    ),
                )
            },
            doneSummary = if (isDone) WorkingCopy.STATUS_DONE else null,
            isWaiting = isWaiting,
        )
    }
}

private fun inferWorkingStepKind(name: String): WorkingStepKind {
    val lower = name.lowercase()
    return when {
        listOf("read", "file", "grep", "search", "파일", "읽").any { lower.contains(it) } -> WorkingStepKind.FILE_READ
        listOf("bash", "shell", "exec", "cmd", "run", "command", "명령", "실행").any { lower.contains(it) } ->
            WorkingStepKind.COMMAND
        listOf("think", "plan", "reason", "생각", "고르").any { lower.contains(it) } -> WorkingStepKind.THINKING
        else -> WorkingStepKind.GENERIC
    }
}

private fun formatToolCallStepLabel(toolCallName: String, state: WorkingStepState): String {
    val cleanName = WorkingCopy.sanitizeStepLabel(toolCallName, fallback = "도구 실행")
    val suffix = when (state) {
        WorkingStepState.RUNNING -> "실행 중"
        WorkingStepState.DONE -> "완료"
        WorkingStepState.SKIPPED -> "건너뜀"
        WorkingStepState.FAILED -> "실패"
    }
    return "$cleanName · $suffix"
}

@Composable
private fun InlineGenUiSubmitBar(
    inlineForm: GenUiGateResult.Allowed,
    inlineValues: Map<String, String>,
    formState: FormSubmitState,
    lockReason: ProjectSessionComposerLockReason?,
    onSubmit: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.s1)
            .border(AgentFlowBorder.hairline, tokens.line)
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Text("보내면 승인 카드로 올라갑니다", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        GenUiSubmitAction(
            form = inlineForm,
            values = inlineValues,
            formState = formState,
            lockReason = lockReason,
            onSubmit = onSubmit,
        )
    }
}

@Composable
internal fun GenUiSubmitAction(
    form: GenUiGateResult.Allowed,
    values: Map<String, String>,
    formState: FormSubmitState,
    lockReason: ProjectSessionComposerLockReason?,
    onSubmit: () -> Unit,
) {
    val label = form.submitLabel ?: "보내기"
    val phase = when (formState) {
        FormSubmitState.Submitting -> ButtonPhase.SUBMITTING
        is FormSubmitState.Accepted -> ButtonPhase.WAITING_SNAPSHOT
        else -> ButtonPhase.IDLE
    }
    when {
        phase != ButtonPhase.IDLE ->
            PhasedActionButton(label = label, phase = phase, onClick = {}, modifier = Modifier.fillMaxWidth())
        lockReason != null -> {
            PrimaryActionButton(label, {}, Modifier.fillMaxWidth(), enabled = false)
            ComposerLockNotice(lockReason, Modifier.testTag("genui-lock-notice"))
        }
        else -> PrimaryActionButton(
            label = label,
            onClick = onSubmit,
            modifier = Modifier.fillMaxWidth(),
            enabled = GenUiLayout.missingRequired(form.payload.fields, values).isEmpty(),
        )
    }
}

@Composable
private fun ComposerLockNotice(reason: ProjectSessionComposerLockReason, modifier: Modifier = Modifier) {
    Text(
        text = projectSessionLockNoticeText(reason),
        style = MaterialTheme.typography.bodySmall,
        color = AgentFlowTokens.colors.fg3,
        modifier = modifier.fillMaxWidth().padding(horizontal = AgentFlowSpacing.s2u),
    )
}

@Composable
private fun BotTimelineRowItem(
    row: BotThreadTimelineRow,
    botId: String,
    botDisplayName: String,
    transcriptEntries: List<NaraTranscriptEntry>,
    onFollowUpQuote: ((String) -> Unit)?,
    onToast: ((ok: Boolean, message: String) -> Unit)?,
) {
    val tokens = AgentFlowTokens.colors
    when (row) {
        is BotThreadTimelineRow.Chat -> BotChatMessageItem(
            message = row.message,
            botId = botId,
            botDisplayName = botDisplayName,
            transcriptEntries = transcriptEntries,
            onFollowUpQuote = onFollowUpQuote,
            onToast = onToast,
        )
        is BotThreadTimelineRow.StreamMessage -> BotProseCard(
            text = row.content,
            headerLabel = "$botDisplayName 봇이 쓴 글 (참고용, 판단 근거 아님)",
            showCopyButton = false,
        )
        is BotThreadTimelineRow.ToolCall -> DsCard(contentPadding = 12) {
            Text(
                "${row.toolCallName} · ${if (row.completed) "완료" else "실행 중"}",
                style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg2,
            )
        }
    }
}

@Composable
private fun BotChatMessageItem(
    message: BotChatMessage,
    botId: String,
    botDisplayName: String,
    transcriptEntries: List<NaraTranscriptEntry>,
    onFollowUpQuote: ((String) -> Unit)?,
    onToast: ((ok: Boolean, message: String) -> Unit)?,
) {
    val tokens = AgentFlowTokens.colors
    when (message.role) {
        BotChatRole.USER -> {
            val bubbleShape = RoundedCornerShape(AgentFlowRadius.lg)
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End,
                ) {
                    Box(
                        modifier = Modifier
                            .widthIn(max = AgentFlowConversationMetrics.userBubbleMaxWidth)
                            .clip(bubbleShape)
                            .background(tokens.s2, bubbleShape)
                            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u),
                    ) {
                        SelectionContainer {
                            Text(
                                text = message.content,
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg,
                            )
                        }
                    }
                }
                if (message.content.isNotBlank()) {
                    SentMessageCopyButton(
                        text = message.content,
                        messageId = message.messageId,
                        onCopyResult = { ok, msg -> onToast?.invoke(ok, msg) },
                    )
                }
            }
        }
        BotChatRole.TOOL -> {
            DsCard(contentPadding = 12) {
                SelectionContainer {
                    Text(
                        text = message.content,
                        style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg2,
                    )
                }
                BotToolActivityStrip(activities = message.toolEvents)
            }
        }
        BotChatRole.SYSTEM -> {
            NoticeBox(title = "안내", body = message.content)
        }
        BotChatRole.ASSISTANT -> {
            val clipboard = LocalClipboard.current
            val copyScope = rememberCoroutineScope()
            val selectionController = rememberNaraSelectionController()
            val notifyToast: (Boolean, String) -> Unit = { ok, msg -> onToast?.invoke(ok, msg) }
            val menuGroups = if (message.content.isNotBlank()) {
                buildList {
                    if (onFollowUpQuote != null) {
                        add(
                            NaraAnswerMenuGroup(
                                title = "이어서 하기",
                                items = listOf(
                                    NaraAnswerMenuItem(
                                        id = "msg-quote",
                                        label = "이 답변으로 이어 묻기",
                                        onClick = {
                                            if (selectionController.hasActiveSelection) {
                                                selectionController.captureSelectedText { selected ->
                                                    selectionController.hide()
                                                    onFollowUpQuote(selected)
                                                    notifyToast(true, NaraMessageActionCopy.QUOTE_SELECTED_TOAST)
                                                }
                                            } else {
                                                onFollowUpQuote(message.content)
                                                notifyToast(true, NaraMessageActionCopy.QUOTE_FULL_TOAST)
                                            }
                                        },
                                    ),
                                ),
                            ),
                        )
                    }
                    val entries = transcriptEntries.ifEmpty {
                        listOf(
                            NaraTranscriptEntry(
                                role = "assistant",
                                speaker = botDisplayName.ifBlank { "봇" },
                                text = message.content,
                            ),
                        )
                    }
                    add(
                        NaraAnswerMenuGroup(
                            title = "복사하기",
                            items = listOf(
                                NaraAnswerMenuItem(
                                    id = "msg-sel",
                                    label = "선택 영역 복사",
                                    enabled = selectionController.hasActiveSelection,
                                    onClick = {
                                        selectionController.copySelectedText()
                                        selectionController.hide()
                                    },
                                ),
                                NaraAnswerMenuItem(
                                    id = "msg-copy",
                                    label = "답변 복사",
                                    onClick = {
                                        copyScope.launch {
                                            copyTextHonestly(clipboard, message.content, notifyToast)
                                        }
                                    },
                                ),
                                NaraAnswerMenuItem(
                                    id = "msg-md",
                                    label = "대화 전체 · Markdown",
                                    onClick = {
                                        copyScope.launch {
                                            copyTextHonestly(clipboard, formatTranscriptMarkdown(entries), notifyToast)
                                        }
                                    },
                                ),
                                NaraAnswerMenuItem(
                                    id = "msg-json",
                                    label = "대화 전체 · JSON",
                                    onClick = {
                                        copyScope.launch {
                                            copyTextHonestly(clipboard, formatTranscriptJson(entries), notifyToast)
                                        }
                                    },
                                ),
                            ),
                        ),
                    )
                    if (botId.isNotBlank()) {
                        add(
                            NaraAnswerMenuGroup(
                                title = "봇",
                                items = listOf(
                                    NaraAnswerMenuItem(
                                        id = "msg-bot-id",
                                        label = "봇 ID 복사",
                                        onClick = {
                                            copyScope.launch {
                                                copyTextHonestly(clipboard, botId, notifyToast)
                                            }
                                        },
                                    ),
                                ),
                            ),
                        )
                    }
                }
            } else {
                emptyList()
            }
            NaraAnswerActionSurface(
                messageId = message.messageId,
                groups = menuGroups,
                selectionActive = selectionController.hasActiveSelection,
                onMenuOpened = { selectionController.snapshotSelection() },
                onMenuClosed = { selectionController.clearMenuSnapshot() },
            ) {
                NaraSelectionQuoteScope(
                    controller = selectionController,
                    onQuoteSelected = onFollowUpQuote?.let { quote ->
                        { selected ->
                            quote(selected)
                            notifyToast(true, NaraMessageActionCopy.QUOTE_SELECTED_TOAST)
                        }
                    },
                    onSideChatSelected = null,
                    onCopyResult = notifyToast,
                ) {
                    BotProseCard(
                        text = message.content,
                        headerLabel = "$botDisplayName 봇이 쓴 글 (참고용, 판단 근거 아님)",
                        showCopyButton = false,
                        wrapSelection = false,
                        footer = if (message.toolEvents.isNotEmpty()) {
                            { BotToolActivityStrip(activities = message.toolEvents) }
                        } else {
                            null
                        },
                    )
                }
            }
        }
    }
}

internal fun botComposerLockReason(grantedScope: String?): ProjectSessionComposerLockReason? = when {
    grantedScope.isNullOrBlank() -> ProjectSessionComposerLockReason.SYNCING
    MobileScope.isMobileOwner(grantedScope) -> null
    else -> ProjectSessionComposerLockReason.READ_ONLY
}

private fun genUiLockReason(hold: GenUiHold, form: GenUiGateResult.Allowed): ProjectSessionComposerLockReason? =
    ProjectSessionComposerLockReason.SYNCING.takeIf { hold.covers(form.blockId) }

@Composable
private fun BotChatComposerSlot(
    connection: ConversationConnection,
    onReconnect: () -> Unit,
    conversationId: String?,
    botId: String,
    botModel: String?,
    lockReason: ProjectSessionComposerLockReason?,
    canSelectModel: Boolean,
    canAttach: Boolean,
    onLoadModels: suspend (String) -> Result<List<ChatModelOption>>,
    onSelectModel: (ChatModelOption?) -> Unit,
    onRefreshModels: (suspend (List<String>, Map<String, String>) -> List<Pair<String, String?>>)? = null,
    composerStateFlow: StateFlow<BotChatComposerState>,
    placeholder: String,
    onEdit: (String) -> Unit,
    onAddAttachment: (com.agentflow.mobile.core.model.ChatAttachmentDraft) -> Unit,
    onRemoveAttachment: (String) -> Unit,
    onAttachmentError: (String) -> Unit,
    onToggleDeepDrill: () -> Unit = {},
    onSend: () -> Unit,
    isRunning: Boolean = false,
    isStopping: Boolean = false,
    onStop: (() -> Unit)? = null,
) {
    val composer by composerStateFlow.collectAsStateWithLifecycle()
    val disconnected = connection == ConversationConnection.DISCONNECTED
    val connected = connection == ConversationConnection.CONNECTED
    val enabled = lockReason == null
    val canSend = connected &&
        (composer.input.isNotBlank() || composer.attachments.isNotEmpty()) &&
        !composer.isSending
    val directoryTarget = if (enabled && canSelectModel && canAttach) {
        botId.trim().takeIf { it.isNotEmpty() }?.let { ComposerDirectoryTarget.Bot(it) }
    } else {
        null
    }
    var showAttachmentSheet by remember(botId, enabled) { mutableStateOf(false) }
    val picker = com.agentflow.mobile.ui.components.rememberChatAttachmentPicker(
        onAttachmentReady = { if (enabled) onAddAttachment(it) },
        onError = onAttachmentError,
    )
    Column(modifier = Modifier.fillMaxWidth()) {
        if (disconnected) {
            ConversationDisconnectedNote(
                hasDraft = composer.input.isNotBlank() || composer.attachments.isNotEmpty(),
                isReconnecting = false,
                onReconnect = onReconnect,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
            )
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            FilterPill(
                label = if (composer.deepDrill) "딥 드릴 ON" else "딥 드릴",
                selected = composer.deepDrill,
                enabled = enabled,
                onClick = onToggleDeepDrill,
            )
        }
        UnifiedChatComposer(
        value = composer.input,
        placeholder = placeholder,
        canSend = canSend,
        isSending = composer.isSending,
        onEdit = onEdit,
        onSend = { if (connected) onSend() },
        enabled = enabled,
        isRunning = isRunning,
        isStopping = isStopping,
        onStop = onStop,
        onOpenPlus = if (canAttach) {
            { showAttachmentSheet = true }
        } else {
            null
        },
        onPickPhoto = if (canAttach) picker.launchPhotoPicker else null,
        modelTargetId = botId,
        usageSessionId = "bot:$botId",
        voiceContext = listOf(conversationId),
        currentModel = botModel,
        selectedModel = composer.selectedModel,
        showModelPicker = canSelectModel || !enabled,
        modelEnabled = enabled && canSelectModel && !composer.isSending && botId.isNotBlank(),
        onLoadModels = onLoadModels,
        onSelectModel = { if (enabled) onSelectModel(it) },
        onRefreshModels = onRefreshModels.takeIf { enabled && canSelectModel },
        permission = ServerRunPermission,
        attachments = composer.attachments,
        onRemoveAttachment = onRemoveAttachment,
            errorBanner = composer.errorMessage?.let { error ->
                {
                    NoticeBox("메시지를 보내지 못했습니다", error, tone = NoticeTone.DANGER)
                }
            },
            footerSlot = lockReason?.let { reason ->
                { ComposerLockNotice(reason) }
            },
            directoryTarget = directoryTarget,
        )
    }
    if (showAttachmentSheet) {
        com.agentflow.mobile.ui.components.ChatAttachmentSheet(
            onDismiss = { showAttachmentSheet = false },
            onTakePhoto = picker.launchCamera,
            onPickPhoto = picker.launchPhotoPicker,
            onPickFile = picker.launchFilePicker,
        )
    }
}

@Composable
private fun BotThreadInlineQaCard(
    request: QaRequest,
    scope: String,
    isMutating: Boolean,
    onApprove: () -> Unit,
    onDiscard: () -> Unit,
    onRerunPlatform: (QaPlatform) -> Unit,
    onOpenDetail: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val deviceSummary = request.requiredPlatforms.joinToString(" · ") { platform ->
        request.latestAttempt(platform)?.result?.deviceName?.takeIf { it.isNotBlank() }
            ?: when (platform) {
                QaPlatform.ANDROID -> "Pixel 7 AVD"
                QaPlatform.IOS -> "iPhone 16 Sim"
            }
    }
    Column(
        modifier = Modifier.hidesScrollToEnd(request.state == QaRequestState.DRAFT && !request.isDiscarded),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        DsCard {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(DsIcons.Shield, contentDescription = null, tint = tokens.fg3, modifier = Modifier.size(AgentFlowSpacing.s3_5u))
                    Text(
                        text = "Nara가 만든 카드",
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.fg2,
                    )
                }
                HorizontalDivider(color = tokens.line)
                if (request.state == QaRequestState.DRAFT && !request.isDiscarded) {
                    Text("모바일 QA 요청 · 초안", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    StatusPill("승인 대기", StatusTone.NEEDS)
                    val entries = buildList {
                        add(AuthorityEntry("run", "${request.afRun} · ${request.cardKey}"))
                        add(AuthorityEntry("commit", request.commitSha.take(7)))
                        add(AuthorityEntry("suite", "${request.suiteId} ${request.suiteVersion}"))
                        add(AuthorityEntry("기기", deviceSummary))
                        if (request.participants.isNotEmpty()) {
                            add(AuthorityEntry("참여 봇", request.participants.joinToString(", ")))
                        }
                        add(AuthorityEntry("sha256", request.payloadSha256.take(12)))
                    }
                    AuthoritySummaryCard(
                        headerTitle = "승인하면 이 해시가 고정됩니다",
                        labelWidth = 74,
                        entries = entries,
                    )
                    if (QaActionPolicy.canApprove(scope, request)) {
                        PrimaryActionButton(
                            label = if (isMutating) "승인 요청 중" else "승인하고 실행",
                            onClick = onApprove,
                            enabled = !isMutating,
                            icon = DsIcons.Check,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    if (QaActionPolicy.canDiscard(scope, request)) {
                        SecondaryActionButton(
                            label = "초안 버리기",
                            onClick = onDiscard,
                            enabled = !isMutating,
                            icon = DsIcons.Close,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    Text(
                        text = "봇이 고른 것은 플랫폼 둘뿐입니다. 커밋과 suite는 앱이 채웠습니다.",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg4,
                    )
                } else if (request.isDiscarded) {
                    Text("모바일 QA 요청 · 버려짐", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    StatusPill("버려짐", StatusTone.IDLE)
                    KeyValueRow("commit", request.commitSha.take(7), labelWidth = 74)
                    KeyValueRow("suite", "${request.suiteId} ${request.suiteVersion}", labelWidth = 74)
                    if (request.participants.isNotEmpty()) {
                        KeyValueRow("참여 봇", request.participants.joinToString(", "), labelWidth = 74)
                    }
                } else {
                    val verdict = request.overallVerdict
                    val latestAttemptNumber = request.attemptNumbers().maxOrNull() ?: 1
                    val headline = when (verdict) {
                        QaOverallStatus.PASS -> "모바일 QA 통과"
                        QaOverallStatus.FAIL -> "모바일 QA 실패"
                        QaOverallStatus.BLOCKED -> "모바일 QA 판정 못 함"
                        QaOverallStatus.UNKNOWN -> "모바일 QA 실행 미확인"
                        QaOverallStatus.QUEUED -> "모바일 QA 실행 중"
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        QaOverallBadge(verdict)
                        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                            Text(headline, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                            Text(
                                "${request.cardKey} · ${request.commitSha.take(7)} · attempt $latestAttemptNumber",
                                style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                                color = tokens.fg4,
                            )
                        }
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        MonoTag("${request.suiteId} ${request.suiteVersion}")
                        if (request.participants.isNotEmpty()) {
                            MonoTag("봇 ${request.participants.size}")
                        }
                    }
                    request.requiredPlatforms.forEach { platform ->
                        val latest = request.latestAttempt(platform)
                        val platStatus = latest?.effectiveStatus() ?: QaOverallStatus.QUEUED
                        val res = latest?.result
                        val ratio = when {
                            res != null -> "${res.passedRequiredCount} / ${res.requiredTestIds.size}"
                            platStatus == QaOverallStatus.UNKNOWN -> "— / 3"
                            else -> latest?.state?.labelKo ?: "대기"
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(platform.label, style = MaterialTheme.typography.bodyMedium, color = tokens.fg, modifier = Modifier.weight(1f))
                            Text(
                                ratio,
                                style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                                color = tokens.fg3,
                            )
                            QaOverallBadge(platStatus)
                        }
                        val reason = latest?.blockedReason()
                        if (reason != null) {
                            Text(
                                text = "${reason.labelKo} · ${reason.descriptionKo}",
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.accessibleToneTextColor(StatusTone.REFUSAL),
                            )
                        }
                    }
                    val failedStep = request.requiredPlatforms
                        .mapNotNull { request.latestAttempt(it)?.result?.failedStep }
                        .firstOrNull()
                    if (!failedStep.isNullOrBlank()) {
                        Text(
                            text = "막힌 단계 — $failedStep",
                            style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.fg3,
                        )
                    }
                    if (verdict == QaOverallStatus.UNKNOWN) {
                        Text(
                            text = "노드가 작업을 가져간 뒤 연결이 끊겼습니다. 기기에서 아직 돌고 있을 수 있어 자동으로 다시 돌리지 않습니다.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                    SecondaryActionButton(
                        label = "QA 결과 열기",
                        onClick = onOpenDetail,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (QaActionPolicy.canRerun(scope, request)) {
                        val rerunTargets = request.requiredPlatforms.filter { platform ->
                            val st = request.latestAttempt(platform)?.effectiveStatus()
                            st == QaOverallStatus.FAIL || st == QaOverallStatus.BLOCKED
                        }
                        rerunTargets.forEach { platform ->
                            SecondaryActionButton(
                                label = "${platform.label}만 다시 돌리기",
                                onClick = { onRerunPlatform(platform) },
                                enabled = !isMutating,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                    }
                }
            }
        }
        if (request.state == QaRequestState.DRAFT && !request.isDiscarded) {
            NoticeBox(
                title = "봇은 초안까지만 만듭니다",
                body = "같은 대화 안에서도 승인은 사람 몫입니다. 읽기 전용 프로필에서는 이 버튼 둘이 아예 없습니다.",
                icon = DsIcons.Shield,
                tone = NoticeTone.DANGER,
            )
        } else if (!request.isDiscarded && request.overallVerdict != QaOverallStatus.UNKNOWN) {
            NoticeBox(
                title = "숫자는 위 카드에만 있습니다",
                body = "봇은 결과를 다시 적지 않고 가리킵니다. 옮겨 적는 순간 틀릴 수 있습니다.",
                tone = NoticeTone.INFO,
            )
        }
    }
}

@Composable
internal fun RestartRecoveryCard(
    session: ResumableSession,
    isResuming: Boolean,
    canResume: Boolean,
    onResume: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(contentPadding = 12) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            StatusPill("중단 복구", StatusTone.NEEDS)
            Text(
                text = session.displayTitle,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (canResume) {
                SecondaryActionButton(
                    label = if (isResuming) "재개 중…" else "이어서 실행",
                    onClick = onResume,
                    enabled = !isResuming,
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun McpPreSendPreviewTray(
    servers: ImmutableList<McpPreviewServer>,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.s1)
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Text(
            text = "전송 전 MCP 상태",
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg3,
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            servers.forEach { server ->
                StatusPill(
                    text = "${server.name} · ${server.status.labelKo}",
                    tone = server.status.tone,
                )
            }
        }
    }
}

@Composable
private fun BotIntegrationRowCard(
    integration: BotIntegrationSummary,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(modifier = Modifier.testTag("bot-integration-row"), contentPadding = 12) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                Text(
                    text = integration.displayName,
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = "${integration.transportLabel} · ${integration.authKind.labelKo}",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            StatusPill(integration.state.labelKo, integration.state.tone)
        }
    }
}

@Composable
private fun BotAutomationRowCard(
    automation: BotAutomationSummary,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(contentPadding = 12) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                Text(
                    text = automation.name,
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                val subtitle = automation.triggerSummary.ifBlank { automation.description.orEmpty() }
                if (subtitle.isNotBlank()) {
                    Text(
                        text = subtitle,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            StatusPill(
                text = if (automation.enabled) "켜짐" else "멈춤",
                tone = if (automation.enabled) StatusTone.DONE else StatusTone.FAILED,
            )
        }
    }
}

internal fun mcpErrorBannerTitle(source: McpFailureSource?): String = when (source) {
    McpFailureSource.TOGGLE -> "MCP 연결 변경 실패"
    McpFailureSource.LOAD, null -> "MCP 연결 목록 불러오기 실패"
}
