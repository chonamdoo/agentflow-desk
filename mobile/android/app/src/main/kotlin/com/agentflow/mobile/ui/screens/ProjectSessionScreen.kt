package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.VerticalDivider
import androidx.compose.ui.text.font.FontWeight
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import kotlinx.coroutines.launch
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.runtime.SideEffect
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.GenUiFrame
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerActionSurface
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerMenuGroup
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerMenuItem
import com.agentflow.mobile.core.designsystem.components.nara.NaraMessageActionCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraMessageToastHost
import com.agentflow.mobile.core.designsystem.components.nara.NaraSelectionQuoteScope
import com.agentflow.mobile.core.designsystem.components.nara.NaraTranscriptEntry
import com.agentflow.mobile.core.designsystem.components.nara.SentMessageCopyButton
import com.agentflow.mobile.core.designsystem.components.nara.copyTextHonestly
import com.agentflow.mobile.core.designsystem.components.nara.formatTranscriptMarkdown
import com.agentflow.mobile.core.designsystem.components.nara.rememberNaraSelectionController
import com.agentflow.mobile.core.designsystem.components.nara.showNaraMessageToast
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraLayoutFoldState
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraMotionPaused
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraAgentItemStatus
import com.agentflow.mobile.core.designsystem.components.nara.NaraAgentRowItem
import com.agentflow.mobile.core.designsystem.components.nara.NaraAgentsSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraCompactionPhase
import com.agentflow.mobile.core.designsystem.components.nara.NaraCompactionStatusBar
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraHeadAction
import com.agentflow.mobile.core.designsystem.components.nara.NaraLayoutTier
import com.agentflow.mobile.core.designsystem.components.nara.NaraLiveActivityDevice
import com.agentflow.mobile.core.designsystem.components.nara.NaraLiveActivityMode
import com.agentflow.mobile.core.designsystem.components.nara.NaraLiveActivityScrollDock
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraInlineReportGroup
import com.agentflow.mobile.core.designsystem.components.nara.NaraModelHandoffDivider
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionAnsweredCard
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionClosedNotice
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionCheckFirstState
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDock
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDockCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDockState
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionOutcomeState
import com.agentflow.mobile.core.designsystem.components.nara.formatQuestionSideChatPrompt
import com.agentflow.mobile.core.model.NaraQuestionSource
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRun
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.LocalTurnJumpBookmarkStore
import com.agentflow.mobile.core.designsystem.components.nara.NaraTurnJumpRail
import com.agentflow.mobile.core.designsystem.components.nara.TurnJumpRailDefaults
import com.agentflow.mobile.core.designsystem.components.nara.extractSessionTurnJumpItems
import com.agentflow.mobile.core.designsystem.components.nara.isValidTurnJumpScopeKey
import com.agentflow.mobile.core.designsystem.components.nara.partitionInlineReportBlocks
import com.agentflow.mobile.core.designsystem.components.nara.resolveNaraLiveActivityMode
import com.agentflow.mobile.core.designsystem.components.nara.turnJumpScopeForSession
import com.agentflow.mobile.core.designsystem.components.rememberGenUiFormValues
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.MarkdownText
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.WorkingElapsedFormatter
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComposerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale
import com.agentflow.mobile.core.designsystem.theme.NaraQuestionDockMetrics
import com.agentflow.mobile.core.designsystem.theme.NaraResponsiveMetrics
import com.agentflow.mobile.core.model.A2UiExpressBlockKey
import com.agentflow.mobile.core.model.A2UiExpressQuestionParser
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.NaraQuestionVia
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.SESSION_CONTEXT_HANDOFF_NOTICE_CODE
import com.agentflow.mobile.core.model.SecretRequestLock
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionHtmlArtifacts
import com.agentflow.mobile.core.model.SessionMessageTurnState
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.appendQuotedReply
import com.agentflow.mobile.core.model.formatReplyQuote
import com.agentflow.mobile.core.model.autonomyLabelKo
import com.agentflow.mobile.domain.mvi.formatUserFacingNetworkError
import com.agentflow.mobile.ui.components.AttachmentUploadProgressCard
import com.agentflow.mobile.ui.components.ChatAttachmentSheet
import com.agentflow.mobile.ui.components.ChatScreenList
import com.agentflow.mobile.ui.components.ConversationLoadingSkeleton
import com.agentflow.mobile.ui.components.HostConnectionLine
import com.agentflow.mobile.ui.components.HostResourcesFormatter
import com.agentflow.mobile.ui.components.HostResourcesUiState
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.components.SideChatSheet
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.hidesScrollToEnd
import com.agentflow.mobile.ui.components.rememberChatAttachmentPicker
import com.agentflow.mobile.ui.components.ServerRunPermission
import com.agentflow.mobile.viewmodel.EarlierTurnsState
import com.agentflow.mobile.viewmodel.LiveSurfaceUiState
import com.agentflow.mobile.viewmodel.ProjectSessionQueueActions
import com.agentflow.mobile.viewmodel.SessionHtmlPreviewState
import com.agentflow.mobile.viewmodel.ProjectSessionRecallActions
import com.agentflow.mobile.viewmodel.SessionCompactionPhase
import com.agentflow.mobile.viewmodel.isCompactionDoneSuperseded
import com.agentflow.mobile.viewmodel.ProjectSessionStarterActions
import com.agentflow.mobile.viewmodel.ProjectSessionSubagentActions
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SecretRequestActions
import com.agentflow.mobile.viewmodel.SecretRequestsUiState
import com.agentflow.mobile.viewmodel.SessionParityUiState
import com.agentflow.mobile.viewmodel.SessionWorkItemsActions
import com.agentflow.mobile.viewmodel.toNaraModelHandoffState
import kotlinx.collections.immutable.persistentListOf

internal fun resolveVisibleCompactionPhase(
    state: ProjectSessionUiState,
    effectiveOffline: Boolean,
): NaraCompactionPhase = when (state.compaction.phase) {
    SessionCompactionPhase.IDLE -> NaraCompactionPhase.IDLE
    SessionCompactionPhase.BUSY ->
        if (effectiveOffline) NaraCompactionPhase.INTERRUPTED else NaraCompactionPhase.BUSY
    SessionCompactionPhase.DONE ->
        if (
            (state.messages.isEmpty() && state.isLoading) ||
            isCompactionDoneSuperseded(state.compaction, state.messages)
        ) {
            NaraCompactionPhase.IDLE
        } else {
            NaraCompactionPhase.DONE
        }
    SessionCompactionPhase.FAILED -> NaraCompactionPhase.FAILED
    SessionCompactionPhase.INTERRUPTED -> NaraCompactionPhase.INTERRUPTED
}

internal enum class ProjectSessionComposerLockReason {
    ESTOP,
    HOST_MAINTENANCE,
    AUTH_EXPIRED,
    OFFLINE,
    INACCESSIBLE,
    SYNCING,
    ARCHIVED,
    READ_ONLY,
}

internal fun resolveProjectSessionComposerLockReason(
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    authExpired: Boolean = false,
    isOffline: Boolean = false,
    isInaccessible: Boolean = false,
    sessionSynced: Boolean = true,
    isArchived: Boolean = false,
    sessionLoaded: Boolean = true,
): ProjectSessionComposerLockReason? = when {
    estopActive -> ProjectSessionComposerLockReason.ESTOP
    hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING || hostMode == HostMode.UNKNOWN ->
        ProjectSessionComposerLockReason.HOST_MAINTENANCE
    authExpired -> ProjectSessionComposerLockReason.AUTH_EXPIRED
    isInaccessible -> ProjectSessionComposerLockReason.INACCESSIBLE
    isOffline -> ProjectSessionComposerLockReason.OFFLINE
    !sessionSynced || !sessionLoaded -> ProjectSessionComposerLockReason.SYNCING
    isArchived -> ProjectSessionComposerLockReason.ARCHIVED
    !MobileScope.isMobileOwner(scope) -> ProjectSessionComposerLockReason.READ_ONLY
    else -> null
}

internal fun projectSessionLockNoticeText(reason: ProjectSessionComposerLockReason): String = when (reason) {
    ProjectSessionComposerLockReason.ESTOP -> "전체 정지 중에는 메시지를 보낼 수 없습니다."
    ProjectSessionComposerLockReason.HOST_MAINTENANCE -> "호스트 점검 중에는 메시지를 보낼 수 없습니다."
    ProjectSessionComposerLockReason.AUTH_EXPIRED -> NaraReconnectionCopy.COMPOSER_CLEARED
    ProjectSessionComposerLockReason.INACCESSIBLE -> "이 대화에는 메시지를 보낼 수 없어요."
    ProjectSessionComposerLockReason.OFFLINE -> NaraReconnectionCopy.OFFLINE
    ProjectSessionComposerLockReason.SYNCING -> "대화 상태를 확인하고 있습니다…"
    ProjectSessionComposerLockReason.ARCHIVED -> "보관한 대화라 읽기만 할 수 있어요. 이어서 쓰려면 보관을 해제하세요."
    ProjectSessionComposerLockReason.READ_ONLY -> "보기만 권한에서는 메시지를 보낼 수 없습니다."
}

internal fun resolveQuestionDockDisabledReason(
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    isOffline: Boolean,
    isInaccessible: Boolean,
    sessionSynced: Boolean,
    isArchived: Boolean,
    sessionLoaded: Boolean,
    requiresRespondHandler: Boolean,
    hasRespondHandler: Boolean,
): String? = when {
    isArchived -> "보관된 대화에서는 답할 수 없습니다."
    estopActive -> projectSessionLockNoticeText(ProjectSessionComposerLockReason.ESTOP)
    hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING || hostMode == HostMode.UNKNOWN ->
        projectSessionLockNoticeText(ProjectSessionComposerLockReason.HOST_MAINTENANCE)
    isInaccessible -> projectSessionLockNoticeText(ProjectSessionComposerLockReason.INACCESSIBLE)
    !MobileScope.isMobileOwner(scope) -> projectSessionLockNoticeText(ProjectSessionComposerLockReason.READ_ONLY)
    !sessionSynced || !sessionLoaded -> projectSessionLockNoticeText(ProjectSessionComposerLockReason.SYNCING)
    isOffline -> null
    requiresRespondHandler && !hasRespondHandler ->
        projectSessionLockNoticeText(ProjectSessionComposerLockReason.SYNCING)
    else -> null
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ProjectSessionScreen(
    state: ProjectSessionUiState,
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    authExpired: Boolean = false,
    isOffline: Boolean = false,
    sessionSynced: Boolean = true,
    onEditInput: (String) -> Unit,
    onAddAttachment: (ChatAttachmentDraft) -> Unit = {},
    onRemoveAttachment: (String) -> Unit = {},
    onAttachmentError: (String) -> Unit = {},
    onSendMessage: () -> Unit,
    onChoiceSelected: (String) -> Unit = {},
    onInterrupt: (() -> Unit)? = null,
    onLoadModels: suspend (String) -> Result<List<ChatModelOption>>,
    onSelectModel: (ChatModelOption?) -> Unit,
    onRefreshModels: (suspend (List<String>, Map<String, String>) -> List<Pair<String, String?>>)? = null,
    onRetry: () -> Unit,
    onLoadEarlierTurns: () -> Unit = {},
    onBack: () -> Unit,
    onReconnect: (() -> Unit)? = null,
    workItemsActions: SessionWorkItemsActions = SessionWorkItemsActions(),
    starterActions: ProjectSessionStarterActions = ProjectSessionStarterActions(),
    recallActions: ProjectSessionRecallActions = ProjectSessionRecallActions(),
    subagentActions: ProjectSessionSubagentActions = ProjectSessionSubagentActions(),
    queueActions: ProjectSessionQueueActions = ProjectSessionQueueActions(),
    onOpenExistingSession: ((sessionId: String, title: String) -> Unit)? = null,
    compactAction: (@Composable () -> Unit)? = null,
    compactActionNotices: (@Composable () -> Unit)? = null,
    onRetryCompact: (() -> Unit)? = null,
    toolApprovalsSlot: (@Composable () -> Unit)? = null,
    swarmPlanSlot: (@Composable () -> Unit)? = null,
    parityState: SessionParityUiState = SessionParityUiState(),
    onAnswerQuestion: ((requestId: String, answers: Map<String, List<String>>) -> Unit)? = null,
    onTellPm: ((projectId: String, sessionTitle: String, answerText: String) -> Unit)? = null,
    onExportSessionJson: ((suspend (String) -> Unit) -> Unit)? = null,
    onDismissAnswerMenuNotice: (() -> Unit)? = null,
    focusItemId: String? = null,
    hostResourcesState: HostResourcesUiState = HostResourcesUiState(),
    currentProjectId: String? = null,
    onOpenHostResourcesSheet: (() -> Unit)? = null,
    showsCompletionChecks: Boolean = false,
    sideChatAvailable: Boolean = false,
    providerSupportsReadOnly: Boolean = false,
    onOpenSideChat: (String) -> Unit = {},
    onSendQuestionFollowUp: ((rawDraft: String, formattedPrompt: String) -> Unit)? = null,
    onCheckQuestionOutcome: ((requestId: String, messageId: String?) -> Unit)? = null,
    onCheckExpressQuestionOutcome: ((messageId: String, source: NaraQuestionSource?, onSettled: () -> Unit) -> Unit)? = null,
    onCloseSideChat: () -> Unit = {},
    onEditSideChatDraft: (String) -> Unit = {},
    onSelectSideChat: (String) -> Unit = {},
    onNewSideChatQuestion: () -> Unit = {},
    onSendSideChat: () -> Unit = {},
    onInsertSideAnswer: (String) -> Unit = {},
    followupsEnabled: Boolean = true,
    followupsSendOnClick: Boolean = false,
    onSendFollowup: ((String) -> Unit)? = null,
    hostName: String = "",
    lastReceivedAt: String? = null,
    liveSurfaceChipSlot: (@Composable () -> Unit)? = null,
    liveSurfaceState: LiveSurfaceUiState? = null,
    onOpenLiveSurface: (() -> Unit)? = null,
    onCancelModelHandoff: (() -> Unit)? = null,
    onRetryModelHandoff: (() -> Unit)? = null,
    liveSurfaceOverlaySlot: (@Composable () -> Unit)? = null,
    liveSurfaceToolSlot: (@Composable (() -> Unit) -> Unit)? = null,
    secretRequests: SecretRequestsUiState = SecretRequestsUiState(),
    secretRequestActions: SecretRequestActions = SecretRequestActions(),
    onQuestionDockExpandedChanged: (Boolean) -> Unit = {},
    onUpdateQuestionDockState: ((String, NaraQuestionDockState) -> Unit)? = null,
    onExpressQuestionSubmitted: ((A2UiExpressBlockKey) -> Unit)? = null,
    htmlArtifactsByItem: Map<String, List<SessionArtifactSummary>> = emptyMap(),
    htmlPreviewsByArtifactId: Map<String, SessionHtmlPreviewState> = emptyMap(),
    htmlPreviewScopeKey: String = "",
    htmlPreviewEnabled: Boolean = false,
    pmWorkTasksTopBarSlot: (@Composable () -> Unit)? = null,
    pmWorkTasksHeaderCardSlot: (@Composable () -> Unit)? = null,
    pmWorkTasksRightRailSlot: (@Composable () -> Unit)? = null,
    pmWorkTasksAboveComposerSlot: (@Composable () -> Unit)? = null,
    composerPlaceholderOverride: String? = null,
    isPastAttemptReadOnly: Boolean = false,
    composerLockNoticeOverride: String? = null,
    initialScrollPosition: Pair<Int, Int>? = null,
    onScrollPositionChanged: ((Int, Int) -> Unit)? = null,
    openSubagentsSignal: Int = 0,
    openSubagentItemId: String? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val sheetController = LocalNaraSheetController.current
    val session = state.session
    val isInaccessible = state.errorMessage != null &&
        isInaccessibleSessionError(state.errorHttpStatus, state.errorCode)
    val completionChecks = completionChecksWithUsage(
        state.sessionId,
        if (showsCompletionChecks) state.completionChecks else persistentListOf(),
        state.reloadCount,
        isPartialHistory = state.hasEarlierTurns || state.resumesAtMessageId != null,
    )
    val transcript = remember(
        state.messages,
        completionChecks,
        state.automaticReturns,
        showsCompletionChecks,
        secretRequests.requests,
        state.hasEarlierTurns,
    ) {
        sessionTranscriptRows(
            state.messages,
            completionChecks,
            if (showsCompletionChecks) state.automaticReturns else emptyList(),
            secretRequests.requests.filterNot { it.isPending },
            state.hasEarlierTurns,
        )
    }
    val effectiveOffline = isOffline ||
        state.isConnectionLost ||
        (!authExpired && HomeBriefingHelpers.isConnectivityError(state.errorMessage))
    val canShowHtmlPreviews = htmlPreviewEnabled &&
        !authExpired &&
        !effectiveOffline &&
        !state.isDeleted &&
        !isInaccessible &&
        state.sessionId.isNotBlank()
    val effectiveHtmlArtifactsByItem = if (canShowHtmlPreviews) htmlArtifactsByItem else emptyMap()
    val effectiveHtmlPreviewsByArtifactId = if (canShowHtmlPreviews) htmlPreviewsByArtifactId else emptyMap()
    val lockReason = resolveProjectSessionComposerLockReason(
        scope = scope,
        estopActive = estopActive,
        hostMode = hostMode,
        authExpired = authExpired,
        isOffline = effectiveOffline,
        isInaccessible = isInaccessible,
        sessionSynced = sessionSynced,
        isArchived = session?.isArchived == true || isPastAttemptReadOnly,
        sessionLoaded = session != null,
    )
    val canSendRole = lockReason == null && !state.isDeleted
    val secretLock = if (session?.isArchived == true) SecretRequestLock.REPLAYED else secretRequests.lock
    val showsSecretRequests = !state.isDeleted && secretRequests.copy(lock = secretLock).showsWaitingItem()
    val secretDrafts = rememberSecretDrafts(
        sessionId = state.sessionId,
        acceptingRequestIds = if (secretLock == null && !state.isDeleted) {
            secretRequests.waiting().mapTo(mutableSetOf()) { it.requestId }
        } else {
            emptySet()
        },
    )
    val hasDraft = state.inputText.isNotBlank() || state.attachments.isNotEmpty()
    val pendingRespondEntry = state.messages.lastOrNull { message ->
        val userQuestion = message.userQuestion
        userQuestion != null &&
            userQuestion.isPending &&
            userQuestion.requestId !in parityState.answeredRequestIds &&
            userQuestion.requestId !in parityState.settledRequestIds
    }
    val pendingRespondQuestion = pendingRespondEntry?.userQuestion
    val pendingRespondMessageId = pendingRespondEntry?.messageId
    var composerWasOpen by remember(state.sessionId) { mutableStateOf(false) }
    val waitsForConnection = sessionSynced && session?.isArchived != true && (
        lockReason == ProjectSessionComposerLockReason.OFFLINE || lockReason == ProjectSessionComposerLockReason.SYNCING
    )
    val composerStays = waitsForConnection && (composerWasOpen || hasDraft)
    SideEffect { composerWasOpen = lockReason == null || composerStays }
    val isTurnActive = !state.isSending &&
        (session?.isActiveTurn == true || !state.liveProgressLabel.isNullOrBlank())
    val parentTurnActive = isTurnActive || state.isSending
    val lastSentMsg = state.messages.getOrNull(state.lastSentMessageIndex)
    var localDockStatesByKey by remember(state.sessionId) { mutableStateOf(emptyMap<String, NaraQuestionDockState>()) }
    var localSubmittedExpressKeys by remember(state.sessionId) { mutableStateOf(emptySet<A2UiExpressBlockKey>()) }
    var pendingExpressSubmit by remember(state.sessionId) { mutableStateOf<Triple<A2UiExpressBlockKey, String, String?>?>(null) }
    var sawExpressSubmitSending by remember(state.sessionId) { mutableStateOf(false) }
    var expressSubmitError by remember(state.sessionId) { mutableStateOf<Pair<A2UiExpressBlockKey, String>?>(null) }
    val storedDockStates = if (onUpdateQuestionDockState != null) parityState.questionDockStates else localDockStatesByKey
    val submittedExpressKeys = if (onExpressQuestionSubmitted != null) {
        parityState.submittedExpressBlockKeys
    } else {
        localSubmittedExpressKeys
    }
    LaunchedEffect(pendingExpressSubmit, state.isSending, state.submittedChoiceMessageId, state.errorMessage) {
        val pending = pendingExpressSubmit ?: return@LaunchedEffect
        val (expressKey, messageId, priorError) = pending
        if (state.submittedChoiceMessageId == messageId) {
            if (onExpressQuestionSubmitted != null) {
                onExpressQuestionSubmitted(expressKey)
            } else {
                localSubmittedExpressKeys = localSubmittedExpressKeys + expressKey
            }
            expressSubmitError = null
            pendingExpressSubmit = null
            sawExpressSubmitSending = false
            return@LaunchedEffect
        }
        if (state.isSending) {
            sawExpressSubmitSending = true
            return@LaunchedEffect
        }
        val err = state.errorMessage?.takeIf { it.isNotBlank() }
        if (sawExpressSubmitSending || (err != null && err != priorError)) {
            if (err != null) {
                expressSubmitError = expressKey to err
            }
            pendingExpressSubmit = null
            sawExpressSubmitSending = false
        }
    }
    val pendingExpressPair = if (
        pendingRespondQuestion == null &&
        !state.isDeleted &&
        (
            state.canSubmitChoice ||
                pendingExpressSubmit != null ||
                (lastSentMsg != null && lastSentMsg.messageId in state.choiceOutcomeStates)
            ) &&
        lastSentMsg != null
    ) {
        lastSentMsg.genuiBlocks.firstNotNullOfOrNull { block ->
            val allowed = block as? GenUiGateResult.Allowed ?: return@firstNotNullOfOrNull null
            val source = A2UiExpressQuestionParser.fromGenUiAllowed(allowed, messageId = lastSentMsg.messageId)
                ?: return@firstNotNullOfOrNull null
            val expressKey = source.expressKey
            if (expressKey != null && expressKey in submittedExpressKeys) return@firstNotNullOfOrNull null
            allowed.id to source
        }
    } else {
        null
    }
    val dockedQuestionSource = pendingRespondQuestion?.let(A2UiExpressQuestionParser::fromSessionUserQuestion)
        ?: pendingExpressPair?.second
    val dockedExpressBlockId = pendingExpressPair?.first
    val activeDockState = dockedQuestionSource?.let { source ->
        storedDockStates[source.key]?.copy(source = source) ?: NaraQuestionDockState(source = source)
    }
    val canShowAskChrome = !state.isDeleted && lockReason != ProjectSessionComposerLockReason.AUTH_EXPIRED
    val canShowQuestionDock = activeDockState != null && canShowAskChrome
    val hasExpandedAskCard = canShowAskChrome && (showsSecretRequests || parityState.toolApprovals.isNotEmpty())
    val isQuestionDockExpanded = (canShowQuestionDock && !activeDockState.collapsed) || hasExpandedAskCard
    LaunchedEffect(isQuestionDockExpanded) {
        onQuestionDockExpandedChanged(isQuestionDockExpanded)
    }
    DisposableEffect(Unit) {
        onDispose { onQuestionDockExpandedChanged(false) }
    }
    val canInterrupt = canSendRole && isTurnActive && !state.isInterrupting &&
        state.sessionId.isNotBlank() && session?.isArchived != true && onInterrupt != null
    var confirmingInterrupt by remember(state.sessionId, state.turnStartedAtEpochMs, canInterrupt) {
        mutableStateOf(false)
    }
    var activeInterruptAlertSpec by remember { mutableStateOf<NaraAlertSpec?>(null) }
    LaunchedEffect(state.sessionId, state.turnStartedAtEpochMs, canInterrupt, sheetController) {
        val opened = activeInterruptAlertSpec
        if (opened != null && sheetController != null && sheetController.activeAlert === opened) {
            sheetController.dismissAlert()
        }
        activeInterruptAlertSpec = null
    }
    val openInterruptAlert: () -> Unit = {
        val spec = NaraAlertSpec(
            title = NaraStoppedWorkCopy.INTERRUPT_TITLE,
            body = NaraStoppedWorkCopy.INTERRUPT_BODY,
            confirmLabel = NaraStoppedWorkCopy.INTERRUPT_CONFIRM,
            cancelLabel = "취소",
            onConfirm = {
                activeInterruptAlertSpec = null
                onInterrupt?.invoke()
            },
            onDismiss = { activeInterruptAlertSpec = null },
        )
        if (sheetController != null) {
            if (sheetController.openAlert(spec)) {
                activeInterruptAlertSpec = spec
            }
        } else {
            confirmingInterrupt = true
        }
    }
    if (canInterrupt && confirmingInterrupt) {
        val spec = NaraAlertSpec(
            title = NaraStoppedWorkCopy.INTERRUPT_TITLE,
            body = NaraStoppedWorkCopy.INTERRUPT_BODY,
            confirmLabel = NaraStoppedWorkCopy.INTERRUPT_CONFIRM,
            cancelLabel = "취소",
            onConfirm = {
                confirmingInterrupt = false
                onInterrupt?.invoke()
            },
            onDismiss = { confirmingInterrupt = false },
        )
        NaraAlert(
            spec = spec,
            onConfirm = {
                confirmingInterrupt = false
                onInterrupt?.invoke()
            },
            onDismiss = { confirmingInterrupt = false },
        )
    }
    val hasApprovalNotice = parityState.approvalNotice != null || parityState.approvalsError != null
    val showsApprovalsAtEnd = parityState.toolApprovals.isNotEmpty() ||
        (hasApprovalNotice && parityState.noticeQuestionId == state.lastQuestionId)
    val composerFocusRequester = remember(state.sessionId) { FocusRequester() }
    val sessionProvider = LocalProviderDirectory.current.entry(state.session?.provider)
    val streamNote = liveStreamNoteKo(sessionProvider)
    var todoSheetOpen by rememberSaveable(state.sessionId) { mutableStateOf(false) }
    var subagentSheetOpen by rememberSaveable(state.sessionId) { mutableStateOf(false) }
    var selectedSubagentId by rememberSaveable(state.sessionId) { mutableStateOf<String?>(null) }
    var infoSheetOpen by rememberSaveable(state.sessionId) { mutableStateOf(false) }
    var canScrollToBottom by remember(state.sessionId) { mutableStateOf(false) }
    var hasNewResponse by remember(state.sessionId) { mutableStateOf(false) }
    var scrollToBottomAction by remember(state.sessionId) { mutableStateOf<(() -> Unit)?>(null) }
    LaunchedEffect(state.subagents.items.isEmpty()) {
        if (state.subagents.items.isEmpty()) {
            subagentSheetOpen = false
            selectedSubagentId = null
        }
    }
    LaunchedEffect(openSubagentsSignal) {
        if (openSubagentsSignal > 0 && state.subagents.items.isNotEmpty()) {
            selectedSubagentId = openSubagentItemId?.takeIf { id ->
                state.subagents.items.any { it.itemId == id }
            }
            subagentSheetOpen = true
        }
    }
    var lastFocusedRevision by rememberSaveable(state.sessionId) {
        mutableIntStateOf(state.starter.cursorToEndRevision)
    }
    LaunchedEffect(state.sessionId, state.starter.cursorToEndRevision, lockReason) {
        val currentRevision = state.starter.cursorToEndRevision
        if (currentRevision > lastFocusedRevision && lockReason == null) {
            lastFocusedRevision = currentRevision
            runCatching { composerFocusRequester.requestFocus() }
        } else if (currentRevision < lastFocusedRevision) {
            lastFocusedRevision = currentRevision
        }
    }

    CompositionLocalProvider(
        LocalNaraMotionPaused provides (LocalNaraMotionPaused.current || effectiveOffline),
    ) {
    BoxWithConstraints(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .imePadding(),
    ) {
    val preImeViewport = LocalNaraLayoutFoldState.current?.viewport
    val isPhoneFrame = if (preImeViewport != null) {
        preImeViewport.tier == NaraLayoutTier.PHONE
    } else {
        maxWidth < NaraResponsiveMetrics.narrowMinWidth ||
            (maxWidth > maxHeight && maxHeight < NaraResponsiveMetrics.phoneLandscapeMaxHeight)
    }
    val isPhoneLandscape = if (preImeViewport != null) {
        preImeViewport.isPhoneLandscape
    } else {
        maxWidth > maxHeight && maxHeight < NaraResponsiveMetrics.phoneLandscapeMaxHeight
    }
    val isCompactLandscape = if (preImeViewport != null) {
        preImeViewport.isCompactLandscape
    } else {
        maxWidth > maxHeight && maxHeight <= NaraQuestionDockMetrics.compactLandscapeMaxHeight
    }
    val isWideWorkTasksRail = pmWorkTasksRightRailSlot != null && maxWidth >= NaraResponsiveMetrics.wideMinWidth
    Row(modifier = Modifier.fillMaxSize()) {
    Column(
        modifier = Modifier
            .weight(1f)
            .fillMaxHeight(),
    ) {
        val overviewActions = if (
            isPhoneFrame &&
            onOpenHostResourcesSheet != null &&
            state.sessionId.isNotBlank() &&
            !state.isDeleted &&
            !isInaccessible
        ) {
            listOf(
                NaraHeadAction(
                    contentDescription = "스레드",
                    icon = DsIcons.TabBoard,
                    enabled = !effectiveOffline && !hostResourcesState.offline,
                    onClick = onOpenHostResourcesSheet,
                ),
            )
        } else {
            emptyList()
        }
        NaraHead(
            title = session?.displayTitle ?: "프로젝트 대화",
            subtitle = null,
            state = if (state.isLoading && state.messages.isEmpty()) NaraLoadState.LOADING else NaraLoadState.READY,
            onBack = onBack,
            onTitleClick = if (state.sessionId.isNotBlank() && !state.isDeleted && !isInaccessible) {
                { infoSheetOpen = true }
            } else {
                null
            },
            actions = overviewActions,
        )
        pmWorkTasksTopBarSlot?.invoke()
        if (lockReason == ProjectSessionComposerLockReason.OFFLINE) {
            val connectionNotice = remember(hostName, state.isReconnecting, lastReceivedAt) {
                HomeBriefingHelpers.resolveConnectionNotice(
                    hostName = hostName,
                    isReconnecting = state.isReconnecting,
                    lastSnapshotAt = lastReceivedAt,
                    nowMs = System.currentTimeMillis(),
                )
            }
            HostConnectionLine(
                notice = connectionNotice,
                onReconnect = onRetry,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u),
            )
        }
        BoxWithConstraints(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth(),
        ) {
        val bodyAvailableHeight = maxHeight
        val totalSubagents = state.subagents.items.size
        val runningSubagents = state.subagents.items.count {
            it.isActivelyRunning(parentTurnActive)
        }
        val unconfirmedSubagents = state.subagents.items.count {
            it.isEffectivelyUnconfirmed(parentTurnActive)
        }
        val activeLiveSurface = liveSurfaceState?.takeIf { it.available && it.surfaces.isNotEmpty() }
        val liveActivityDevice = activeLiveSurface?.let { ls ->
            val active = ls.activeSurface
            NaraLiveActivityDevice(
                label = when {
                    ls.isReconnecting -> "다시 연결 중 · ${com.agentflow.mobile.core.model.formatLiveSurfaceDisplayName(active?.displayName, "기기")}"
                    ls.isDisconnected -> "연결 끊김 · ${com.agentflow.mobile.core.model.formatLiveSurfaceDisplayName(active?.displayName, "기기")}"
                    ls.surfaces.size > 1 -> "기기 ${ls.surfaces.size}대 열림"
                    else -> com.agentflow.mobile.core.model.formatLiveSurfaceDisplayName(active?.displayName, "기기 1대")
                },
                count = ls.surfaces.size,
                isReconnecting = ls.isReconnecting,
                isDisconnected = ls.isDisconnected,
                isWeb = active?.kind == com.agentflow.mobile.core.model.LiveSurfaceKind.CHROME,
                onClick = { onOpenLiveSurface?.invoke() },
            )
        }
        val hideChromeForQuestion = (isPhoneFrame || isPhoneLandscape) && (
            (canShowQuestionDock && (!activeDockState.collapsed || isCompactLandscape)) ||
                hasExpandedAskCard
        )
        val showActivityInFooter = !state.isDeleted && (
            lockReason == null || composerStays || lockReason == ProjectSessionComposerLockReason.READ_ONLY
        )
        val useLegacyChip = !hideChromeForQuestion && !canShowQuestionDock &&
            showActivityInFooter && liveSurfaceChipSlot != null && liveSurfaceState == null
        val showActivityOverlay = !hideChromeForQuestion && !canShowQuestionDock &&
            showActivityInFooter && !useLegacyChip
        val overlayDevice = if (showActivityOverlay) liveActivityDevice else null
        val overlayActiveAgents = if (showActivityOverlay) runningSubagents else 0
        val overlayTotalAgents = if (showActivityOverlay) totalSubagents else 0
        val hasFloatingActivityPill = resolveNaraLiveActivityMode(
            deviceCount = overlayDevice?.count ?: 0,
            activeAgents = overlayActiveAgents,
            totalAgents = overlayTotalAgents,
            keyboardVisible = false,
        ) != NaraLiveActivityMode.HIDDEN
        Column(modifier = Modifier.fillMaxSize()) {
        Box(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth(),
        ) {
        val turnJumpItems = remember(state.messages) {
            extractSessionTurnJumpItems(state.messages)
        }
        val turnJumpScopeKey = remember(state.sessionId) {
            turnJumpScopeForSession(state.sessionId)
        }
        val turnJumpBookmarkStore = LocalTurnJumpBookmarkStore.current
        val turnJumpScopeRevoked = isInaccessible || state.isDeleted
        LaunchedEffect(turnJumpScopeRevoked, turnJumpScopeKey) {
            if (turnJumpScopeRevoked && isValidTurnJumpScopeKey(turnJumpScopeKey)) {
                turnJumpBookmarkStore.clearScope(turnJumpScopeKey)
            }
        }
        val messageToastHostState = remember { SnackbarHostState() }
        val messageToastScope = rememberCoroutineScope()
        val showMessageToast: (Boolean, String) -> Unit = { ok, msg ->
            messageToastScope.launch {
                showNaraMessageToast(messageToastHostState, msg, isError = !ok)
            }
        }
        val sessionTranscriptEntries = remember(state.messages) {
            state.messages.mapNotNull { msg ->
                val text = if (msg.role == BotChatRole.USER) msg.content else msg.displayContent
                if (text.isBlank()) return@mapNotNull null
                val speaker = when (msg.role) {
                    BotChatRole.USER -> "나"
                    BotChatRole.ASSISTANT -> "어시스턴트"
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
                    text = text,
                )
            }
        }
        val canShowTurnJumpRail = TurnJumpRailDefaults.SHOW_ON_MOBILE &&
            !turnJumpScopeRevoked &&
            sessionSynced &&
            state.sessionId.isNotBlank() &&
            !authExpired
        ChatScreenList(
            conversationKey = state.sessionId,
            hasMessages = state.messages.isNotEmpty(),
            scrollToLatestSignal = state.scrollToLatestSignal,
            bottomPadding = if (hasFloatingActivityPill) {
                NaraTouchMetrics.touchTarget + AgentFlowSpacing.s4u
            } else {
                AgentFlowSpacing.s6u
            },
            showScrollToEndPill = false,
            latestMessageKey = state.messages.lastOrNull()?.messageId,
            onScrollToEndStateChanged = { visible, action ->
                canScrollToBottom = visible
                scrollToBottomAction = action
            },
            onHasNewResponseChanged = { hasNew ->
                hasNewResponse = hasNew
            },
            initialScrollPosition = initialScrollPosition,
            onScrollPositionChanged = onScrollPositionChanged,
            modifier = Modifier.fillMaxSize(),
            focus = searchHitFocus(
                state = state,
                itemId = focusItemId.takeIf { sessionSynced },
                indicatorShown = state.isSending || isTurnActive,
                approvalsAtEndShown = state.sessionId.isNotBlank() && toolApprovalsSlot != null && showsApprovalsAtEnd,
                secretRequestsShown = showsSecretRequests,
                transcript = transcript,
            ),
            overlayContent = { listState, resolveKeyIndex, onBeforeJump ->
                if (canShowTurnJumpRail) {
                    NaraTurnJumpRail(
                        items = turnJumpItems,
                        listState = listState,
                        scopeKey = turnJumpScopeKey,
                        conversationKey = state.sessionId,
                        authExpired = authExpired,
                        scopeRevoked = turnJumpScopeRevoked,
                        resolveItemIndex = { item -> resolveKeyIndex(item.id) },
                        scrollKeyForItem = { item -> item.id },
                        onBeforeJump = onBeforeJump,
                    )
                }
            },
        ) {
            if (state.hasEarlierTurns || state.earlierTurnsState != EarlierTurnsState.IDLE) {
                item(key = "earlier-turns-header") {
                    ProjectSessionEarlierTurnsControl(
                        hasEarlierTurns = state.hasEarlierTurns,
                        earlierTurnsCount = state.earlierTurnsCount,
                        earlierTurnsState = state.earlierTurnsState,
                        errorMessage = state.earlierTurnsError,
                        disabled = effectiveOffline || authExpired || state.isDeleted,
                        hasSearchWindow = state.resumesAtMessageId != null,
                        onLoadEarlierTurns = onLoadEarlierTurns,
                    )
                }
            }
            if (isInaccessible && !state.isDeleted) {
                item(key = "nara-inaccessible-session-note") {
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        NaraNote(
                            title = NaraStoppedWorkCopy.INACCESSIBLE_TITLE,
                            reason = NaraStoppedWorkCopy.INACCESSIBLE_BODY,
                            actionLabel = "다시 확인",
                            onAction = onRetry,
                            isError = true,
                            modifier = Modifier.testTag("nara-inaccessible-session-note"),
                        )
                        SecondaryActionButton(
                            label = "목록으로",
                            onClick = onBack,
                        )
                    }
                }
            }
            if (state.sessionId.isNotBlank()) {
                if (state.workItems.items.isNotEmpty() || state.workItems.errorMessage != null || state.workItems.noticeMessage != null) {
                    item(key = "session-work-items") {
                        SessionWorkItemsSection(
                            sessionId = state.sessionId,
                            state = state.workItems,
                            canEdit = canSendRole && session?.isArchived != true,
                            lockReason = lockReason,
                            isArchived = session?.isArchived == true,
                            actions = workItemsActions,
                        )
                    }
                }
                if (toolApprovalsSlot != null && hasApprovalNotice && !showsApprovalsAtEnd && !state.isDeleted) {
                    item(key = "session-tool-approvals") {
                        toolApprovalsSlot()
                    }
                }
                if (swarmPlanSlot != null) {
                    item(key = "session-swarm-plans") {
                        swarmPlanSlot()
                    }
                }
                if (pmWorkTasksHeaderCardSlot != null) {
                    item(key = "session-pm-work-task-detail") {
                        pmWorkTasksHeaderCardSlot()
                    }
                }
            }
            if (state.subagents.items.isNotEmpty()) {
                item(key = "project-subagents-section") {
                    ProjectSubagentsSection(
                        state = state.subagents,
                        canWrite = canSendRole && session?.isArchived != true,
                        isOffline = effectiveOffline,
                        authExpired = authExpired,
                        isArchived = session?.isArchived == true,
                        actions = subagentActions,
                        parentTurnActive = parentTurnActive,
                    )
                }
            }
            if (state.errorMessage != null && !isInaccessible && !state.isDeleted && !effectiveOffline) {
                item {
                    NaraNote(
                        title = "대화를 불러오지 못했어요",
                        reason = formatUserFacingNetworkError(state.errorMessage),
                        actionLabel = if (state.messages.isEmpty()) "다시 시도" else null,
                        onAction = if (state.messages.isEmpty()) onRetry else null,
                        isError = true,
                    )
                }
            }
            if (state.isLoading && state.messages.isEmpty()) {
                item(key = "conversation-loading") { ConversationLoadingSkeleton() }
            } else if (state.messages.isEmpty() && state.errorMessage == null && !state.isDeleted) {
                if (session?.isArchived == true) {
                    item(key = "archived-empty-state") {
                        EmptyStateCard(
                            title = "보관된 대화입니다",
                            body = "보관된 대화에서는 새 시작 카드를 사용할 수 없습니다.",
                        )
                    }
                } else {
                    item(key = "project-session-next-memories") {
                        NextSessionApprovedMemoriesCard(
                            recall = state.recall,
                            canEdit = canSendRole,
                            isSending = state.isSending,
                            actions = recallActions,
                        )
                    }
                    item(key = "project-session-starter") {
                        ProjectSessionStarterSection(
                            sessionId = state.sessionId,
                            projectName = state.projectName,
                            starter = state.starter,
                            hasActiveDraftOrAttachment = state.inputText.isNotBlank() || state.attachments.isNotEmpty(),
                            isSending = state.isSending,
                            lockReason = lockReason,
                            isOffline = effectiveOffline,
                            authExpired = authExpired,
                            actions = starterActions,
                            isProjectless = if (session != null) session.projectId.isNullOrBlank() else state.projectName.isBlank(),
                            onOpenExistingSession = onOpenExistingSession,
                        )
                    }
                }
            }
            items(transcript.size, key = { transcript[it].key }) { row ->
                CompletionCheckTranscriptRow(transcript[row], secretRequests.answerErrors)
                val index = transcript[row].messageIndex ?: return@items
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                ) {
                    if (state.messages[index].messageId == state.resumesAtMessageId) {
                        SearchWindowLine("중간 대화는 생략했어요")
                    }
                    val userQuestion = state.messages[index].userQuestion
                    if (userQuestion != null) {
                        val requestId = userQuestion.requestId
                        if (state.isDeleted) {
                            SessionQuestionCard(
                                userQuestion = userQuestion,
                                disabledReason = "다른 기기에서 삭제된 대화라 답할 수 없어요.",
                                isSending = false,
                                isSent = requestId in parityState.answeredRequestIds,
                                errorMessage = parityState.questionErrors[requestId],
                                onAnswer = {},
                            )
                        } else if (requestId != pendingRespondQuestion?.requestId) {
                            val isSent = requestId in parityState.answeredRequestIds
                            val isSettled = requestId in parityState.settledRequestIds
                            val errorMsg = parityState.questionErrors[requestId]
                            val answeredPairs = userQuestion.questions.mapNotNull { q ->
                                val vals = userQuestion.answers[q.id]?.takeIf { it.isNotEmpty() }
                                    ?: storedDockStates["respond:$requestId"]?.effectiveAnswers(userQuestion.questions.indexOf(q))
                                        ?.takeIf { isSent && it.isNotEmpty() }
                                vals?.let { q.question to q.displayAnswer(it) }
                            }
                            if (answeredPairs.isNotEmpty() && (userQuestion.status == "completed" || isSent)) {
                                NaraQuestionAnsweredCard(
                                    entries = answeredPairs,
                                    statusNote = if (isSent && userQuestion.isPending) NaraQuestionDockCopy.SENT_NOTICE else null,
                                    errorMessage = errorMsg,
                                    modifier = Modifier.testTag("session-question-$requestId"),
                                )
                            } else {
                                val closedDetail = when {
                                    !userQuestion.isPending && userQuestion.status != "completed" -> "답변 없이 끝난 질문입니다."
                                    isSettled -> NaraQuestionDockCopy.CLOSED_NOTICE
                                    isSent -> NaraQuestionDockCopy.SENT_NOTICE
                                    else -> NaraQuestionDockCopy.CLOSED_NOTICE
                                }
                                NaraQuestionClosedNotice(
                                    detail = closedDetail,
                                    errorMessage = errorMsg,
                                    modifier = Modifier.testTag("session-question-$requestId"),
                                )
                            }
                        }
                    } else {
                        val showSideChatEntry = sideChatAvailable && session?.isArchived != true && session?.isSideChat != true && !state.isDeleted
                        val sideChatAllowedNow = canSendRole && providerSupportsReadOnly
                        val answerBlockedReason = when {
                            state.isDeleted -> "다른 기기에서 삭제된 대화에서는 사용할 수 없어요."
                            lockReason != null -> projectSessionLockNoticeText(lockReason)
                            session?.isArchived == true -> "보관된 대화에서는 사용할 수 없어요."
                            else -> null
                        }
                        val answerActionEnabled = canSendRole && session?.isArchived != true && !state.isDeleted
                        val messageItem = state.messages[index]
                        val itemHtmlArtifacts = if (
                            canShowHtmlPreviews &&
                            messageItem.role == BotChatRole.ASSISTANT &&
                            !messageItem.isError
                        ) {
                            effectiveHtmlArtifactsByItem[messageItem.messageId].orEmpty().filter { artifact ->
                                artifact.itemId == messageItem.messageId &&
                                    SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(
                                        artifact = artifact,
                                        sessionId = state.sessionId,
                                        threadId = messageItem.threadId,
                                        requireThreadId = true,
                                    )
                            }
                        } else {
                            emptyList()
                        }
                        val isEmptyInterruptedAnchor = messageItem.role == BotChatRole.ASSISTANT &&
                            !messageItem.isError &&
                            messageItem.content.isBlank() &&
                            messageItem.genuiBlocks.isEmpty() &&
                            messageItem.toolCalls.isEmpty() &&
                            itemHtmlArtifacts.isEmpty()
                        if (!isEmptyInterruptedAnchor) {
                        val hiddenBlockIds = buildSet {
                            if (index == state.lastSentMessageIndex && dockedExpressBlockId != null) {
                                add(dockedExpressBlockId)
                            }
                            messageItem.genuiBlocks.forEach { block ->
                                val allowed = block as? GenUiGateResult.Allowed ?: return@forEach
                                val expressKey = A2UiExpressBlockKey(messageItem.messageId, allowed.blockId)
                                if (expressKey in submittedExpressKeys) {
                                    add(allowed.id)
                                    add(allowed.blockId)
                                }
                            }
                        }
                        SessionMessageRow(
                            message = messageItem,
                            onChoiceSubmit = if (canSendRole && index == state.lastSentMessageIndex && state.canSubmitChoice) onChoiceSelected else null,
                            hiddenChoiceBlockIds = hiddenBlockIds,
                            choiceOutcomeState = if (index == state.lastSentMessageIndex) state.choiceOutcomeStates[messageItem.messageId] else null,
                            choiceOutcomeNotice = if (index == state.lastSentMessageIndex) state.choiceOutcomeNotices[messageItem.messageId] else null,
                            onCheckChoiceOutcome = if (index == state.lastSentMessageIndex && onCheckExpressQuestionOutcome != null) {
                                {
                                    onCheckExpressQuestionOutcome(messageItem.messageId, null) {}
                                }
                            } else {
                                null
                            },
                            sessionId = state.sessionId,
                            isSideChat = session?.isSideChat == true,
                            projectId = session?.projectId,
                            sessionRole = session?.role ?: "agent",
                            sessionTitle = session?.displayTitle?.takeIf { it.isNotBlank() } ?: state.sessionId,
                            answerActionEnabled = answerActionEnabled,
                            answerActionBlockedReason = answerBlockedReason,
                            isAnswerActionBusy = parityState.tellingPm || parityState.exportingSession,
                            onTellPm = onTellPm,
                            onExportSessionJson = onExportSessionJson,
                            isSessionActive = session?.isActiveTurn == true || !state.liveProgressLabel.isNullOrBlank(),
                            onRestoreUnsent = if (canSendRole && session?.isArchived != true) { text ->
                                val nextInput = appendUnsentTextToDraft(state.inputText, text)
                                onEditInput(nextInput)
                            } else {
                                null
                            },
                            onFollowUpQuote = if (canSendRole && session?.isArchived != true && !effectiveOffline && !state.isDeleted) {
                                { replyText ->
                                    onEditInput(appendQuotedReply(state.inputText, replyText))
                                    runCatching { composerFocusRequester.requestFocus() }
                                }
                            } else {
                                null
                            },
                            onSideChatQuote = if (showSideChatEntry && sideChatAllowedNow) {
                                { replyText ->
                                    onOpenSideChat(formatReplyQuote(replyText))
                                }
                            } else {
                                null
                            },
                            transcriptEntries = sessionTranscriptEntries,
                            onToast = showMessageToast,
                            htmlArtifacts = itemHtmlArtifacts,
                            htmlPreviewsByArtifactId = effectiveHtmlPreviewsByArtifactId,
                            htmlPreviewScopeKey = htmlPreviewScopeKey,
                        )
                        }
                    }
                    state.messages[index].toolCalls.forEach { SessionToolCallCard(it) }
                    state.modelHandoffState?.takeIf { it.afterMessageId == state.messages[index].messageId }
                        ?.let { handoff ->
                            NaraModelHandoffDivider(
                                state = handoff,
                                onCancelChange = onCancelModelHandoff,
                                onRetry = onRetryModelHandoff,
                            )
                        }
                    state.failoverNotice?.takeIf { it.afterMessageId == state.messages[index].messageId }
                        ?.let { FailoverTimelineLine(it.event) }
                }
            }
            if (state.activeTodoPlan != null) {
                val outerTurn = when {
                    session?.isActiveTurn == true || !state.liveProgressLabel.isNullOrBlank() ->
                        com.agentflow.mobile.core.model.TodoOuterTurnState.ACTIVE
                    state.activeTodoPlanOuterTurnState != null -> state.activeTodoPlanOuterTurnState
                    else -> when (session?.status?.trim()?.lowercase()) {
                        "interrupted", "cancelled", "canceled", "failed", "stopped", "aborted", "error" ->
                            com.agentflow.mobile.core.model.TodoOuterTurnState.INTERRUPTED
                        else -> com.agentflow.mobile.core.model.TodoOuterTurnState.COMPLETED
                    }
                }
                activeTodoPlanItem(
                    plan = state.activeTodoPlan,
                    outerTurnState = outerTurn,
                    onOpenList = { todoSheetOpen = true },
                )
            } else {
                reportedTodoItem(state.reportedTodo, onOpenList = { todoSheetOpen = true })
            }
            val activeTurnTiming = state.turnTiming.takeIf { isTurnActive }
            val trailingHandoff = state.modelHandoffState?.takeIf { handoff ->
                handoff.afterMessageId == null || state.messages.none { it.messageId == handoff.afterMessageId }
            }
            val trailingFailover = state.failoverNotice?.takeIf { notice ->
                state.messages.none { it.messageId == notice.afterMessageId }
            }
            val hasLiveNotes = state.limitState != null || activeTurnTiming != null ||
                state.worktreeConflicts.isNotEmpty() || trailingFailover != null || trailingHandoff != null
            if (hasLiveNotes && !state.isDeleted) {
                item(key = "session-live-notes") {
                    trailingHandoff?.let { handoff ->
                        NaraModelHandoffDivider(
                            state = handoff,
                            onCancelChange = onCancelModelHandoff,
                            onRetry = onRetryModelHandoff,
                        )
                    }
                    trailingFailover?.let { FailoverTimelineLine(it.event) }
                    SessionLiveNotes(
                        limit = state.limitState,
                        limitCheckedAtEpochMs = state.limitCheckedAtEpochMs,
                        turnTiming = activeTurnTiming,
                        conflicts = state.worktreeConflicts,
                    )
                }
            }
            if (state.sessionId.isNotBlank() && toolApprovalsSlot != null && showsApprovalsAtEnd && !state.isDeleted) {
                item(key = "session-tool-approvals-waiting") {
                    toolApprovalsSlot()
                }
            }
            if (showsSecretRequests) {
                item(key = "session-secret-requests") {
                    WaitingSecretRequests(
                        state = secretRequests,
                        lock = secretLock,
                        canAnswer = !effectiveOffline && !authExpired,
                        drafts = secretDrafts,
                        actions = secretRequestActions,
                    )
                }
            }
            state.continuedSessionId?.let { next ->
                item(key = "continued-conversation") {
                    ContinuedConversationCard { onOpenExistingSession?.invoke(next, state.projectName) }
                }
            }
            if (state.isSending) {
                item(key = "uploading-turn-indicator") {
                    AttachmentUploadProgressCard(
                        scopeKey = state.sessionId,
                        attachmentCount = state.sendingAttachmentCount,
                    )
                }
            } else if (isTurnActive) {
                item(key = "active-turn-indicator") {
                    val baseLabel = if (state.isInterrupting) {
                        NaraStoppedWorkCopy.INTERRUPTING
                    } else {
                        state.liveProgressLabel?.takeIf { it.isNotBlank() } ?: "답을 만드는 중…"
                    }
                    NaraRun(
                        summary = baseLabel,
                        timeLabel = rememberElapsedLabel(state.turnStartedAtEpochMs).orEmpty(),
                        state = if (state.isInterrupting) NaraLoadState.WAITING else NaraLoadState.RUNNING,
                    )
                }
            }
        }
        Column(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .padding(
                    horizontal = AgentFlowSpacing.s3u,
                    vertical = AgentFlowSpacing.s2u,
                ),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            NaraMessageToastHost(hostState = messageToastHostState)
            NaraLiveActivityScrollDock(
                device = overlayDevice,
                activeAgents = overlayActiveAgents,
                totalAgents = overlayTotalAgents,
                onOpenAgents = {
                    selectedSubagentId = null
                    subagentSheetOpen = true
                },
                canScrollToBottom = canScrollToBottom,
                hasNewResponse = hasNewResponse,
                onScrollToBottom = { scrollToBottomAction?.invoke() },
            )
        }
        }
        val compactionPhase = resolveVisibleCompactionPhase(state, effectiveOffline)
        if (compactionPhase != NaraCompactionPhase.IDLE) {
            val canRetryCompact = !effectiveOffline &&
                canSendRole &&
                session?.isArchived != true &&
                !isTurnActive &&
                state.compaction.phase != SessionCompactionPhase.BUSY &&
                onRetryCompact != null
            NaraCompactionStatusBar(
                phase = compactionPhase,
                errorMessage = state.compaction.error,
                canRetry = canRetryCompact,
                retryBlockedReason = when {
                    effectiveOffline -> "연결이 끊겨 지금은 다시 시도할 수 없어요."
                    !canSendRole -> "보기 전용 연결에서는 다시 시도할 수 없어요."
                    else -> null
                },
                onRetry = onRetryCompact,
            )
        }
        if (parityState.answerMenuNotice != null || parityState.answerMenuError != null) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s1_5u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                parityState.answerMenuNotice?.let { msg ->
                    NoticeBox("답변 메뉴", msg)
                }
                parityState.answerMenuError?.let { err ->
                    NoticeBox("답변 메뉴 실패", err, tone = NoticeTone.DANGER)
                }
                if (onDismissAnswerMenuNotice != null) {
                    TextButton(onClick = onDismissAnswerMenuNotice) { Text("닫기") }
                }
            }
        }
        if (sessionSynced && searchHitMissing(state, focusItemId)) {
            NoticeBox(
                title = "찾은 메시지를 보여 드릴 수 없어요",
                body = "지워졌거나 이 화면에 보이지 않는 항목이에요.",
                tone = NoticeTone.WARN,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2u),
            )
        }
        val hasPendingQuestion = state.messages.any { it.userQuestion?.isPending == true }
        val deckEntries = buildList {
            if (!effectiveOffline && !hostResourcesState.offline) {
                val pressureAlert = if (hostResourcesState.showPressureCard()) {
                    HostResourcesFormatter.formatPressureAlert(hostResourcesState.visiblePressure, compact = true)
                } else {
                    null
                }
                if (pressureAlert != null) {
                    add(
                        NaraDeckEntry(
                            id = "host-resources",
                            title = pressureAlert.title,
                            detail = pressureAlert.metrics.ifBlank { null },
                            icon = DsIcons.Warning,
                            isCritical = true,
                            onClick = onOpenHostResourcesSheet,
                        ),
                    )
                } else if (hostResourcesState.showServerCard(currentProjectId)) {
                    val count = hostResourcesState.visibleProjectServers(currentProjectId).size
                    add(
                        NaraDeckEntry(
                            id = "host-resources",
                            title = "실행 중인 서버",
                            detail = "${count}개",
                            icon = DsIcons.Channels,
                            isCritical = false,
                            onClick = onOpenHostResourcesSheet,
                        ),
                    )
                }
            }
            if (isTurnActive) {
                add(
                    NaraDeckEntry(
                        id = "turn",
                        title = if (state.isInterrupting) {
                            NaraStoppedWorkCopy.INTERRUPTING
                        } else {
                            state.liveProgressLabel?.takeIf { it.isNotBlank() } ?: "답을 만드는 중"
                        },
                        detail = if (totalSubagents > 0) "하위 작업 $totalSubagents" else null,
                        icon = DsIcons.Spinner,
                        startedAtEpochMs = state.turnStartedAtEpochMs,
                        onClick = if (totalSubagents > 0) {
                            {
                                selectedSubagentId = null
                                subagentSheetOpen = true
                            }
                        } else {
                            null
                        },
                    ),
                )
            }
            val activePlan = state.activeTodoPlan
            if (activePlan != null) {
                if (!activePlan.isExplicitClear && activePlan.entries.isNotEmpty()) {
                    add(
                        NaraDeckEntry(
                            id = "todo",
                            title = "진행 현황 · ${activePlan.completedCount}건 끝남",
                            detail = "전체 ${activePlan.activeCount}건 · 목록 열기",
                            icon = DsIcons.CheckCircle,
                            onClick = { todoSheetOpen = true },
                        ),
                    )
                }
            } else {
                val todoList = state.reportedTodo
                if (todoList != null && todoList.todos.isNotEmpty()) {
                    add(
                        NaraDeckEntry(
                            id = "todo",
                            title = "진행 현황 · ${todoList.completedCount}건 끝남",
                            detail = "전체 ${todoList.activeCount}건 · 목록 열기",
                            icon = DsIcons.CheckCircle,
                            onClick = { todoSheetOpen = true },
                        ),
                    )
                }
            }
            if (!isTurnActive && totalSubagents > 0) {
                add(
                    NaraDeckEntry(
                        id = "subagents",
                        title = "하위 작업 ${totalSubagents}건",
                        detail = when {
                            runningSubagents > 0 -> "도는 중 ${runningSubagents}건"
                            unconfirmedSubagents > 0 -> "확인할 수 없음 ${unconfirmedSubagents}건"
                            else -> "끝난 작업 포함"
                        },
                        icon = DsIcons.TabBots,
                        onClick = {
                            selectedSubagentId = null
                            subagentSheetOpen = true
                        },
                    ),
                )
            }
            val openWorkItems = state.workItems.items.count { !it.status.isTerminal }
            if (openWorkItems > 0) {
                add(
                    NaraDeckEntry(
                        id = "work-items",
                        title = "체크리스트 남은 항목 ${openWorkItems}건",
                        detail = "목록 열어 확인",
                        icon = DsIcons.TabProjects,
                        onClick = { todoSheetOpen = true },
                    ),
                )
            }
        }
        if (!hideChromeForQuestion) {
            NaraConversationCardDeck(
                entries = deckEntries,
                offline = effectiveOffline,
                hasBlockingAsk = hasPendingQuestion,
                deckKey = state.sessionId,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
            )
            NaraPendingQueueBubble(
                items = state.queuedMessages.map {
                    NaraQueuedMessageItem(
                        messageId = it.messageId,
                        text = it.text,
                        holdForTurnEnd = it.messageId in state.heldQueuedMessageIds,
                        busy = it.messageId in state.busyQueuedMessageIds,
                        held = it.held,
                    )
                },
                offline = effectiveOffline,
                controlsEnabled = canSendRole,
                isRunning = session?.isActiveTurn == true || !state.liveProgressLabel.isNullOrBlank(),
                noticeMessage = state.queueNoticeMessage,
                onSendNow = queueActions.onSendNow,
                onKeepAfterTurn = queueActions.onKeepAfterTurn,
                onCancel = queueActions.onCancel,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u),
            )
        }
        if (useLegacyChip) {
            liveSurfaceChipSlot?.invoke()
        }
        var questionFollowUpNotice by remember(state.sessionId, activeDockState?.source?.key) {
            mutableStateOf<String?>(null)
        }
        if (canShowQuestionDock) {
            val dockSource = activeDockState.source
            val dockDisabledReason = resolveQuestionDockDisabledReason(
                scope = scope,
                estopActive = estopActive,
                hostMode = hostMode,
                isOffline = effectiveOffline,
                isInaccessible = isInaccessible,
                sessionSynced = sessionSynced,
                isArchived = session?.isArchived == true,
                sessionLoaded = session != null,
                requiresRespondHandler = dockSource.via == NaraQuestionVia.RESPOND,
                hasRespondHandler = onAnswerQuestion != null,
            )
            val dockErrorMessage = when (dockSource.via) {
                NaraQuestionVia.RESPOND -> dockSource.requestId?.let { parityState.questionErrors[it] }
                NaraQuestionVia.MESSAGES -> expressSubmitError
                    ?.takeIf { it.first == dockSource.expressKey }
                    ?.second
            }
            val dockOutcomeState = when (dockSource.via) {
                NaraQuestionVia.RESPOND -> dockSource.requestId?.let { parityState.questionOutcomeStates[it] }
                NaraQuestionVia.MESSAGES -> lastSentMsg?.messageId?.let { state.choiceOutcomeStates[it] }
            }
            val dockOutcomeNotice = when (dockSource.via) {
                NaraQuestionVia.RESPOND -> dockSource.requestId?.let { parityState.questionOutcomeNotices[it] }
                NaraQuestionVia.MESSAGES -> lastSentMsg?.messageId?.let { state.choiceOutcomeNotices[it] }
            }
            val dockOnCheckOutcome: (() -> Unit)? = when (dockSource.via) {
                NaraQuestionVia.RESPOND -> {
                    val reqId = dockSource.requestId
                    if (reqId != null && onCheckQuestionOutcome != null) {
                        { onCheckQuestionOutcome(reqId, pendingRespondMessageId) }
                    } else {
                        null
                    }
                }
                NaraQuestionVia.MESSAGES -> {
                    val msgId = lastSentMsg?.messageId
                    if (msgId != null && onCheckExpressQuestionOutcome != null) {
                        {
                            onCheckExpressQuestionOutcome(msgId, dockSource) {
                                val expressKey = dockSource.expressKey
                                if (expressKey != null) {
                                    expressSubmitError = null
                                    if (onExpressQuestionSubmitted != null) {
                                        onExpressQuestionSubmitted(expressKey)
                                    } else {
                                        localSubmittedExpressKeys = localSubmittedExpressKeys + expressKey
                                    }
                                }
                            }
                        }
                    } else {
                        null
                    }
                }
            }
            val dockIsSending = when (dockSource.via) {
                NaraQuestionVia.RESPOND -> dockSource.requestId?.let { it in parityState.answeringRequestIds } ?: false
                NaraQuestionVia.MESSAGES -> state.isSending && pendingExpressSubmit?.first == dockSource.expressKey
            }
            val showsDualComposer = !state.isDeleted && (lockReason == null || composerStays)
            val useCompactDualComposerPad = showsDualComposer &&
                bodyAvailableHeight <= NaraQuestionDockMetrics.compactLandscapeMaxHeight
            val composerReserve = if (showsDualComposer) {
                if (useCompactDualComposerPad) {
                    AgentFlowComposerMetrics.compactMinHeight + AgentFlowSpacing.s1u * 2
                } else {
                    AgentFlowComposerMetrics.compactMinHeight +
                        AgentFlowComposerMetrics.topGap +
                        AgentFlowComposerMetrics.bottomGap
                }
            } else {
                AgentFlowSpacing.zero
            }
            val dockAvailableHeight = if (showsDualComposer) {
                (bodyAvailableHeight - composerReserve)
                    .coerceAtLeast(NaraQuestionDockMetrics.collapsedBarMinHeight)
            } else {
                bodyAvailableHeight
            }
            NaraQuestionDock(
                state = activeDockState,
                onStateChange = { next ->
                    if (onUpdateQuestionDockState != null) {
                        onUpdateQuestionDockState(dockSource.key, next)
                    } else {
                        localDockStatesByKey = localDockStatesByKey + (dockSource.key to next)
                    }
                },
                onSubmit = { outcome ->
                    when (outcome.source.via) {
                        NaraQuestionVia.RESPOND -> {
                            val reqId = outcome.source.requestId ?: return@NaraQuestionDock
                            onAnswerQuestion?.invoke(reqId, outcome.answersByQuestionId)
                        }
                        NaraQuestionVia.MESSAGES -> {
                            val expressKey = outcome.source.expressKey
                            val messageId = lastSentMsg?.messageId
                            if (expressKey != null && messageId != null) {
                                expressSubmitError = null
                                sawExpressSubmitSending = state.isSending
                                pendingExpressSubmit = Triple(expressKey, messageId, state.errorMessage)
                            }
                            onChoiceSelected(outcome.formattedText)
                        }
                    }
                },
                availableHeight = dockAvailableHeight,
                isPhone = isPhoneFrame,
                enabled = !state.isDeleted && session?.isArchived != true,
                offline = effectiveOffline,
                isSending = dockIsSending,
                disabledReason = dockDisabledReason,
                errorMessage = dockErrorMessage,
                outcomeState = dockOutcomeState,
                outcomeNoticeMessage = dockOutcomeNotice,
                onCheckOutcome = dockOnCheckOutcome,
                onStop = if (dockSource.via == NaraQuestionVia.RESPOND && canInterrupt) openInterruptAlert else null,
                applyNavigationBarsPadding = !showsDualComposer,
            )
        }
        if (state.isDeleted) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s1)
                    .navigationBarsPadding(),
            ) {
                NoticeBox(
                    title = "삭제된 대화예요",
                    body = "다른 기기에서 삭제된 대화라 메시지를 보낼 수 없어요.",
                    tone = NoticeTone.WARN,
                    modifier = Modifier
                        .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2u)
                        .testTag("session-deleted-notice"),
                )
            }
        } else if (lockReason != null && !composerStays) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s1)
                    .navigationBarsPadding(),
            ) {
                val lockedSendBlock = state.starter.sendBlockNotice
                if (lockedSendBlock != null) {
                    NoticeBox(
                        title = "이슈 확인 후 전송을 멈췄어요",
                        body = lockedSendBlock,
                        tone = NoticeTone.WARN,
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2u)
                            .testTag("starter_send_block_notice"),
                    )
                }
                val lockedRecallBlock = state.recall.sendBlockReason
                if (lockedRecallBlock != null) {
                    NoticeBox(
                        title = "인용·기억 확인 후 전송을 멈췄어요",
                        body = lockedRecallBlock.userFacingMessageKo,
                        tone = NoticeTone.WARN,
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2u)
                            .testTag("recall-send-block-notice"),
                    )
                }
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                if (lockReason == ProjectSessionComposerLockReason.AUTH_EXPIRED) {
                    NaraReconnectionNote(
                        draftCleared = true,
                        onReconnect = onReconnect ?: onRetry,
                        modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
                    )
                } else if (lockReason != ProjectSessionComposerLockReason.OFFLINE) {
                    Text(
                        text = if (isPastAttemptReadOnly) {
                            composerLockNoticeOverride ?: "지난 시도는 읽기 전용입니다. 새 말·답·멈춤·이어 가기는 할 수 없습니다."
                        } else {
                            projectSessionLockNoticeText(lockReason)
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u)
                            .then(
                                if (lockReason == ProjectSessionComposerLockReason.ARCHIVED) {
                                    Modifier.testTag("project-session-archived-notice")
                                } else {
                                    Modifier
                                },
                            ),
                    )
                }
            }
        } else {
            var showAttachmentSheet by remember(state.sessionId) { mutableStateOf(false) }
            val picker = rememberChatAttachmentPicker(
                onAttachmentReady = onAddAttachment,
                onError = onAttachmentError,
            )
            val questionSendBusy = state.sideChat.isSendingFollowUp || (canShowQuestionDock && state.sideChat.isSending)
            val composerBusy = state.isSending ||
                state.isContextHandoffInFlight ||
                state.starter.isRevalidatingForSend ||
                state.recall.isVerifyingForSend
            val selectedIssueRef = state.starter.selectedIssueRef
            val showRecallBanner = state.recall.attachedQuotes.isNotEmpty() ||
                state.recall.sendBlockReason != null ||
                state.recall.isVerifyingForSend
            val activeFollowUpNotice = if (canShowQuestionDock) {
                questionFollowUpNotice ?: state.sideChat.followUpErrorMessage
            } else {
                null
            }
            val starterNoticeBanner: (@Composable () -> Unit)? = when {
                activeFollowUpNotice != null -> {
                    {
                        NoticeBox(
                            title = "추가 질문을 보내지 못했어요",
                            body = activeFollowUpNotice,
                            tone = NoticeTone.WARN,
                            modifier = Modifier.testTag("question-followup-blocked-notice"),
                        )
                    }
                }
                state.starter.sendBlockNotice != null -> {
                    {
                        NoticeBox(
                            title = "이슈 확인 후 전송을 멈췄어요",
                            body = state.starter.sendBlockNotice,
                            tone = NoticeTone.WARN,
                            modifier = Modifier.testTag("starter_send_block_notice"),
                        )
                    }
                }
                state.composerNotice != null -> {
                    {
                        NoticeBox(
                            title = "문맥 압축",
                            body = state.composerNotice,
                            tone = NoticeTone.INFO,
                            modifier = Modifier.testTag("compact_notice"),
                        )
                    }
                }
                state.starter.draftNotice != null -> {
                    {
                        NoticeBox(
                            title = "초안 보호",
                            body = state.starter.draftNotice,
                            tone = NoticeTone.INFO,
                            modifier = Modifier.testTag("starter_draft_notice"),
                        )
                    }
                }
                else -> null
            }
            val lastMessageHasDecisionCard = state.messages.lastOrNull()?.genuiBlocks
                ?.any { block ->
                    val allowed = block as? com.agentflow.mobile.core.model.GenUiGateResult.Allowed
                        ?: return@any false
                    allowed.isOpen && (
                        allowed.payload.composed?.buttons?.isNotEmpty() == true ||
                            allowed.kind == com.agentflow.mobile.core.model.GenUiAllowedKind.FORM ||
                            allowed.kind == com.agentflow.mobile.core.model.GenUiAllowedKind.SELECT_LIST ||
                            allowed.kind == com.agentflow.mobile.core.model.GenUiAllowedKind.TOGGLE_GROUP
                        )
                } == true
            val hasBlockingQuestionOrChoice = state.messages.any { it.userQuestion?.isPending == true } ||
                (state.canSubmitChoice && lastMessageHasDecisionCard)
            val visibleFollowups = if (
                lockReason == null &&
                followupsEnabled &&
                session?.isArchived != true &&
                !isTurnActive &&
                !composerBusy &&
                !hasBlockingQuestionOrChoice &&
                state.attachments.isEmpty() &&
                state.inputText.isEmpty()
            ) {
                state.followups
            } else {
                null
            }
            if (lockReason == ProjectSessionComposerLockReason.OFFLINE) {
                Text(
                    text = "글은 남겨 두고, 이어지면 보낼 수 있어요",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    modifier = Modifier
                        .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u)
                        .testTag("composer-offline-draft-hint"),
                )
            }
            if (!isWideWorkTasksRail && pmWorkTasksAboveComposerSlot != null) {
                pmWorkTasksAboveComposerSlot()
            }
            UnifiedChatComposer(
                value = state.inputText,
                placeholder = composerPlaceholderOverride ?: if (state.messages.isEmpty()) {
                    "무엇을 할까요?"
                } else {
                    "이어서 시키기"
                },
                canSend = lockReason == null &&
                    !composerBusy &&
                    !questionSendBusy &&
                    (state.inputText.trim().isNotEmpty() || state.attachments.isNotEmpty()),
                isSending = composerBusy,
                onEdit = { next ->
                    if (questionFollowUpNotice != null) questionFollowUpNotice = null
                    onEditInput(next)
                },
                onSend = {
                    if (questionSendBusy || composerBusy) return@UnifiedChatComposer
                    if (canShowQuestionDock && activeDockState != null) {
                        val rawFollowUp = state.inputText
                        val trimmedFollowUp = rawFollowUp.trim()
                        val blockReason = when {
                            trimmedFollowUp.isEmpty() -> "추가 질문을 입력해 주세요."
                            state.attachments.isNotEmpty() -> "추가 질문에는 첨부 파일을 붙일 수 없어요. 첨부를 빼고 다시 보내 주세요."
                            state.recall.attachedQuotes.isNotEmpty() -> "추가 질문에는 인용을 붙일 수 없어요. 인용을 빼고 다시 보내 주세요."
                            effectiveOffline -> "오프라인이라 추가 질문을 보낼 수 없어요. 연결되면 다시 보내 주세요."
                            session?.isSideChat == true -> "이미 곁가지 대화에서는 다시 곁가지 질문을 시작할 수 없어요."
                            lockReason == ProjectSessionComposerLockReason.READ_ONLY -> "보기만 권한에서는 추가 질문을 보낼 수 없어요."
                            lockReason != null -> projectSessionLockNoticeText(lockReason)
                            !sideChatAvailable -> "현재 연결된 서버에서 읽기 전용 보조 대화(side_chat)를 지원하지 않아요. 글은 그대로 보존했어요."
                            !providerSupportsReadOnly -> "이 AI는 읽기 전용 모드를 지원하지 않아 추가 질문을 보낼 수 없어요. 글은 그대로 보존했어요."
                            else -> null
                        }
                        if (blockReason != null) {
                            questionFollowUpNotice = blockReason
                        } else {
                            questionFollowUpNotice = null
                            val formattedPrompt = formatQuestionSideChatPrompt(activeDockState, trimmedFollowUp)
                            if (onSendQuestionFollowUp != null) {
                                onSendQuestionFollowUp(rawFollowUp, formattedPrompt)
                            } else {
                                onOpenSideChat(formattedPrompt)
                            }
                        }
                    } else {
                        onSendMessage()
                    }
                },
                isRunning = isTurnActive,
                isStopping = state.isInterrupting,
                onStop = if (canInterrupt) openInterruptAlert else null,
                onOpenPlus = { showAttachmentSheet = true },
                onPickPhoto = picker.launchPhotoPicker,
                inputToolsSlot = liveSurfaceToolSlot,
                modelTargetId = state.sessionId,
                voiceContext = listOf(session?.projectId, scope),
                currentModel = session?.model,
                currentProvider = session?.provider,
                currentAccountId = session?.accountId,
                currentHostLoginInUse = session?.let { it.hostLoginInUse && it.accountId.isNullOrBlank() } == true,
                selectedModel = state.selectedModel,
                currentServiceTier = session?.serviceTier,
                showModelPicker = true,
                modelEnabled = lockReason == null && !composerBusy && !state.isContextHandoffInFlight && state.sessionId.isNotBlank(),
                onLoadModels = onLoadModels,
                onSelectModel = onSelectModel,
                onRefreshModels = onRefreshModels.takeIf { canSendRole },
                permission = autonomyLabelKo(session?.effectiveAutonomy ?: session?.autonomy)
                    ?.let {
                        ServerRunPermission.copy(
                            label = it,
                            isFullAllow = (session?.effectiveAutonomy ?: session?.autonomy)?.trim().equals("full", ignoreCase = true),
                        )
                    }
                    ?: ServerRunPermission,
                attachments = state.attachments,
                onRemoveAttachment = onRemoveAttachment,
                errorBanner = starterNoticeBanner,
                focusRequester = composerFocusRequester,
                cursorToEndRevision = state.starter.cursorToEndRevision,
                followupSuggestions = visibleFollowups?.suggestions.orEmpty(),
                followupItemId = visibleFollowups?.itemId.orEmpty(),
                followupsSendOnClick = followupsSendOnClick,
                onSendFollowup = onSendFollowup,
                headerContextSlot = selectedIssueRef?.let { ref ->
                    {
                        SelectedStarterIssueBanner(
                            ref = ref,
                            onClear = starterActions.onClearSelectedIssue,
                        )
                    }
                },
                recallContextSlot = if (showRecallBanner) {
                    {
                        AttachedQuotesComposerBanner(
                            quotes = state.recall.attachedQuotes,
                            sendBlockReason = state.recall.sendBlockReason,
                            isVerifying = state.recall.isVerifyingForSend,
                            isSending = state.isSending,
                            onRemoveQuote = recallActions.onRemoveAttachedQuote,
                            onDismissSendBlock = recallActions.onDismissSendBlock,
                        )
                    }
                } else {
                    null
                },
                onImeComposingChanged = starterActions.onImeComposingChanged,
                directoryTarget = state.sessionId.trim().takeIf { it.isNotEmpty() }?.let { ComposerDirectoryTarget.Session(it) },
                directoryProvider = ComposerDirectoryTarget.normalizeProviderId(state.selectedModel?.provider)
                    ?: ComposerDirectoryTarget.normalizeProviderId(session?.provider),
                compactVerticalPadding = canShowQuestionDock &&
                    bodyAvailableHeight <= NaraQuestionDockMetrics.compactLandscapeMaxHeight,
            )
            if (showAttachmentSheet) {
                val showSideChatEntry = sideChatAvailable && session?.isArchived != true && session?.isSideChat != true && !state.isDeleted
                val sideChatAllowed = canSendRole && providerSupportsReadOnly
                val sideChatSubtitle = when {
                    lockReason == ProjectSessionComposerLockReason.READ_ONLY -> "보기만 권한에서는 잠깐 물어보기를 쓸 수 없어요."
                    lockReason != null -> projectSessionLockNoticeText(lockReason)
                    !providerSupportsReadOnly -> "이 AI는 읽기 전용 모드를 지원하지 않아 잠깐 물어보기를 쓸 수 없어요."
                    else -> "원래 대화를 멈추지 않고 읽기 전용으로 따로 물어봅니다"
                }
                ChatAttachmentSheet(
                    onDismiss = { showAttachmentSheet = false },
                    onTakePhoto = picker.launchCamera,
                    onPickPhoto = picker.launchPhotoPicker,
                    onPickFile = picker.launchFilePicker,
                    onOpenRecallQuote = recallActions.onOpenSearchSheet,
                    showSideChat = showSideChatEntry,
                    sideChatEnabled = sideChatAllowed,
                    sideChatSubtitle = sideChatSubtitle,
                    onOpenSideChat = { onOpenSideChat("") },
                )
            }
        }
        }
        }
    if (isWideWorkTasksRail && pmWorkTasksRightRailSlot != null) {
        VerticalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
        Box(
            modifier = Modifier
                .width(300.dp)
                .fillMaxHeight(),
        ) {
            pmWorkTasksRightRailSlot()
        }
    }
    }
        if (state.sideChat.isOpen) {
            val sideChatCanSend = sideChatAvailable &&
                session?.isSideChat != true &&
                canSendRole &&
                providerSupportsReadOnly &&
                !effectiveOffline
            val sideChatBlockedReason = when {
                effectiveOffline -> "연결이 끊겨 있어요. 글은 그대로 남아 있어요."
                session?.isSideChat == true -> "이미 곁가지 대화에서는 다시 곁가지 질문을 시작할 수 없어요."
                !sideChatAvailable -> "현재 연결된 서버에서 읽기 전용 보조 대화(side_chat)를 지원하지 않아요. 글은 그대로 보존했어요."
                lockReason == ProjectSessionComposerLockReason.READ_ONLY -> "보기만 권한에서는 잠깐 물어보기를 보낼 수 없어요."
                lockReason != null -> projectSessionLockNoticeText(lockReason)
                !providerSupportsReadOnly -> "이 AI는 읽기 전용 모드를 지원하지 않아 잠깐 물어보기를 보낼 수 없어요."
                else -> null
            }
            SideChatSheet(
                draft = state.sideChat.draft,
                activeChildSessionId = state.sideChat.activeChildSessionId,
                messages = state.sideChat.messages,
                history = state.sideChat.history,
                isSending = state.sideChat.isSending || state.sideChat.isSendingFollowUp,
                errorMessage = state.sideChat.errorMessage,
                onEditDraft = onEditSideChatDraft,
                onSelectHistory = onSelectSideChat,
                onNewQuestion = onNewSideChatQuestion,
                onSend = onSendSideChat,
                onDismiss = onCloseSideChat,
                sendEnabled = sideChatCanSend,
                sendBlockedReason = sideChatBlockedReason,
                onInsertIntoParent = onInsertSideAnswer.takeIf {
                    canSendRole && session != null && !session.isArchived && !state.isDeleted
                },
            )
        }
        if (state.recall.isSearchSheetOpen) {
            OwnerRecallSearchSheet(
                recall = state.recall,
                scope = scope,
                isOffline = effectiveOffline,
                authExpired = authExpired,
                targetProjectId = session?.projectId,
                actions = recallActions,
            )
        }
        if (infoSheetOpen) {
            NaraSheet(
                title = "대화 정보",
                sheetId = "session-info:${state.sessionId}",
                onDismiss = { infoSheetOpen = false },
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                ) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    ) {
                        StatusPill(
                            text = session?.statusLabelKo ?: "대기",
                            tone = session?.statusTone ?: StatusTone.IDLE,
                        )
                        session?.linkedCardState?.let { CardStateBadge(it) }
                        session?.provider?.let { MonoTag(it) }
                        session?.model?.let { MonoTag(it) }
                    }
                    SessionMetaHeader(session?.autonomyLineKo, streamNote)
                    if (state.sessionId.isNotBlank() && !state.isDeleted && !isInaccessible) {
                        NaraRow(
                            title = "할 일",
                            leading = {
                                Icon(
                                    imageVector = DsIcons.Checklist,
                                    contentDescription = null,
                                    tint = tokens.fg2,
                                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                                )
                            },
                            onClick = {
                                infoSheetOpen = false
                                todoSheetOpen = true
                            },
                        )
                    }
                    if (onOpenHostResourcesSheet != null) {
                        val hostResourcesEnabled = !effectiveOffline && !hostResourcesState.offline
                        NaraRow(
                            title = "스레드",
                            leading = {
                                Icon(
                                    imageVector = DsIcons.Device,
                                    contentDescription = null,
                                    tint = if (hostResourcesEnabled) tokens.fg2 else tokens.fg4,
                                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                                )
                            },
                            onClick = if (hostResourcesEnabled) {
                                {
                                    infoSheetOpen = false
                                    onOpenHostResourcesSheet()
                                }
                            } else {
                                null
                            },
                        )
                    }
                    if (state.sessionId.isNotBlank()) {
                        FlowRow(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        ) {
                            SecondaryActionButton(
                                label = "이전 지시 찾기",
                                onClick = {
                                    infoSheetOpen = false
                                    recallActions.onOpenSearchSheet()
                                },
                                modifier = Modifier.testTag("project-session-recall-search-button"),
                            )
                            if (!state.isDeleted) compactAction?.invoke()
                        }
                        if (!state.isDeleted) compactActionNotices?.invoke()
                    }
                }
            }
        }
        if (todoSheetOpen) {
            SessionTodoSheet(
                sessionId = state.sessionId,
                state = state.workItems,
                canEdit = canSendRole && session?.isArchived != true,
                lockReason = lockReason,
                isArchived = session?.isArchived == true,
                actions = workItemsActions,
                onDismiss = { todoSheetOpen = false },
                streamNote = liveTodoNoteKo(sessionProvider),
            )
        }
        if (subagentSheetOpen && state.subagents.items.isNotEmpty()) {
            val agentRows = state.subagents.items.map { item ->
                val isStopping = item.itemId in state.subagents.stoppingItemIds
                val isStopRequested = item.itemId in state.subagents.stopRequestedItemIds
                val isStopUnknown = item.itemId in state.subagents.stopUnknownItemIds
                val canStop = com.agentflow.mobile.core.model.SubagentControlPolicy.canShowStopControl(
                    item = item,
                    canWrite = canSendRole && session?.isArchived != true,
                    isOffline = effectiveOffline,
                    authExpired = authExpired,
                    isArchived = session?.isArchived == true,
                    isStopping = isStopping,
                    isStopRequested = isStopRequested,
                    isStopUnknown = isStopUnknown,
                    parentTurnActive = parentTurnActive,
                )
                val effectivelyUnconfirmed = item.isEffectivelyUnconfirmed(parentTurnActive)
                val effectiveStatusLabel = item.effectiveStatusLabelKo(parentTurnActive)
                val status = when {
                    effectivelyUnconfirmed -> NaraAgentItemStatus.STOPPED
                    item.status == com.agentflow.mobile.core.model.SubagentStatus.IN_PROGRESS && item.waiting != null ->
                        NaraAgentItemStatus.STOPPED
                    item.status == com.agentflow.mobile.core.model.SubagentStatus.IN_PROGRESS ->
                        NaraAgentItemStatus.RUNNING
                    item.status == com.agentflow.mobile.core.model.SubagentStatus.COMPLETED ->
                        NaraAgentItemStatus.DONE
                    item.status == com.agentflow.mobile.core.model.SubagentStatus.CANCELLED ->
                        NaraAgentItemStatus.STOPPED
                    item.status == com.agentflow.mobile.core.model.SubagentStatus.FAILED ->
                        NaraAgentItemStatus.FAILED
                    else -> NaraAgentItemStatus.STOPPED
                }
                val statsParts = buildList {
                    item.stats?.durationMs?.let { ms ->
                        if (ms >= 1_000L) add(WorkingElapsedFormatter.format(ms)) else add("${ms}ms")
                    }
                    item.stats?.toolUses?.let { add("도구 ${it}회") }
                    item.stats?.totalTokens?.let { add("${it} tok") }
                }
                val metaParts = buildList {
                    add(effectiveStatusLabel)
                    if (!effectivelyUnconfirmed && item.status != com.agentflow.mobile.core.model.SubagentStatus.IN_PROGRESS) {
                        item.waiting?.let { add(it.labelKo) }
                    }
                    addAll(statsParts)
                    item.model?.takeIf { it.isNotBlank() }?.let { add(it) }
                    item.agentType?.takeIf { it.isNotBlank() }?.let { add(it) }
                }
                val detailFields = buildList {
                    add("상태" to effectiveStatusLabel)
                    if (!effectivelyUnconfirmed) {
                        item.waiting?.let { add("대기 사유" to it.labelKo) }
                    }
                    if (effectivelyUnconfirmed) add("확인 상태" to "확인할 수 없음")
                    item.model?.takeIf { it.isNotBlank() }?.let { add("모델" to it) }
                    item.agentType?.takeIf { it.isNotBlank() }?.let { add("유형" to it) }
                    item.stats?.durationMs?.let { ms ->
                        add("지난 시간" to if (ms >= 1_000L) WorkingElapsedFormatter.format(ms) else "${ms}ms")
                    }
                    item.stats?.toolUses?.let { add("도구 사용" to "${it}회") }
                    item.stats?.totalTokens?.let { add("토큰" to "$it tok") }
                    item.summary?.takeIf { it.isNotBlank() }?.let { add("요약" to it) }
                }
                val notice = state.subagents.noticesByItemId[item.itemId]
                val statusNote = when {
                    isStopUnknown -> NaraStoppedWorkCopy.STOP_UNKNOWN
                    isStopRequested -> NaraStoppedWorkCopy.STOP_REQUESTED
                    item.isActivelyRunning(parentTurnActive) && !canStop && !isStopping -> "관찰 전용"
                    else -> null
                }
                val elapsedLabel = item.stats?.durationMs?.let { ms ->
                    if (ms >= 1_000L) WorkingElapsedFormatter.format(ms) else "${ms}ms"
                }
                val logLines = buildList {
                    item.summary?.takeIf { it.isNotBlank() }?.let { summary ->
                        summary.lines().map(String::trim).filter(String::isNotEmpty).forEach { add(it) }
                    }
                    notice?.message?.takeIf { it.isNotBlank() }?.let { add(it) }
                }
                val canInstructAgent = canSendRole &&
                    session?.isArchived != true &&
                    item.controllable &&
                    status == NaraAgentItemStatus.RUNNING
                NaraAgentRowItem(
                    id = item.itemId,
                    title = item.title,
                    status = status,
                    meta = metaParts.joinToString(" · "),
                    detailFields = detailFields,
                    canStop = canStop,
                    isStopping = isStopping,
                    statusNote = statusNote,
                    noticeMessage = notice?.message,
                    isNoticeError = notice?.isError == true,
                    botSeed = item.itemId,
                    botName = item.agentType?.takeIf { it.isNotBlank() } ?: item.title,
                    elapsedLabel = elapsedLabel,
                    logLines = logLines,
                    canInstruct = canInstructAgent,
                )
            }
            NaraAgentsSheet(
                items = agentRows,
                onDismiss = {
                    subagentSheetOpen = false
                    selectedSubagentId = null
                },
                onStopAgent = subagentActions.onStopSubagent,
                onDismissNotice = subagentActions.onDismissNotice,
                onSendInstruction = if (canSendRole && session?.isArchived != true) {
                    { agentId, instruction ->
                        val agentTitle = state.subagents.items.firstOrNull { it.itemId == agentId }?.title.orEmpty()
                        val prefix = if (agentTitle.isNotBlank()) "[$agentTitle] " else ""
                        onEditInput(appendUnsentTextToDraft(state.inputText, "$prefix$instruction"))
                        onSendMessage()
                    }
                } else {
                    null
                },
                sheetId = "session-subagents:${state.sessionId}",
                listTestTag = "session-subagents-sheet",
                initialSelectedId = selectedSubagentId,
            )
        }
        liveSurfaceOverlaySlot?.invoke()
    }
    }
    }
}

internal fun appendUnsentTextToDraft(existingDraft: String, unsentText: String): String {
    val trimmedUnsent = unsentText.trim()
    if (trimmedUnsent.isEmpty()) return existingDraft
    return if (existingDraft.isBlank()) {
        trimmedUnsent
    } else {
        "${existingDraft.trimEnd()}\n$trimmedUnsent"
    }
}

@Composable
internal fun SessionMessageRow(
    message: ProjectSessionMessage,
    onChoiceSubmit: ((String) -> Unit)?,
    hiddenChoiceBlockIds: Set<String> = emptySet(),
    choiceOutcomeState: NaraQuestionOutcomeState? = null,
    choiceOutcomeNotice: String? = null,
    onCheckChoiceOutcome: (() -> Unit)? = null,
    sessionId: String = "",
    isSideChat: Boolean = false,
    projectId: String? = null,
    sessionRole: String = "agent",
    sessionTitle: String = "",
    answerActionEnabled: Boolean = false,
    answerActionBlockedReason: String? = null,
    isAnswerActionBusy: Boolean = false,
    onTellPm: ((projectId: String, sessionTitle: String, answerText: String) -> Unit)? = null,
    onExportSessionJson: ((suspend (String) -> Unit) -> Unit)? = null,
    isSessionActive: Boolean = false,
    onRestoreUnsent: ((String) -> Unit)? = null,
    onFollowUpQuote: ((String) -> Unit)? = null,
    onSideChatQuote: ((String) -> Unit)? = null,
    transcriptEntries: List<NaraTranscriptEntry> = emptyList(),
    onToast: ((ok: Boolean, message: String) -> Unit)? = null,
    htmlArtifacts: List<SessionArtifactSummary> = emptyList(),
    htmlPreviewsByArtifactId: Map<String, SessionHtmlPreviewState> = emptyMap(),
    htmlPreviewScopeKey: String = "",
) {
    val tokens = AgentFlowTokens.colors
    when {
        message.role == BotChatRole.USER -> {
            val bubbleShape = RoundedCornerShape(AgentFlowRadius.lg)
            val isQueued = message.turnState == SessionMessageTurnState.QUEUED
            val isCancelled = message.turnState == SessionMessageTurnState.CANCELLED
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                message.sideChatDelivery?.let { delivery ->
                    Text(
                        text = if (delivery.title.isEmpty()) "사이드 챗에서 온 말" else "사이드 챗에서 온 말 · ${delivery.title}",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.testTag("side_chat_delivery_${message.messageId}"),
                    )
                }
                BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
                    val maxBubbleWidth = minOf(maxWidth * 0.78f, 528.dp)
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End,
                    ) {
                        Box(
                            modifier = Modifier
                                .widthIn(max = maxBubbleWidth)
                                .clip(bubbleShape)
                                .background(if (isQueued || isCancelled) tokens.s1 else tokens.s2, bubbleShape)
                                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2_5u),
                        ) {
                            SelectionContainer {
                                Text(
                                    text = message.content,
                                    style = MaterialTheme.typography.bodyMedium.copy(
                                        fontSize = AgentFlowTypeScale.bodySize,
                                        fontWeight = FontWeight.Normal,
                                    ),
                                    color = if (isQueued || isCancelled) tokens.fg2 else tokens.fg,
                                )
                            }
                        }
                    }
                }
                val copyText = message.rawUserText?.trim()?.takeIf { it.isNotEmpty() }
                    ?: message.content.trim().takeIf { !message.hasAttachments && it.isNotEmpty() }
                if (copyText != null) {
                    SentMessageCopyButton(
                        text = copyText,
                        messageId = message.messageId,
                        onCopyResult = { ok, msg -> onToast?.invoke(ok, msg) },
                    )
                }
                if (isQueued) {
                    Text(
                        text = if (isSessionActive) "답변이 끝나면 이어서 볼게요" else "아직 보내지 않았어요",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                        modifier = Modifier.testTag("session-msg-queued-caption"),
                    )
                } else if (isCancelled) {
                    Text(
                        text = if (message.hasAttachments) {
                            "보내지 않은 말이에요. 첨부는 다시 골라 주세요."
                        } else {
                            "보내지 않은 말이에요."
                        },
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                        modifier = Modifier.testTag("session-msg-cancelled-caption"),
                    )
                    val restoreText = message.rawUserText ?: message.content.takeUnless { message.hasAttachments }
                    if (onRestoreUnsent != null && !restoreText.isNullOrBlank()) {
                        SecondaryActionButton(
                            label = "입력창에 넣기",
                            onClick = { onRestoreUnsent(restoreText) },
                            modifier = Modifier.testTag("session-msg-restore-button"),
                        )
                    }
                }
            }
        }
        message.role == BotChatRole.SYSTEM && message.noticeCode != null -> {
            val code = message.noticeCode.orEmpty()
            val handoff = message.contextHandoff
            if (code.equals(SESSION_CONTEXT_HANDOFF_NOTICE_CODE, ignoreCase = true) && handoff != null && handoff.hasChain) {
                Box(modifier = Modifier.fillMaxWidth().testTag("session-notice-$code")) {
                    NaraModelHandoffDivider(
                        state = handoff.toNaraModelHandoffState(providers = LocalProviderDirectory.current),
                    )
                }
            } else {
                val noticeTitle = when (code.lowercase()) {
                    "team_result_missing" -> "팀 결과 확인 필요"
                    "inline_media_omitted" -> "그림 제외 안내"
                    SESSION_CONTEXT_HANDOFF_NOTICE_CODE -> "컨텍스트 인계"
                    else -> if (message.noticeLevel == "warning") "주의 안내" else "알림"
                }
                NaraNote(
                    title = noticeTitle,
                    reason = message.content,
                    isError = message.isError,
                    tone = when {
                        message.isError -> NoticeTone.DANGER
                        message.noticeLevel == "warning" -> NoticeTone.WARN
                        else -> NoticeTone.INFO
                    },
                    modifier = Modifier.testTag("session-notice-$code"),
                )
            }
        }
        message.isError && message.errorCode.equals("inline_media_budget_exceeded", ignoreCase = true) -> {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("session-error-inline-media-budget"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                StatusPill("다시 시도 불가", StatusTone.FAILED)
                NaraNote(
                    title = "대화 그림 용량이 한도를 넘어 이어갈 수 없어요",
                    reason = message.content,
                    isError = true,
                    tone = NoticeTone.DANGER,
                )
            }
        }
        message.isError -> {
            NaraNote(
                title = "실행 오류",
                reason = message.content,
                isError = true,
            )
        }
        else -> {
            val clipboard = LocalClipboard.current
            val copyScope = rememberCoroutineScope()
            val selectionController = rememberNaraSelectionController()
            val notifyToast: (Boolean, String) -> Unit = { ok, msg -> onToast?.invoke(ok, msg) }
            val showTellPm = !projectId.isNullOrBlank() && sessionRole == "agent" && !isSideChat && onTellPm != null
            val menuGroups = if (message.content.isNotBlank()) {
                buildList {
                    val followItems = buildList {
                        if (onFollowUpQuote != null) {
                            add(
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
                            )
                        }
                        if (onSideChatQuote != null) {
                            add(
                                NaraAnswerMenuItem(
                                    id = "msg-aside",
                                    label = "사이드 채팅에서 질문",
                                    onClick = {
                                        if (selectionController.hasActiveSelection) {
                                            selectionController.captureSelectedText { selected ->
                                                selectionController.hide()
                                                onSideChatQuote(selected)
                                                notifyToast(true, NaraMessageActionCopy.SIDE_CHAT_SELECTED_TOAST)
                                            }
                                        } else {
                                            onSideChatQuote(message.content)
                                            notifyToast(true, NaraMessageActionCopy.SIDE_CHAT_SELECTED_TOAST)
                                        }
                                    },
                                ),
                            )
                        }
                        if (showTellPm) {
                            val pmProjectId = requireNotNull(projectId)
                            val tellPm = requireNotNull(onTellPm)
                            add(
                                NaraAnswerMenuItem(
                                    id = "msg-tell-pm",
                                    label = "PM에게 전달",
                                    subtitle = if (!answerActionEnabled && !answerActionBlockedReason.isNullOrBlank()) {
                                        answerActionBlockedReason
                                    } else {
                                        null
                                    },
                                    enabled = answerActionEnabled && !isAnswerActionBusy,
                                    onClick = { tellPm(pmProjectId, sessionTitle, message.content) },
                                ),
                            )
                        }
                    }
                    if (followItems.isNotEmpty()) {
                        add(NaraAnswerMenuGroup(title = "이어서 하기", items = followItems))
                    }
                    val copyItems = buildList {
                        add(
                            NaraAnswerMenuItem(
                                id = "msg-sel",
                                label = "선택 영역 복사",
                                enabled = selectionController.hasActiveSelection,
                                onClick = {
                                    selectionController.copySelectedText()
                                    selectionController.hide()
                                },
                            ),
                        )
                        add(
                            NaraAnswerMenuItem(
                                id = "msg-copy",
                                label = "답변 복사",
                                onClick = {
                                    copyScope.launch {
                                        copyTextHonestly(clipboard, message.content, notifyToast)
                                    }
                                },
                            ),
                        )
                        add(
                            NaraAnswerMenuItem(
                                id = "msg-md",
                                label = "대화 전체 · Markdown",
                                onClick = {
                                    val entries = transcriptEntries.ifEmpty {
                                        listOf(
                                            NaraTranscriptEntry(
                                                role = "assistant",
                                                speaker = "어시스턴트",
                                                text = message.displayContent,
                                            ),
                                        )
                                    }
                                    copyScope.launch {
                                        copyTextHonestly(clipboard, formatTranscriptMarkdown(entries), notifyToast)
                                    }
                                },
                            ),
                        )
                        if (sessionId.isNotBlank() && onExportSessionJson != null) {
                            add(
                                NaraAnswerMenuItem(
                                    id = "msg-json",
                                    label = "대화 전체 · JSON",
                                    enabled = !isAnswerActionBusy,
                                    onClick = {
                                        onExportSessionJson { jsonText ->
                                            val copied = copyTextHonestly(clipboard, jsonText) { _, _ -> }
                                            if (!copied) {
                                                error(NaraMessageActionCopy.COPY_FAILURE)
                                            }
                                        }
                                    },
                                ),
                            )
                        }
                        if (sessionId.isNotBlank()) {
                            add(
                                NaraAnswerMenuItem(
                                    id = "msg-session-id",
                                    label = "세션 ID 복사",
                                    onClick = {
                                        copyScope.launch {
                                            copyTextHonestly(clipboard, sessionId, notifyToast)
                                        }
                                    },
                                ),
                            )
                        }
                    }
                    add(NaraAnswerMenuGroup(title = "복사하기", items = copyItems))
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
                modifier = Modifier.testTag("nara-assistant-msg"),
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(vertical = AgentFlowSpacing.s1u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    Text(
                        text = "어시스턴트",
                        style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg3,
                    )
                    val (reportBlocks, otherBlocks) = remember(message.genuiBlocks) {
                        partitionInlineReportBlocks(message.genuiBlocks)
                    }
                    if (reportBlocks.isNotEmpty()) {
                        NaraInlineReportGroup(blocks = reportBlocks)
                    }
                    NaraSelectionQuoteScope(
                        controller = selectionController,
                        onQuoteSelected = onFollowUpQuote?.let { quote ->
                            { selected ->
                                quote(selected)
                                notifyToast(true, NaraMessageActionCopy.QUOTE_SELECTED_TOAST)
                            }
                        },
                        onSideChatSelected = onSideChatQuote?.let { sideChat ->
                            { selected ->
                                sideChat(selected)
                                notifyToast(true, NaraMessageActionCopy.SIDE_CHAT_SELECTED_TOAST)
                            }
                        },
                        onCopyResult = notifyToast,
                    ) {
                        MarkdownText(
                            text = message.displayContent,
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg,
                        )
                    }
                    val hasVisibleChoiceBlock = otherBlocks.any { block ->
                        val allowed = block as? GenUiGateResult.Allowed ?: return@any false
                        allowed.id !in hiddenChoiceBlockIds &&
                            allowed.blockId !in hiddenChoiceBlockIds &&
                            allowed.isOpen &&
                            (
                                allowed.payload.composed?.buttons?.isNotEmpty() == true ||
                                    allowed.kind == GenUiAllowedKind.FORM ||
                                    allowed.kind == GenUiAllowedKind.SELECT_LIST ||
                                    allowed.kind == GenUiAllowedKind.TOGGLE_GROUP
                                )
                    }
                    otherBlocks.forEach { block ->
                        val allowed = block as? GenUiGateResult.Allowed
                        val isHidden = allowed != null && (
                            allowed.id in hiddenChoiceBlockIds ||
                                allowed.blockId in hiddenChoiceBlockIds
                            )
                        if (!isHidden) {
                            SessionChoiceBlock(block = block, onSubmit = onChoiceSubmit)
                        }
                    }
                    if (hasVisibleChoiceBlock) {
                        if (choiceOutcomeState != null) {
                            val isChecking = choiceOutcomeState.state == NaraQuestionCheckFirstState.CHECKING
                            val isError = choiceOutcomeState.state == NaraQuestionCheckFirstState.ERROR
                            val body = when (choiceOutcomeState.state) {
                                NaraQuestionCheckFirstState.CHECKING -> NaraQuestionDockCopy.CHECKING_NOTICE
                                NaraQuestionCheckFirstState.ERROR ->
                                    choiceOutcomeState.message?.takeIf { it.isNotBlank() } ?: NaraQuestionDockCopy.CHECK_FAILED_NOTICE
                                NaraQuestionCheckFirstState.IDLE ->
                                    choiceOutcomeState.message?.takeIf { it.isNotBlank() } ?: NaraQuestionDockCopy.UNKNOWN_OUTCOME_NOTICE
                            }
                            NoticeBox(
                                title = if (isChecking) NaraQuestionDockCopy.CHECKING_ACTION else "전송 결과 확인 필요",
                                body = body,
                                tone = if (isError) NoticeTone.DANGER else NoticeTone.WARN,
                                modifier = Modifier.testTag("session-choice-outcome-notice-${message.messageId}"),
                            )
                            PrimaryActionButton(
                                label = if (isChecking) NaraQuestionDockCopy.CHECKING_ACTION else NaraQuestionDockCopy.CHECK_FIRST_ACTION,
                                onClick = { onCheckChoiceOutcome?.invoke() },
                                enabled = onCheckChoiceOutcome != null && !isChecking,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .testTag("session-choice-check-first-${message.messageId}"),
                            )
                        } else if (!choiceOutcomeNotice.isNullOrBlank()) {
                            NoticeBox(
                                title = "확인 결과",
                                body = choiceOutcomeNotice,
                                tone = NoticeTone.INFO,
                                modifier = Modifier.testTag("session-choice-outcome-notice-${message.messageId}"),
                            )
                        }
                    }
                    if (htmlArtifacts.isNotEmpty()) {
                        SessionHtmlArtifactCards(
                            sessionId = sessionId,
                            threadId = message.threadId,
                            itemId = message.messageId,
                            artifacts = htmlArtifacts,
                            previewsByArtifactId = htmlPreviewsByArtifactId,
                            scopeKey = htmlPreviewScopeKey,
                        )
                    }
                }
            }
        }
    }
}

@Composable
internal fun SessionChoiceBlock(block: GenUiGateResult, onSubmit: ((String) -> Unit)?) {
    val allowed = block as? GenUiGateResult.Allowed
    if (allowed != null && allowed.kind == GenUiAllowedKind.FORM && allowed.payload.sessionInput) {
        val fields = allowed.payload.fields
        val values = rememberGenUiFormValues(allowed.id, fields)
        val active = onSubmit != null && allowed.isOpen
        GenUiFrame(
            result = allowed,
            formValues = values,
            modifier = Modifier.hidesScrollToEnd(active),
            formEnabled = active,
        )
        PrimaryActionButton(
            label = allowed.submitLabel ?: "보내기",
            onClick = {
                if (active) onSubmit?.invoke(buildString {
                    append(allowed.title)
                    for (field in fields) append("\n${field.label}: ${values[field.id].orEmpty().trim()}")
                })
            },
            modifier = Modifier.fillMaxWidth().hidesScrollToEnd(active),
            enabled = active && fields.any { !values[it.id].isNullOrBlank() } &&
                fields.none { it.required && values[it.id].isNullOrBlank() },
        )
        return
    }
    val selectable = allowed != null && allowed.kind == GenUiAllowedKind.SELECT_LIST
    var selectedId by remember(allowed?.id) { mutableStateOf<String?>(null) }
    val isFinished = allowed != null && !allowed.isOpen
    val enabled = selectable && onSubmit != null && !isFinished
    val selected = allowed?.payload?.options?.firstOrNull { it.id == selectedId }
    if (allowed != null && allowed.kind == GenUiAllowedKind.COMPOSED) {
        val active = onSubmit != null && allowed.isOpen
        val uriHandler = LocalUriHandler.current
        GenUiFrame(
            result = allowed,
            modifier = Modifier.hidesScrollToEnd(active),
            onComposedReply = onSubmit.takeIf { active },
            onOpenUrl = { url -> runCatching { uriHandler.openUri(url) } },
        )
        return
    }
    GenUiFrame(
        result = block,
        selectedOptionId = selected?.id,
        optionsEnabled = enabled,
        onOptionSelected = { _, optionId -> if (enabled) selectedId = optionId },
        modifier = Modifier.hidesScrollToEnd(enabled),
    )
    if (selectable) {
        PrimaryActionButton(
            label = allowed?.submitLabel ?: "선택",
            onClick = { selected?.let { onSubmit?.invoke(it.displayName) } },
            modifier = Modifier.fillMaxWidth().hidesScrollToEnd(enabled),
            enabled = enabled && selected != null,
        )
    }
}

@Composable
internal fun ProjectSessionEarlierTurnsControl(
    hasEarlierTurns: Boolean,
    earlierTurnsCount: Int,
    earlierTurnsState: EarlierTurnsState,
    errorMessage: String?,
    disabled: Boolean,
    hasSearchWindow: Boolean,
    onLoadEarlierTurns: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(vertical = AgentFlowSpacing.s1u)
            .testTag("earlier-turns-control"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        when (earlierTurnsState) {
            EarlierTurnsState.LOADING -> {
                Row(
                    modifier = Modifier
                        .heightIn(min = NaraTouchMetrics.touchTarget)
                        .padding(horizontal = AgentFlowSpacing.s3u)
                        .testTag("earlier-turns-loading"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                        strokeWidth = AgentFlowBorder.thick,
                        color = tokens.fg3,
                    )
                    Text(
                        text = "이전 턴을 불러오는 중...",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                }
            }
            EarlierTurnsState.START_REACHED -> {
                Text(
                    text = "대화의 시작이에요",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    modifier = Modifier
                        .padding(vertical = AgentFlowSpacing.s1u)
                        .testTag("earlier-turns-start"),
                )
            }
            EarlierTurnsState.FAILED -> {
                NaraNote(
                    title = "이전 턴을 불러오지 못했어요",
                    reason = errorMessage ?: "잠시 후 다시 시도해 주세요.",
                    actionLabel = "다시 시도",
                    onAction = if (disabled) null else onLoadEarlierTurns,
                    isError = true,
                    modifier = Modifier.testTag("earlier-turns-failed"),
                )
            }
            EarlierTurnsState.IDLE,
            EarlierTurnsState.LOADED,
            -> {
                if (hasEarlierTurns) {
                    val label = if (earlierTurnsCount > 0) {
                        "이전 턴 더 보기 (${earlierTurnsCount})"
                    } else {
                        "이전 턴 더 보기"
                    }
                    SecondaryActionButton(
                        label = label,
                        onClick = onLoadEarlierTurns,
                        enabled = !disabled,
                        modifier = Modifier.testTag("earlier-turns-button"),
                    )
                }
            }
        }
        if (hasSearchWindow && hasEarlierTurns) {
            SearchWindowLine("찾은 메시지와 최근 대화만 불러왔어요.")
        }
    }
}
