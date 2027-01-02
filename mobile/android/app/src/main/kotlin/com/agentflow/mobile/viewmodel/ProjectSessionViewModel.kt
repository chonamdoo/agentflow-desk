package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.designsystem.components.nara.NaraModelHandoffHop
import com.agentflow.mobile.core.designsystem.components.nara.NaraModelHandoffState
import com.agentflow.mobile.core.designsystem.components.nara.NaraModelHandoffStatus
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionCheckFirstState
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDockCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionOutcomeState
import com.agentflow.mobile.core.model.ApproveRecallMemoryInput
import com.agentflow.mobile.core.model.AttachedQuoteDraft
import com.agentflow.mobile.core.model.AutomaticReturn
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.CompactCommand
import com.agentflow.mobile.core.model.CompletionCheck
import com.agentflow.mobile.core.model.ContextHandoffEligibility
import com.agentflow.mobile.core.model.ContextHandoffHop
import com.agentflow.mobile.core.model.ContextHandoffRequest
import com.agentflow.mobile.core.model.SessionContextHandoff
import com.agentflow.mobile.core.model.SessionContextHandoffPolicy
import com.agentflow.mobile.core.model.ConversationRecallApiException
import com.agentflow.mobile.core.model.ConversationRecallBlockReason
import com.agentflow.mobile.core.model.ConversationRecallContract
import com.agentflow.mobile.core.model.ConversationRecallPolicy
import com.agentflow.mobile.core.model.CreateSessionWorkItemRequest
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.FailoverTimelineCopy
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NaraQuestionSource
import com.agentflow.mobile.core.model.OwnerItemSource
import com.agentflow.mobile.core.model.OwnerTranscriptSearchHit
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.SESSION_CONTEXT_HANDOFF_NOTICE_CODE
import com.agentflow.mobile.core.model.SessionLimitState
import com.agentflow.mobile.core.model.SessionMessageTurnState
import com.agentflow.mobile.core.model.SessionSendException
import com.agentflow.mobile.core.model.TurnTiming
import com.agentflow.mobile.core.model.WorktreeConflictNotice
import com.agentflow.mobile.core.model.matchesA2UiExpressReply
import com.agentflow.mobile.core.model.QuoteRef
import com.agentflow.mobile.core.model.RecallMemory
import com.agentflow.mobile.core.model.ReportedTodoList
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemConflictException
import com.agentflow.mobile.core.model.SessionWorkItemHistoryEntry
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.core.model.SessionWorkItemsSnapshot
import com.agentflow.mobile.core.model.StarterIssueConflictKind
import com.agentflow.mobile.core.model.StarterIssueForbiddenKind
import com.agentflow.mobile.core.model.StarterIssueItem
import com.agentflow.mobile.core.model.StarterIssueRef
import com.agentflow.mobile.core.model.StarterIssueRevalidationResult
import com.agentflow.mobile.core.model.StarterIssueRevalidationStatus
import com.agentflow.mobile.core.model.StarterIssuesListResult
import com.agentflow.mobile.core.model.StarterIssuesStatus
import com.agentflow.mobile.core.model.TransitionSessionWorkItemRequest
import com.agentflow.mobile.domain.mvi.ComposerDraftSnapshot
import com.agentflow.mobile.domain.mvi.formatUserFacingNetworkError
import com.agentflow.mobile.domain.recall.ConversationRecallRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SessionOverviewRepository
import com.agentflow.mobile.domain.repository.SessionParityRepository
import com.agentflow.mobile.domain.repository.SessionWorkItemsRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.starter.StarterDraftComposerState
import com.agentflow.mobile.domain.starter.StarterDraftInsertionOutcome
import com.agentflow.mobile.domain.starter.StarterIssuesDraftPolicy
import com.agentflow.mobile.domain.starter.StarterIssuesRepository
import com.agentflow.mobile.domain.starter.StarterIssuesRequestGuard
import com.agentflow.mobile.domain.starter.StarterPreSendOutcome
import com.agentflow.mobile.domain.subagent.SubagentControlCoordinator
import com.agentflow.mobile.domain.subagent.SubagentStopBeginResult
import com.agentflow.mobile.domain.subagent.SubagentUiState
import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import com.agentflow.mobile.ui.screens.ProjectSessionStarterCopy
import com.agentflow.mobile.ui.screens.NaraHeldQueueCopy
import dagger.hilt.android.lifecycle.HiltViewModel
import java.io.IOException
import java.security.MessageDigest
import java.util.UUID
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableMap
import kotlinx.collections.immutable.toImmutableSet
import kotlinx.serialization.SerializationException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlin.math.abs

@Immutable
data class SessionWorkItemsUiState(
    val items: ImmutableList<SessionWorkItem> = persistentListOf(),
    val history: ImmutableList<SessionWorkItemHistoryEntry> = persistentListOf(),
    val completionAuthority: String = SessionWorkItemsSnapshot.DEFAULT_COMPLETION_AUTHORITY,
    val isRunDoneTruth: Boolean = false,
    val isLoading: Boolean = false,
    val isMutating: Boolean = false,
    val showHistory: Boolean = false,
    val isLoadingHistory: Boolean = false,
    val historyFilterItemId: String? = null,
    val noticeMessage: String? = null,
    val errorMessage: String? = null,
    val isLoadedOnce: Boolean = false,
    val createSuccessSeq: Long = 0L,
    val createSuccessFromTodoSheet: Boolean = false,
    val transitionSuccessSeq: Long = 0L,
    val lastTransitionedItemId: String? = null,
)

@Immutable
data class SessionWorkItemsActions(
    val onRefresh: () -> Unit = {},
    val onCreateItem: (title: String, assignee: String?, constraint: String?) -> Unit = { _, _, _ -> },
    val onCreateTodoSheetItem: (title: String, assignee: String?, constraint: String?) -> Unit = { _, _, _ -> },
    val onTransitionItem: (itemId: String, targetStatus: SessionWorkItemStatus, evidenceRef: String?) -> Unit = { _, _, _ -> },
    val onToggleHistory: (itemId: String?) -> Unit = {},
    val onDismissNotice: () -> Unit = {},
)

@Immutable
data class ProjectSessionStarterUiState(
    val isLoading: Boolean = false,
    val isLoadedOnce: Boolean = false,
    val loadedProjectId: String? = null,
    val status: StarterIssuesStatus? = null,
    val repo: String? = null,
    val syncedAt: String? = null,
    val items: ImmutableList<StarterIssueItem> = persistentListOf(),
    val selectedIssueRef: StarterIssueRef? = null,
    val detailIssue: StarterIssueItem? = null,
    val isGuideOpen: Boolean = false,
    val isHidden: Boolean = false,
    val isImeComposing: Boolean = false,
    val isRevalidatingForSend: Boolean = false,
    val draftNotice: String? = null,
    val sendBlockStatus: StarterIssueRevalidationStatus? = null,
    val sendBlockNotice: String? = null,
    val errorCode: String? = null,
    val forbiddenKind: StarterIssueForbiddenKind? = null,
    val conflictKind: StarterIssueConflictKind? = null,
    val cursorToEndRevision: Int = 0,
)

@Immutable
data class ProjectSessionStarterActions(
    val onSelectUsageExample: (String) -> Unit = {},
    val onSelectIssueForDraft: (StarterIssueItem) -> Unit = {},
    val onOpenIssueDetail: (StarterIssueItem?) -> Unit = {},
    val onClearSelectedIssue: () -> Unit = {},
    val onToggleGuide: (Boolean) -> Unit = {},
    val onSetHidden: (Boolean) -> Unit = {},
    val onRefreshIssues: () -> Unit = {},
    val onDismissNotice: () -> Unit = {},
    val onImeComposingChanged: (Boolean) -> Unit = {},
)

@Immutable
data class ProjectSessionQueueActions(
    val onSendNow: (messageId: String) -> Unit = {},
    val onKeepAfterTurn: (messageId: String) -> Unit = {},
    val onCancel: (messageId: String) -> Unit = {},
)

@Immutable
data class ProjectSessionSubagentActions(
    val onStopSubagent: (itemId: String) -> Unit = {},
    val onDismissNotice: (itemId: String) -> Unit = {},
)

@Immutable
data class SideChatUiState(
    val isOpen: Boolean = false,
    val activeChildSessionId: String? = null,
    val draft: String = "",
    val messages: ImmutableList<ProjectSessionMessage> = persistentListOf(),
    val history: ImmutableList<ProjectSessionSummary> = persistentListOf(),
    val isSending: Boolean = false,
    val isSendingFollowUp: Boolean = false,
    val errorMessage: String? = null,
    val followUpErrorMessage: String? = null,
)

@Immutable
data class SessionFailoverNotice(
    val event: DeskRealtimeEvent.ProviderFailover,
    val afterMessageId: String?,
)

enum class SessionCompactionPhase {
    IDLE,
    BUSY,
    DONE,
    FAILED,
    INTERRUPTED,
}

enum class EarlierTurnsState {
    IDLE,
    LOADING,
    LOADED,
    START_REACHED,
    FAILED,
}

@Immutable
data class SessionCompactionUiState(
    val phase: SessionCompactionPhase = SessionCompactionPhase.IDLE,
    val error: String? = null,
    val focus: String? = null,
    val requestSeq: Long = 0L,
    val anchorMessageId: String? = null,
    val anchorCaptured: Boolean = false,
)

@Immutable
data class ProjectSessionUiState(
    val sessionId: String = "",
    val projectName: String = "",
    val projectMode: ProjectMode? = null,
    val session: ProjectSessionSummary? = null,
    val messages: ImmutableList<ProjectSessionMessage> = persistentListOf(),
    val inputText: String = "",
    val attachments: ImmutableList<ChatAttachmentDraft> = persistentListOf(),
    val selectedModel: ChatModelOption? = null,
    val isLoading: Boolean = false,
    val isSending: Boolean = false,
    val isInterrupting: Boolean = false,
    val sendingAttachmentCount: Int = 0,
    val liveProgressLabel: String? = null,
    val turnStartedAtEpochMs: Long? = null,
    val scrollToLatestSignal: Int = 0,
    val errorMessage: String? = null,
    val isConnectionLost: Boolean = false,
    val isReconnecting: Boolean = false,
    val isDeleted: Boolean = false,
    val submittedChoiceMessageId: String? = null,
    val choiceOutcomeStates: ImmutableMap<String, NaraQuestionOutcomeState> = persistentMapOf(),
    val choiceOutcomeNotices: ImmutableMap<String, String> = persistentMapOf(),
    val followSessionId: String? = null,
    val continuedSessionId: String? = null,
    val workItems: SessionWorkItemsUiState = SessionWorkItemsUiState(),
    val starter: ProjectSessionStarterUiState = ProjectSessionStarterUiState(),
    val recall: ProjectSessionRecallUiState = ProjectSessionRecallUiState(),
    val subagents: SubagentUiState = SubagentUiState(),
    val historyEpoch: Int = 0,
    val awaitingRefresh: Boolean = false,
    val resumesAtMessageId: String? = null,
    val hasEarlierTurns: Boolean = false,
    val earlierTurnsCount: Int = 0,
    val oldestTurnId: String? = null,
    val earlierTurnsState: EarlierTurnsState = EarlierTurnsState.IDLE,
    val earlierTurnsError: String? = null,
    val reportedTodo: ReportedTodoList? = null,
    val activeTodoPlan: com.agentflow.mobile.core.model.ActiveTodoPlan? = null,
    val workTasks: com.agentflow.mobile.core.model.WorkTaskListSnapshot? = null,
    val activeTodoPlanOuterTurnState: com.agentflow.mobile.core.model.TodoOuterTurnState? = null,
    val queuedMessages: ImmutableList<com.agentflow.mobile.core.model.QueuedSessionMessage> = persistentListOf(),
    val heldQueuedMessageIds: kotlinx.collections.immutable.ImmutableSet<String> = persistentSetOf(),
    val busyQueuedMessageIds: kotlinx.collections.immutable.ImmutableSet<String> = persistentSetOf(),
    val queueNoticeMessage: String? = null,
    val sideChat: SideChatUiState = SideChatUiState(),
    val followups: com.agentflow.mobile.core.model.FollowupList? = null,
    val errorHttpStatus: Int? = null,
    val errorCode: String? = null,
    val completionChecks: ImmutableList<CompletionCheck> = persistentListOf(),
    val automaticReturns: ImmutableList<AutomaticReturn> = persistentListOf(),
    val reloadCount: Int = 0,
    val composerNotice: String? = null,
    val compaction: SessionCompactionUiState = SessionCompactionUiState(),
    val limitState: SessionLimitState? = null,
    val limitCheckedAtEpochMs: Long? = null,
    val turnTiming: TurnTiming? = null,
    val worktreeConflicts: ImmutableList<WorktreeConflictNotice> = persistentListOf(),
    val failoverNotice: SessionFailoverNotice? = null,
    val modelHandoffState: NaraModelHandoffState? = null,
    val isContextHandoffInFlight: Boolean = false,
) {
    val lastSentMessageIndex: Int
        get() = messages.indexOfLast { it.turnState.isSent }

    val lastSentMessage: ProjectSessionMessage?
        get() = messages.lastOrNull { it.turnState.isSent }

    val canSubmitChoice: Boolean
        get() = !isSending &&
            lastSentMessage?.messageId != submittedChoiceMessageId &&
            lastSentMessage?.messageId !in choiceOutcomeStates &&
            session?.isActiveTurn != true &&
            session?.isArchived != true &&
            liveProgressLabel.isNullOrBlank() &&
            lastSentMessage?.role == BotChatRole.ASSISTANT
}

@HiltViewModel
class ProjectSessionViewModel internal constructor(
    private val repository: ProjectSessionRepository,
    private val realtimeRepository: DeskRealtimeRepository? = null,
    private val workItemsRepository: SessionWorkItemsRepository? = null,
    private val hostRepository: HostConnectionRepository? = null,
    private val sessionExpiry: SessionExpiry? = null,
    private val starterIssuesRepository: StarterIssuesRepository? = null,
    private val recallRepository: ConversationRecallRepository? = null,
    private val activePollIntervalMs: Long = ACTIVE_POLL_INTERVAL_MS,
    private val idlePollIntervalMs: Long = IDLE_POLL_INTERVAL_MS,
    private val maxActivePolls: Int = MAX_ACTIVE_POLLS,
    private val clockMs: () -> Long = System::currentTimeMillis,
    private val compactRepository: SessionParityRepository? = null,
    private val sessionOverviewRepository: SessionOverviewRepository? = null,
) : ViewModel() {

    @Inject
    constructor(
        repository: ProjectSessionRepository,
        realtimeRepository: DeskRealtimeRepository,
        workItemsRepository: SessionWorkItemsRepository,
        hostRepository: HostConnectionRepository,
        sessionExpiry: SessionExpiry,
        starterIssuesRepository: StarterIssuesRepository,
        recallRepository: ConversationRecallRepository,
        compactRepository: SessionParityRepository,
        sessionOverviewRepository: SessionOverviewRepository,
    ) : this(
        repository = repository,
        realtimeRepository = realtimeRepository,
        workItemsRepository = workItemsRepository,
        hostRepository = hostRepository,
        sessionExpiry = sessionExpiry,
        starterIssuesRepository = starterIssuesRepository,
        recallRepository = recallRepository,
        activePollIntervalMs = ACTIVE_POLL_INTERVAL_MS,
        idlePollIntervalMs = IDLE_POLL_INTERVAL_MS,
        maxActivePolls = MAX_ACTIVE_POLLS,
        clockMs = System::currentTimeMillis,
        compactRepository = compactRepository,
        sessionOverviewRepository = sessionOverviewRepository,
    )

    private var requestedWorktreeConflictsKey: String? = null
    private var loadedWorktreeConflictsKey: String? = null
    private var worktreeConflictsLoadedAtMs = 0L
    private var worktreeConflictsJob: Job? = null

    private enum class LoadOutcome {
        APPLIED,
        SUPERSEDED,
        FAILED,
    }

    private val mutableState = MutableStateFlow(ProjectSessionUiState())
    val state: StateFlow<ProjectSessionUiState> = mutableState.asStateFlow()

    private val mutableToolApprovalChanges = MutableSharedFlow<String>(
        extraBufferCapacity = 1,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )
    val toolApprovalChanges: SharedFlow<String> = mutableToolApprovalChanges.asSharedFlow()

    private val mutableSecretRequestChanges = MutableSharedFlow<SecretRequestChange>(
        extraBufferCapacity = 32,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )
    val secretRequestChanges: SharedFlow<SecretRequestChange> = mutableSecretRequestChanges.asSharedFlow()

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = effectChannel.receiveAsFlow()

    private data class PendingSend(
        val sessionId: String,
        val submittedText: String,
        val submittedAttachmentIds: Set<String>,
        val preservesDraft: Boolean,
        val submittedQuoteRefs: Set<QuoteRef> = emptySet(),
        val submittedExcludeMemoryIds: Set<String> = emptySet(),
    )

    private data class PendingCreateFingerprint(
        val sessionId: String,
        val title: String,
        val assignee: String?,
        val verbatimConstraint: String?,
    )

    private data class PendingRecallSendFingerprint(
        val sessionId: String,
        val text: String,
        val attachmentIds: Set<String>,
        val quoteRefs: List<QuoteRef>,
        val excludeMemoryIds: List<String>,
    )

    private data class PendingRecallSend(
        val fingerprint: PendingRecallSendFingerprint,
        val clientMessageId: String,
    )

    private data class SessionDraft(
        val composer: ComposerDraftSnapshot = ComposerDraftSnapshot(),
        val attachedQuotes: ImmutableList<AttachedQuoteDraft> = persistentListOf(),
        val excludedMemoryIds: ImmutableSet<String> = persistentSetOf(),
        val recallHostKey: String? = null,
    ) {
        val hasContent: Boolean
            get() = composer.hasContent || attachedQuotes.isNotEmpty() || excludedMemoryIds.isNotEmpty()

        fun withoutRecall(): SessionDraft = copy(
            attachedQuotes = persistentListOf(),
            excludedMemoryIds = persistentSetOf(),
            recallHostKey = null,
        )
    }

    private var loadJob: Job? = null
    private var earlierTurnsJob: Job? = null
    private var earlierTurnsGeneration: Long = 0L
    private var pollJob: Job? = null
    private var pollJobIsActiveMode: Boolean = false
    private var sideChatPollJob: Job? = null
    private var sideChatScopeGeneration: Long = 0L
    private var sideChatRequestGeneration: Long = 0L
    private var expectActivePollsRemaining: Int = 0
    private var realtimeJob: Job? = null
    private var workItemsJob: Job? = null
    private var workItemsMutationJob: Job? = null
    private var workItemsHistoryJob: Job? = null
    private var starterIssuesJob: Job? = null
    private var starterRevalidationJob: Job? = null
    private var recallCapabilitiesJob: Job? = null
    private var recallSearchJob: Job? = null
    private var recallSourceJob: Job? = null
    private var recallApproveJob: Job? = null
    private var recallMemoriesJob: Job? = null
    private var recallRevokeJob: Job? = null
    private var recallVerifyJob: Job? = null
    private val starterRequestGuard = StarterIssuesRequestGuard()
    private var workItemsGeneration: Long = 0L
    private var workItemsHistoryGeneration: Long = 0L
    private var workItemsSessionEpoch: Long = 0L
    private var recallEpoch: Long = 0L
    private var recallVerifySeq: Long = 0L
    private var pendingCreateFingerprint: PendingCreateFingerprint? = null
    private var pendingCreateIdempotencyKey: String? = null
    private data class FailedModelHandoffRetry(
        val sessionId: String,
        val text: String,
        val attachments: List<ChatAttachmentDraft>,
        val preservesDraft: Boolean,
        val choiceMessageId: String?,
        val quoteRefs: List<QuoteRef>,
        val excludeMemoryIds: List<String>,
        val clientMessageId: String,
    )

    private data class FailedContextHandoffRequest(
        val sessionId: String,
        val selection: ChatModelOption,
        val note: String?,
        val providers: ProviderDirectory,
    )

    private var selectedModelBaseProvider: String? = null
    private var selectedModelBaseModel: String? = null
    private var selectedModelBaseAccountId: String? = null
    private var failedModelHandoffRetry: FailedModelHandoffRetry? = null
    private var failedContextHandoffRequest: FailedContextHandoffRequest? = null
    private var contextHandoffJob: Job? = null
    private val pendingRecallSends = mutableMapOf<String, PendingRecallSend>()
    private val seenCancelledChoices = mutableMapOf<Pair<String, String>, MutableSet<String>>()
    private val choiceClientMessageIds = mutableMapOf<Triple<String, String, String>, String>()
    private val unconfirmedExpressReplies = mutableMapOf<String, Pair<String, String>>()
    private var choiceOutcomeScopeGeneration: Long = 0L
    private var connectionGeneration: Long = 0L
    private val inFlightFollowUpTokens = mutableMapOf<String, Long>()
    private var visibleSessionId: String? = null
    private var focusItemId: String? = null
    private val subagentCoordinator = SubagentControlCoordinator()
    private val subagentStopJobs = mutableMapOf<String, Job>()
    private var subagentStopEpoch: Long = 0L
    private var hasSeenRealtimeDisconnect: Boolean = false
    private var isRealtimeOpen: Boolean = false
    private var lastLoadSucceeded: Boolean = false
    private var reportedTodoRevision: Long = 0L
    private var followupsRevision: Long = 0L

    val queueActions: ProjectSessionQueueActions = ProjectSessionQueueActions(
        onSendNow = ::sendQueuedNow,
        onKeepAfterTurn = ::toggleKeepQueuedAfterTurn,
        onCancel = ::cancelQueuedMessage,
    )

    val subagentActions: ProjectSessionSubagentActions = ProjectSessionSubagentActions(
        onStopSubagent = ::stopSubagent,
        onDismissNotice = ::dismissSubagentNotice,
    )

    val workItemsActions: SessionWorkItemsActions = SessionWorkItemsActions(
        onRefresh = ::refreshWorkItems,
        onCreateItem = ::createWorkItem,
        onCreateTodoSheetItem = { title, assignee, constraint ->
            createWorkItem(title, assignee, constraint, fromTodoSheet = true)
        },
        onTransitionItem = ::transitionWorkItem,
        onToggleHistory = ::toggleWorkItemHistory,
        onDismissNotice = ::dismissWorkItemsNotice,
    )
    val starterActions: ProjectSessionStarterActions = ProjectSessionStarterActions(
        onSelectUsageExample = ::selectUsageExample,
        onSelectIssueForDraft = ::selectStarterIssueForDraft,
        onOpenIssueDetail = ::openStarterIssueDetail,
        onClearSelectedIssue = ::clearSelectedStarterIssue,
        onToggleGuide = ::toggleStarterGuide,
        onSetHidden = ::setStartersHidden,
        onRefreshIssues = ::refreshStarterIssues,
        onDismissNotice = ::dismissStarterNotice,
        onImeComposingChanged = ::setImeComposing,
    )
    val recallActions: ProjectSessionRecallActions = ProjectSessionRecallActions(
        onOpenSearchSheet = ::openRecallSearchSheet,
        onDismissSearchSheet = ::dismissRecallSearchSheet,
        onEditSearchQuery = ::editRecallSearchQuery,
        onSelectSearchRole = ::selectRecallSearchRole,
        onToggleIncludeArchived = ::toggleRecallIncludeArchived,
        onSubmitSearch = ::submitRecallSearch,
        onLoadMoreSearch = ::loadMoreRecallSearch,
        onInspectHit = ::inspectRecallSearchHit,
        onCloseSourceDetail = ::closeRecallSourceDetail,
        onAttachQuoteOnce = ::attachQuoteFromSource,
        onRemoveAttachedQuote = ::removeAttachedQuote,
        onOpenApproveDialog = ::openRecallApproveDialog,
        onDismissApproveDialog = ::dismissRecallApproveDialog,
        onToggleApprovePinned = ::toggleRecallApprovePinned,
        onConfirmApproveMemory = ::confirmApproveMemory,
        onToggleExcludeMemory = ::toggleExcludeMemoryForSend,
        onRequestRevokeMemory = ::requestRevokeNextSessionMemory,
        onDismissRevokeMemoryDialog = ::dismissRevokeNextSessionMemoryDialog,
        onConfirmRevokeMemory = ::confirmRevokeNextSessionMemory,
        onRefreshMemories = ::refreshNextSessionMemories,
        onDismissSendBlock = ::dismissRecallSendBlock,
        onDismissNotice = ::dismissRecallNotice,
    )
    private var nextSendId: Long = 0L
    private var activeSendId: Long? = null
    private val compactingSessionIds = mutableSetOf<String>()
    private val compactionBySession = mutableMapOf<String, SessionCompactionUiState>()
    private var compactRequestSeq: Long = 0L
    private var interruptGeneration: Long = 0L
    private var loadGeneration: Long = 0L
    private var freshEpoch = 0
    private var lastProgressTurnId: String? = null
    private val terminalTurnIds = ArrayDeque<String>()
    private val pendingSendsById = mutableMapOf<Long, PendingSend>()
    private var screenSessionId: String? = null
    private var followedSessionId: String? = null
    private val movedSessions = MovedSessions()
    private val draftsBySessionId = mutableMapOf<String, SessionDraft>()

    fun syncSideChatHistory(sessions: List<ProjectSessionSummary>) {
        val parentId = mutableState.value.sessionId
        if (parentId.isBlank()) return
        val children = sessions
            .filter { it.isSideChat && it.parentSessionId == parentId && !it.isArchived }
            .sortedByDescending { it.updatedAtEpochMs }
        val existingIds = children.map { it.sessionId }.toSet()
        val keptLocal = mutableState.value.sideChat.history.filter {
            it.parentSessionId == parentId && !it.isArchived && it.sessionId !in existingIds
        }
        mutableState.value = mutableState.value.copy(
            sideChat = mutableState.value.sideChat.copy(
                history = (keptLocal + children).toImmutableList(),
            ),
        )
    }

    fun openSideChat(prefill: String = "") {
        val current = mutableState.value
        val existingDraft = current.sideChat.draft
        val nextDraft = when {
            prefill.isBlank() -> existingDraft
            existingDraft.isBlank() -> prefill
            existingDraft.contains(prefill.trim()) -> existingDraft
            else -> "${existingDraft.trimEnd()}\n\n$prefill"
        }
        mutableState.value = current.copy(
            sideChat = current.sideChat.copy(
                isOpen = true,
                draft = nextDraft,
                errorMessage = null,
            ),
        )
        val activeChild = current.sideChat.activeChildSessionId
        if (!activeChild.isNullOrBlank()) {
            loadSideChatMessages(activeChild, pollUntilIdle = true)
        }
    }

    fun closeSideChat() {
        cancelSideChatPoll()
        mutableState.value = mutableState.value.copy(
            sideChat = mutableState.value.sideChat.copy(isOpen = false, errorMessage = null),
        )
    }

    fun insertSideAnswerIntoParent(messageId: String) {
        val current = mutableState.value
        if (current.isDeleted || current.session == null || current.session.isArchived) return
        val answer = current.sideChat.messages
            .firstOrNull { it.messageId == messageId && it.role == BotChatRole.ASSISTANT && !it.isError }
            ?.displayContent
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
            ?: return
        val draft = current.inputText
        editInput(if (draft.isEmpty()) answer else "$draft\n\n$answer")
        closeSideChat()
    }

    fun editSideChatDraft(value: String) {
        mutableState.value = mutableState.value.copy(
            sideChat = mutableState.value.sideChat.copy(draft = value),
        )
    }

    fun startNewSideChatQuestion() {
        sideChatRequestGeneration += 1L
        cancelSideChatPoll()
        mutableState.value = mutableState.value.copy(
            sideChat = mutableState.value.sideChat.copy(
                activeChildSessionId = null,
                messages = persistentListOf(),
                isSending = false,
                errorMessage = null,
            ),
        )
    }

    fun selectSideChat(childSessionId: String) {
        sideChatRequestGeneration += 1L
        cancelSideChatPoll()
        mutableState.value = mutableState.value.copy(
            sideChat = mutableState.value.sideChat.copy(
                activeChildSessionId = childSessionId,
                messages = persistentListOf(),
                isSending = false,
                errorMessage = null,
            ),
        )
        loadSideChatMessages(childSessionId, pollUntilIdle = true)
    }

    private fun cancelSideChatPoll() {
        sideChatPollJob?.cancel()
        sideChatPollJob = null
    }

    private fun isCurrentSideChatRequest(
        scopeGen: Long,
        requestGen: Long,
        parentId: String,
        childSessionId: String?,
    ): Boolean =
        sideChatScopeGeneration == scopeGen &&
            sideChatRequestGeneration == requestGen &&
            mutableState.value.sessionId == parentId &&
            mutableState.value.sideChat.activeChildSessionId == childSessionId

    private fun loadSideChatMessages(childSessionId: String, pollUntilIdle: Boolean = false) {
        cancelSideChatPoll()
        val scopeGen = sideChatScopeGeneration
        val requestGen = sideChatRequestGeneration
        val parentId = mutableState.value.sessionId
        if (parentId.isBlank()) return
        val job = viewModelScope.launch {
            var attempt = 0
            while (attempt < SIDE_CHAT_MAX_POLLS) {
                attempt += 1
                var keepPolling = false
                repository.loadSession(childSessionId).onSuccess { detail ->
                    if (!isCurrentSideChatRequest(scopeGen, requestGen, parentId, childSessionId)) {
                        return@launch
                    }
                    val side = mutableState.value.sideChat
                    mutableState.value = mutableState.value.copy(
                        sideChat = side.copy(messages = detail.messages),
                    )
                    keepPolling = pollUntilIdle && side.isOpen && detail.session.isActiveTurn
                }.onFailure { err ->
                    if (err is CancellationException) throw err
                    if (!isCurrentSideChatRequest(scopeGen, requestGen, parentId, childSessionId)) {
                        return@launch
                    }
                    mutableState.value = mutableState.value.copy(
                        sideChat = mutableState.value.sideChat.copy(errorMessage = err.message),
                    )
                }
                if (!keepPolling) break
                delay(activePollIntervalMs)
                if (!isCurrentSideChatRequest(scopeGen, requestGen, parentId, childSessionId) ||
                    !mutableState.value.sideChat.isOpen
                ) {
                    break
                }
            }
        }
        sideChatPollJob = job
        job.invokeOnCompletion {
            if (sideChatPollJob === job) {
                sideChatPollJob = null
            }
        }
    }

    fun sendQuestionFollowUp(rawDraft: String, formattedPrompt: String) {
        val current = mutableState.value
        val question = formattedPrompt.trim()
        val parentId = current.sessionId
        if (
            parentId.isBlank() ||
            question.isEmpty() ||
            current.sideChat.isSending ||
            current.sideChat.isSendingFollowUp ||
            parentId in inFlightFollowUpTokens ||
            current.isDeleted ||
            current.session?.isArchived == true ||
            current.session?.isSideChat == true
        ) {
            return
        }
        val connGen = connectionGeneration
        val scopeGen = sideChatScopeGeneration
        val requestGen = ++sideChatRequestGeneration
        inFlightFollowUpTokens[parentId] = requestGen
        cancelSideChatPoll()
        val originatingHost = hostRepository?.activeProfile?.value
        mutableState.value = current.copy(
            sideChat = current.sideChat.copy(
                isSending = true,
                isSendingFollowUp = true,
                followUpErrorMessage = null,
            ),
        )
        viewModelScope.launch {
            repository.createSideChat(parentId, question)
                .onSuccess { child ->
                    if (connectionGeneration != connGen || hostRepository?.activeProfile?.value != originatingHost) {
                        return@onSuccess
                    }
                    val ownsFollowUp = inFlightFollowUpTokens[parentId] == requestGen
                    if (ownsFollowUp) {
                        inFlightFollowUpTokens.remove(parentId)
                    }
                    if (mutableState.value.sessionId != parentId) {
                        clearSavedDraftTextIfMatches(parentId, rawDraft)
                        return@onSuccess
                    }
                    val latest = mutableState.value
                    val side = latest.sideChat
                    val nextHistory = (listOf(child) + side.history.filterNot { it.sessionId == child.sessionId }).toImmutableList()
                    val shouldClearInput = latest.inputText == rawDraft
                    val nextInput = if (shouldClearInput) "" else latest.inputText
                    val isActiveScopeRequest = sideChatScopeGeneration == scopeGen && sideChatRequestGeneration == requestGen
                    val nextSideChat = if (isActiveScopeRequest) {
                        side.copy(
                            isOpen = true,
                            activeChildSessionId = child.sessionId,
                            isSending = false,
                            isSendingFollowUp = false,
                            history = nextHistory,
                            errorMessage = null,
                            followUpErrorMessage = null,
                            messages = persistentListOf(
                                ProjectSessionMessage(
                                    messageId = "local-side-${child.sessionId}-q",
                                    role = BotChatRole.USER,
                                    content = question,
                                ),
                            ),
                        )
                    } else {
                        side.copy(
                            isSending = if (ownsFollowUp) false else side.isSending,
                            isSendingFollowUp = if (ownsFollowUp) false else side.isSendingFollowUp,
                            history = nextHistory,
                            followUpErrorMessage = null,
                        )
                    }
                    mutableState.value = latest.copy(
                        inputText = nextInput,
                        sideChat = nextSideChat,
                    )
                    if (shouldClearInput) {
                        saveCurrentSessionDraft()
                    }
                    if (isActiveScopeRequest) {
                        loadSideChatMessages(child.sessionId, pollUntilIdle = true)
                    }
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (connectionGeneration == connGen && hostRepository?.activeProfile?.value == originatingHost) {
                        val ownsFollowUp = inFlightFollowUpTokens[parentId] == requestGen
                        if (ownsFollowUp) {
                            inFlightFollowUpTokens.remove(parentId)
                        }
                        if (err is UnauthorizedSessionException) {
                            originatingHost?.let { sessionExpiry?.expire(it) }
                        }
                        if (mutableState.value.sessionId != parentId) {
                            return@onFailure
                        }
                        val latest = mutableState.value
                        val isActiveScopeRequest = sideChatScopeGeneration == scopeGen && sideChatRequestGeneration == requestGen
                        val failureMsg = formatUserFacingFailure(
                            err,
                            "추가 질문을 보내지 못했어요. 글은 그대로 보존했어요.",
                        )
                        mutableState.value = latest.copy(
                            sideChat = latest.sideChat.copy(
                                isSending = if (isActiveScopeRequest || ownsFollowUp) false else latest.sideChat.isSending,
                                isSendingFollowUp = if (ownsFollowUp) false else latest.sideChat.isSendingFollowUp,
                                followUpErrorMessage = if (isActiveScopeRequest || ownsFollowUp) {
                                    failureMsg
                                } else {
                                    latest.sideChat.followUpErrorMessage
                                },
                            ),
                        )
                    }
                }
        }
    }

    private fun clearSavedDraftTextIfMatches(sessionId: String, rawDraft: String) {
        val saved = draftsBySessionId[sessionId] ?: return
        if (saved.composer.text != rawDraft) return
        val reconciled = saved.copy(
            composer = saved.composer.copy(text = ""),
        )
        if (reconciled.hasContent) {
            draftsBySessionId[sessionId] = reconciled
        } else {
            draftsBySessionId.remove(sessionId)
        }
    }

    fun sendSideChatQuestion() {
        val current = mutableState.value
        val question = current.sideChat.draft.trim()
        val parentId = current.sessionId
        if (parentId.isBlank() || question.isEmpty() || current.sideChat.isSending || parentId in inFlightFollowUpTokens) return
        val scopeGen = sideChatScopeGeneration
        val requestGen = sideChatRequestGeneration
        val existingChildId = current.sideChat.activeChildSessionId
        mutableState.value = current.copy(
            sideChat = current.sideChat.copy(isSending = true, errorMessage = null),
        )
        viewModelScope.launch {
            if (existingChildId == null) {
                repository.createSideChat(parentId, question)
                    .onSuccess { child ->
                        if (sideChatScopeGeneration != scopeGen || mutableState.value.sessionId != parentId) {
                            return@onSuccess
                        }
                        val side = mutableState.value.sideChat
                        val nextHistory = (listOf(child) + side.history.filterNot { it.sessionId == child.sessionId }).toImmutableList()
                        if (!isCurrentSideChatRequest(scopeGen, requestGen, parentId, null)) {
                            mutableState.value = mutableState.value.copy(
                                sideChat = side.copy(history = nextHistory),
                            )
                            return@onSuccess
                        }
                        mutableState.value = mutableState.value.copy(
                            sideChat = side.copy(
                                activeChildSessionId = child.sessionId,
                                draft = "",
                                isSending = false,
                                history = nextHistory,
                                errorMessage = null,
                                messages = (side.messages + ProjectSessionMessage(
                                    messageId = "local-side-${child.sessionId}-q",
                                    role = BotChatRole.USER,
                                    content = question,
                                )).toImmutableList(),
                            ),
                        )
                        loadSideChatMessages(child.sessionId, pollUntilIdle = true)
                    }
                    .onFailure { err ->
                        if (!isCurrentSideChatRequest(scopeGen, requestGen, parentId, null)) {
                            return@onFailure
                        }
                        mutableState.value = mutableState.value.copy(
                            sideChat = mutableState.value.sideChat.copy(
                                isSending = false,
                                errorMessage = err.message ?: "질문을 보내지 못했어요",
                            ),
                        )
                    }
            } else {
                repository.sendMessage(
                    sessionId = existingChildId,
                    text = question,
                    selection = null,
                    attachments = emptyList(),
                    quoteRefs = emptyList(),
                    excludeMemoryIds = emptyList(),
                    clientMessageId = UUID.randomUUID().toString(),
                )
                    .onSuccess {
                        if (!isCurrentSideChatRequest(scopeGen, requestGen, parentId, existingChildId)) {
                            return@onSuccess
                        }
                        val side = mutableState.value.sideChat
                        mutableState.value = mutableState.value.copy(
                            sideChat = side.copy(
                                draft = "",
                                isSending = false,
                                errorMessage = null,
                                messages = (side.messages + ProjectSessionMessage(
                                    messageId = "local-side-${System.currentTimeMillis()}",
                                    role = BotChatRole.USER,
                                    content = question,
                                )).toImmutableList(),
                            ),
                        )
                        loadSideChatMessages(existingChildId, pollUntilIdle = true)
                    }
                    .onFailure { err ->
                        if (!isCurrentSideChatRequest(scopeGen, requestGen, parentId, existingChildId)) {
                            return@onFailure
                        }
                        mutableState.value = mutableState.value.copy(
                            sideChat = mutableState.value.sideChat.copy(
                                isSending = false,
                                errorMessage = err.message ?: "이어 묻기를 보내지 못했어요",
                            ),
                        )
                    }
            }
        }
    }

    fun resetConnection() {
        visibleSessionId = null
        focusItemId = null
        activeSendId = null
        screenSessionId = null
        followedSessionId = null
        loadGeneration += 1L
        sideChatScopeGeneration += 1L
        sideChatRequestGeneration += 1L
        choiceOutcomeScopeGeneration += 1L
        connectionGeneration += 1L
        inFlightFollowUpTokens.clear()
        expectActivePollsRemaining = 0
        lastProgressTurnId = null
        terminalTurnIds.clear()
        pendingSendsById.clear()
        draftsBySessionId.clear()
        loadJob?.cancel()
        loadJob = null
        earlierTurnsJob?.cancel()
        earlierTurnsJob = null
        earlierTurnsGeneration += 1L
        pollJob?.cancel()
        pollJob = null
        pollJobIsActiveMode = false
        cancelSideChatPoll()
        if (mutableState.value.sideChat.isSending) {
            mutableState.value = mutableState.value.copy(
                sideChat = mutableState.value.sideChat.copy(isSending = false),
            )
        }
        realtimeJob?.cancel()
        realtimeJob = null
        isRealtimeOpen = false
        lastLoadSucceeded = false
        workItemsJob?.cancel()
        workItemsJob = null
        workItemsMutationJob?.cancel()
        workItemsMutationJob = null
        workItemsHistoryJob?.cancel()
        workItemsHistoryJob = null
        starterIssuesJob?.cancel()
        starterIssuesJob = null
        starterRevalidationJob?.cancel()
        starterRevalidationJob = null
        cancelRecallJobs()
        pendingRecallSends.clear()
        seenCancelledChoices.clear()
        choiceClientMessageIds.clear()
        unconfirmedExpressReplies.clear()
        cancelSubagentStopJobs()
        hasSeenRealtimeDisconnect = false
        isRealtimeOpen = false
        lastLoadSucceeded = false
        subagentCoordinator.reset("")
        starterRequestGuard.invalidate()
        workItemsGeneration += 1L
        workItemsHistoryGeneration += 1L
        workItemsSessionEpoch += 1L
        pendingCreateFingerprint = null
        pendingCreateIdempotencyKey = null
        contextHandoffJob?.cancel()
        contextHandoffJob = null
        failedContextHandoffRequest = null
        failedModelHandoffRetry = null
        compactionBySession.clear()
        mutableState.value = ProjectSessionUiState()
    }

    fun loadEarlierTurns(turns: Int = 20) {
        val current = mutableState.value
        if (earlierTurnsJob?.isActive == true || current.earlierTurnsState == EarlierTurnsState.LOADING) {
            return
        }
        val sessionId = current.sessionId.trim()
        if (sessionId.isEmpty() || current.isDeleted) return
        if (!current.hasEarlierTurns) {
            mutableState.value = current.copy(
                earlierTurnsState = EarlierTurnsState.START_REACHED,
                earlierTurnsError = null,
            )
            return
        }
        val beforeTurnId = current.oldestTurnId
            ?: current.messages.firstOrNull()?.messageId
        if (beforeTurnId.isNullOrBlank()) {
            mutableState.value = current.copy(
                hasEarlierTurns = false,
                earlierTurnsState = EarlierTurnsState.START_REACHED,
                earlierTurnsError = null,
            )
            return
        }
        val expectedGen = ++earlierTurnsGeneration
        val expectedConnGen = connectionGeneration
        mutableState.value = current.copy(
            earlierTurnsState = EarlierTurnsState.LOADING,
            earlierTurnsError = null,
        )
        val job = viewModelScope.launch {
            repository.loadEarlierTurns(sessionId, beforeTurnId, turns)
                .onSuccess { older ->
                    if (expectedGen != earlierTurnsGeneration ||
                        expectedConnGen != connectionGeneration ||
                        mutableState.value.sessionId != sessionId
                    ) {
                        return@onSuccess
                    }
                    val latest = mutableState.value
                    val existingIds = latest.messages.mapTo(HashSet()) { it.messageId }
                    val prepended = older.messages.filter { it.messageId !in existingIds }
                    val combined = (prepended + latest.messages).toImmutableList()
                    val nextOldestId = older.oldestTurnId
                        ?: prepended.firstOrNull()?.messageId
                        ?: combined.firstOrNull()?.messageId
                    val nextHasEarlier = older.hasEarlierTurns &&
                        prepended.isNotEmpty() &&
                        nextOldestId != beforeTurnId
                    mutableState.value = latest.copy(
                        messages = combined,
                        hasEarlierTurns = nextHasEarlier,
                        earlierTurnsCount = if (nextHasEarlier) older.earlierTurnsCount else 0,
                        oldestTurnId = nextOldestId,
                        earlierTurnsState = if (nextHasEarlier) EarlierTurnsState.LOADED else EarlierTurnsState.START_REACHED,
                        earlierTurnsError = null,
                    )
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (expectedGen != earlierTurnsGeneration ||
                        expectedConnGen != connectionGeneration ||
                        mutableState.value.sessionId != sessionId
                    ) {
                        return@onFailure
                    }
                    mutableState.value = mutableState.value.copy(
                        earlierTurnsState = EarlierTurnsState.FAILED,
                        earlierTurnsError = formatUserFacingNetworkError(
                            err.message ?: "이전 턴을 불러오지 못했어요.",
                        ),
                    )
                }
        }
        earlierTurnsJob = job
        job.invokeOnCompletion {
            if (earlierTurnsJob === job) {
                earlierTurnsJob = null
            }
        }
    }

    private fun cancelRecallJobs() {
        recallCapabilitiesJob?.cancel()
        recallCapabilitiesJob = null
        recallSearchJob?.cancel()
        recallSearchJob = null
        recallSourceJob?.cancel()
        recallSourceJob = null
        recallApproveJob?.cancel()
        recallApproveJob = null
        recallMemoriesJob?.cancel()
        recallMemoriesJob = null
        recallRevokeJob?.cancel()
        recallRevokeJob = null
        recallVerifyJob?.cancel()
        recallVerifyJob = null
        recallEpoch += 1L
        recallVerifySeq += 1L
    }

    private fun saveCurrentSessionDraft() {
        val current = mutableState.value
        val sid = current.sessionId.trim()
        if (sid.isEmpty()) return
        val hasRecallDraft = current.recall.attachedQuotes.isNotEmpty() ||
            current.recall.excludedMemoryIds.isNotEmpty()
        val snapshot = SessionDraft(
            composer = ComposerDraftSnapshot(text = current.inputText, attachments = current.attachments),
            attachedQuotes = current.recall.attachedQuotes,
            excludedMemoryIds = current.recall.excludedMemoryIds,
            recallHostKey = currentHostSessionKey(sid).takeIf { hasRecallDraft },
        )
        if (snapshot.hasContent) {
            draftsBySessionId[sid] = snapshot
        } else {
            draftsBySessionId.remove(sid)
        }
    }

    fun openSession(
        sessionId: String,
        projectName: String = "",
        cachedSession: ProjectSessionSummary? = null,
        focusItemId: String? = null,
        projectMode: ProjectMode? = null,
    ) {
        val current = mutableState.value
        val sameSession = current.sessionId == sessionId
        val wasVisible = visibleSessionId == sessionId
        val focusChanged = this.focusItemId != focusItemId
        this.focusItemId = focusItemId
        visibleSessionId = sessionId
        screenSessionId = sessionId
        mutableState.value = if (sameSession) {
            val nextSubagents = if (!wasVisible) {
                cancelSubagentStopJobs()
                hasSeenRealtimeDisconnect = false
                isRealtimeOpen = false
                lastLoadSucceeded = false
                subagentCoordinator.clearAllControlIds()
            } else {
                current.subagents
            }
            current.copy(
                projectName = projectName.ifBlank { current.projectName },
                projectMode = projectMode ?: current.projectMode,
                session = if (cachedSession?.isArchived == true) cachedSession else (current.session ?: cachedSession),
                errorMessage = null,
                isConnectionLost = false,
                isReconnecting = false,
                subagents = nextSubagents,
                failoverNotice = current.failoverNotice.takeIf { wasVisible },
                sideChat = if (!wasVisible) {
                    val sendingFollowUp = current.sessionId in inFlightFollowUpTokens
                    current.sideChat.copy(
                        isSending = sendingFollowUp,
                        isSendingFollowUp = sendingFollowUp,
                    )
                } else {
                    current.sideChat
                },
                awaitingRefresh = current.awaitingRefresh || focusChanged,
            )
        } else {
            saveCurrentSessionDraft()
            activeSendId = null
            cancelWorktreeConflicts()
            loadGeneration += 1L
            sideChatScopeGeneration += 1L
            sideChatRequestGeneration += 1L
            choiceOutcomeScopeGeneration += 1L
            unconfirmedExpressReplies.clear()
            expectActivePollsRemaining = 0
            lastProgressTurnId = null
            terminalTurnIds.clear()
            loadJob?.cancel()
            loadJob = null
            earlierTurnsJob?.cancel()
            earlierTurnsJob = null
            earlierTurnsGeneration += 1L
            pollJob?.cancel()
            pollJob = null
            pollJobIsActiveMode = false
            cancelSideChatPoll()
            realtimeJob?.cancel()
            realtimeJob = null
            workItemsJob?.cancel()
            workItemsJob = null
            workItemsMutationJob?.cancel()
            workItemsMutationJob = null
            workItemsHistoryJob?.cancel()
            workItemsHistoryJob = null
            starterIssuesJob?.cancel()
            starterIssuesJob = null
            starterRevalidationJob?.cancel()
            starterRevalidationJob = null
            cancelRecallJobs()
            cancelSubagentStopJobs()
            hasSeenRealtimeDisconnect = false
            isRealtimeOpen = false
            lastLoadSucceeded = false
            val resetSubagents = subagentCoordinator.reset(sessionId)
            starterRequestGuard.invalidate()
            workItemsGeneration += 1L
            workItemsHistoryGeneration += 1L
            workItemsSessionEpoch += 1L
            pendingCreateFingerprint = null
            pendingCreateIdempotencyKey = null
            selectedModelBaseProvider = null
            selectedModelBaseModel = null
            selectedModelBaseAccountId = null
            failedModelHandoffRetry = null
            failedContextHandoffRequest = null
            contextHandoffJob?.cancel()
            contextHandoffJob = null
            val restoredDraft = draftsBySessionId[sessionId] ?: SessionDraft()
            val restoredRecall = if (restoredDraft.recallHostKey == currentHostSessionKey(sessionId) &&
                (restoredDraft.attachedQuotes.isNotEmpty() || restoredDraft.excludedMemoryIds.isNotEmpty())
            ) {
                ProjectSessionRecallUiState(
                    attachedQuotes = restoredDraft.attachedQuotes,
                    excludedMemoryIds = restoredDraft.excludedMemoryIds,
                )
            } else {
                ProjectSessionRecallUiState()
            }
            ProjectSessionUiState(
                sessionId = sessionId,
                projectName = projectName,
                projectMode = projectMode,
                session = cachedSession,
                inputText = restoredDraft.composer.text,
                attachments = restoredDraft.composer.attachments,
                isLoading = true,
                recall = restoredRecall,
                sideChat = SideChatUiState(
                    isSending = sessionId in inFlightFollowUpTokens,
                    isSendingFollowUp = sessionId in inFlightFollowUpTokens,
                ),
                subagents = resetSubagents,
                compaction = compactionBySession[sessionId] ?: SessionCompactionUiState(),
            )
        }
        mutableState.value = mutableState.value.copy(
            continuedSessionId = movedSessions.target(hostRepository?.activeProfile?.value, sessionId),
        )
        ensureRealtime(sessionId)
        if (!sameSession || !wasVisible || loadJob?.isActive != true || focusChanged) {
            if (!sameSession || !wasVisible || loadJob?.isActive != true) {
                freshEpoch += 1
            }
            val followed = followedSessionId == sessionId
            if (followed) {
                followedSessionId = null
                expectActivePollsRemaining = POST_SEND_EXPECT_ACTIVE_POLLS
            }
            loadInternal(sessionId, forcePoll = followed, suppressFailureUi = false)
            loadWorkItemsInternal(sessionId, preserveError = false)
        }
        if (sameSession && !wasVisible && mutableState.value.sideChat.isOpen) {
            val activeChild = mutableState.value.sideChat.activeChildSessionId
            if (!activeChild.isNullOrBlank()) {
                loadSideChatMessages(activeChild, pollUntilIdle = true)
            }
        }
    }

    fun closeSession(sessionId: String? = null) {
        if (sessionId != null && visibleSessionId != sessionId && mutableState.value.sessionId != sessionId) return
        visibleSessionId = null
        screenSessionId = null
        cancelWorktreeConflicts()
        if (mutableState.value.followSessionId != null || mutableState.value.isReconnecting) {
            mutableState.value = mutableState.value.copy(followSessionId = null, isReconnecting = false)
        }
        loadGeneration += 1L
        sideChatScopeGeneration += 1L
        sideChatRequestGeneration += 1L
        choiceOutcomeScopeGeneration += 1L
        expectActivePollsRemaining = 0
        loadJob?.cancel()
        loadJob = null
        earlierTurnsJob?.cancel()
        earlierTurnsJob = null
        earlierTurnsGeneration += 1L
        pollJob?.cancel()
        pollJob = null
        pollJobIsActiveMode = false
        cancelSideChatPoll()
        if (mutableState.value.sideChat.isSending) {
            mutableState.value = mutableState.value.copy(
                sideChat = mutableState.value.sideChat.copy(isSending = false),
            )
        }
        val checkingEntries = mutableState.value.choiceOutcomeStates.filterValues {
            it.state == NaraQuestionCheckFirstState.CHECKING
        }
        if (checkingEntries.isNotEmpty()) {
            val resetOutcomes = mutableState.value.choiceOutcomeStates.toMutableMap()
            checkingEntries.keys.forEach { key ->
                resetOutcomes[key] = NaraQuestionOutcomeState(
                    state = NaraQuestionCheckFirstState.IDLE,
                    message = NaraQuestionDockCopy.UNKNOWN_OUTCOME_NOTICE,
                )
            }
            mutableState.value = mutableState.value.copy(
                choiceOutcomeStates = resetOutcomes.toImmutableMap(),
            )
        }
        realtimeJob?.cancel()
        realtimeJob = null
        isRealtimeOpen = false
        lastLoadSucceeded = false
        workItemsJob?.cancel()
        workItemsJob = null
        workItemsMutationJob?.cancel()
        workItemsMutationJob = null
        workItemsHistoryJob?.cancel()
        workItemsHistoryJob = null
        starterIssuesJob?.cancel()
        starterIssuesJob = null
        starterRevalidationJob?.cancel()
        starterRevalidationJob = null
        cancelRecallJobs()
        cancelSubagentStopJobs()
        val clearedSubagents = subagentCoordinator.clearAllControlIds()
        starterRequestGuard.invalidate()
        workItemsGeneration += 1L
        workItemsHistoryGeneration += 1L
        workItemsSessionEpoch += 1L
        val current = mutableState.value
        if (sessionId == null || current.sessionId == sessionId) {
            if (current.subagents != clearedSubagents ||
                current.workItems.isMutating ||
                current.workItems.isLoading ||
                current.workItems.isLoadingHistory ||
                current.starter.isLoading ||
                current.starter.isRevalidatingForSend ||
                current.recall.isVerifyingForSend ||
                current.recall.isSearching ||
                current.recall.isLoadingSource ||
                current.recall.isLoadingMemories ||
                current.recall.isLoadingCapabilities ||
                current.recall.isApprovingMemory ||
                current.recall.revokingMemoryId != null ||
                current.recall.pendingRevokeMemory != null
            ) {
                mutableState.value = current.copy(
                    workItems = current.workItems.copy(
                        isMutating = false,
                        isLoading = false,
                        isLoadingHistory = false,
                    ),
                    starter = current.starter.copy(
                        isLoading = false,
                        isRevalidatingForSend = false,
                    ),
                    recall = current.recall.copy(
                        isVerifyingForSend = false,
                        isSearching = false,
                        isLoadingSource = false,
                        isLoadingMemories = false,
                        isLoadingCapabilities = false,
                        isApprovingMemory = false,
                        revokingMemoryId = null,
                        pendingRevokeMemory = null,
                    ),
                    subagents = clearedSubagents,
                )
            }
            mutableState.value = mutableState.value.copy(awaitingRefresh = true)
        }
    }

    fun setVisible(sessionId: String, visible: Boolean, focusItemId: String? = this.focusItemId) {
        if (!visible) {
            if (visibleSessionId == sessionId) {
                visibleSessionId = null
                freshEpoch += 1
                loadGeneration += 1L
                loadJob?.cancel()
                loadJob = null
                pollJob?.cancel()
                pollJob = null
                pollJobIsActiveMode = false
                realtimeJob?.cancel()
                realtimeJob = null
                isRealtimeOpen = false
                lastLoadSucceeded = false
                workItemsJob?.cancel()
                workItemsJob = null
                workItemsMutationJob?.cancel()
                workItemsMutationJob = null
                workItemsHistoryJob?.cancel()
                workItemsHistoryJob = null
                starterIssuesJob?.cancel()
                starterIssuesJob = null
                starterRevalidationJob?.cancel()
                starterRevalidationJob = null
                cancelRecallJobs()
                cancelSubagentStopJobs()
                val clearedSubagents = subagentCoordinator.clearAllControlIds()
                starterRequestGuard.invalidate()
                workItemsGeneration += 1L
                workItemsHistoryGeneration += 1L
                workItemsSessionEpoch += 1L
                if (mutableState.value.sessionId == sessionId) {
                    mutableState.value = mutableState.value.copy(awaitingRefresh = true)
                }
                val current = mutableState.value
                if (current.sessionId == sessionId && (
                        current.subagents != clearedSubagents ||
                            current.workItems.isMutating ||
                            current.workItems.isLoading ||
                            current.workItems.isLoadingHistory ||
                            current.starter.isLoading ||
                            current.starter.isRevalidatingForSend ||
                            current.recall.isVerifyingForSend ||
                            current.recall.isSearching ||
                            current.recall.isLoadingSource ||
                            current.recall.isLoadingMemories ||
                            current.recall.isLoadingCapabilities ||
                            current.recall.isApprovingMemory ||
                            current.recall.revokingMemoryId != null
                        )
                ) {
                    mutableState.value = current.copy(
                        workItems = current.workItems.copy(
                            isMutating = false,
                            isLoading = false,
                            isLoadingHistory = false,
                        ),
                        starter = current.starter.copy(
                            isLoading = false,
                            isRevalidatingForSend = false,
                        ),
                        subagents = clearedSubagents,
                        recall = current.recall.copy(
                            isVerifyingForSend = false,
                            isSearching = false,
                            isLoadingSource = false,
                            isLoadingMemories = false,
                            isLoadingCapabilities = false,
                            isApprovingMemory = false,
                            revokingMemoryId = null,
                        ),
                    )
                }
            }
        } else if (visibleSessionId != sessionId && mutableState.value.sessionId == sessionId) {
            val focusChanged = this.focusItemId != focusItemId
            visibleSessionId = sessionId
            this.focusItemId = focusItemId
            mutableState.value = mutableState.value.copy(reloadCount = mutableState.value.reloadCount + 1)
            ensureRealtime(sessionId)
            loadInternal(
                sessionId = sessionId,
                forcePoll = isTurnLikelyActive(mutableState.value),
                suppressFailureUi = mutableState.value.messages.isNotEmpty() && !focusChanged && focusItemId == null,
            )
            loadWorkItemsInternal(sessionId, preserveError = false)
            if (mutableState.value.workItems.showHistory) {
                loadWorkItemHistoryInternal(sessionId, mutableState.value.workItems.historyFilterItemId)
            }
            val currentProjectId = mutableState.value.session?.projectId?.trim().orEmpty()
            if (mutableState.value.messages.isEmpty() && currentProjectId.isNotEmpty() && mutableState.value.session?.isArchived != true) {
                loadNextSessionMemoriesInternal(sessionId, currentProjectId)
            }
        }
    }

    private fun ensureRealtime(sessionId: String) {
        val rt = realtimeRepository ?: return
        if (realtimeJob?.isActive == true && visibleSessionId == sessionId) return
        realtimeJob?.cancel()
        isRealtimeOpen = false
        realtimeJob = viewModelScope.launch {
            rt.observeSessionEvents().collect { event ->
                if (visibleSessionId != sessionId || mutableState.value.sessionId != sessionId) return@collect
                when (event) {
                    is DeskRealtimeEvent.SubagentItemUpdated -> {
                        if (event.sessionId == sessionId) {
                            subagentCoordinator.applyRealtimeEvent(event)?.let { next ->
                                mutableState.value = mutableState.value.copy(subagents = next)
                            }
                        }
                    }
                    is DeskRealtimeEvent.ReportedTodoUpdated -> {
                        if (event.sessionId == sessionId) {
                            reportedTodoRevision += 1L
                            mutableState.value = mutableState.value.copy(reportedTodo = event.todoList)
                        }
                    }
                    is DeskRealtimeEvent.SessionFollowupsUpdated -> {
                        if (event.sessionId == sessionId) {
                            followupsRevision += 1L
                            mutableState.value = mutableState.value.copy(followups = event.followups)
                        }
                    }
                    is DeskRealtimeEvent.ProviderFailover -> {
                        if (FailoverTimelineCopy.appliesTo(event, sessionId) && !mutableState.value.isDeleted) {
                            val current = mutableState.value
                            mutableState.value = current.copy(
                                failoverNotice = SessionFailoverNotice(event, current.messages.lastOrNull()?.messageId),
                            )
                        }
                    }
                    is DeskRealtimeEvent.Disconnected, is DeskRealtimeEvent.PersonalAccessRevoked -> {
                        if (!hasSeenRealtimeDisconnect) freshEpoch += 1
                        hasSeenRealtimeDisconnect = true
                        isRealtimeOpen = false
                        cancelSubagentStopJobs()
                        val cleared = subagentCoordinator.clearAllControlIds()
                        mutableState.value = mutableState.value.copy(subagents = cleared, failoverNotice = null)
                        if (!mutableState.value.isDeleted) {
                            ensurePolling(sessionId, forceActive = isTurnLikelyActive(mutableState.value))
                        }
                    }
                    is DeskRealtimeEvent.SessionDeleted -> {
                        if (event.sessionId == sessionId) {
                            loadGeneration += 1L
                            loadJob?.cancel()
                            loadJob = null
                            pollJob?.cancel()
                            pollJob = null
                            pollJobIsActiveMode = false
                            expectActivePollsRemaining = 0
                            lastProgressTurnId = null
                            cancelSubagentStopJobs()
                            val cleared = subagentCoordinator.clearAllControlIds()
                            mutableState.value = mutableState.value.copy(
                                isLoading = false,
                                isDeleted = true,
                                isConnectionLost = false,
                                liveProgressLabel = null,
                                turnStartedAtEpochMs = null,
                                errorMessage = "다른 기기에서 삭제된 대화예요.",
                                subagents = cleared,
                                failoverNotice = null,
                            )
                            effectChannel.trySend("다른 기기에서 삭제된 대화예요.")
                        }
                    }
                    is DeskRealtimeEvent.ProjectUpdated -> {
                        val currentProjectId = mutableState.value.session?.projectId
                        if (!mutableState.value.isDeleted &&
                            (event.projectId == null || currentProjectId == null || event.projectId == currentProjectId)
                        ) {
                            loadInternal(
                                sessionId = sessionId,
                                forcePoll = false,
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                        }
                    }
                    is DeskRealtimeEvent.SettingsUpdated,
                    is DeskRealtimeEvent.ProvidersUpdated,
                    -> {
                        if (event is DeskRealtimeEvent.SettingsUpdated) {
                            mutableSecretRequestChanges.tryEmit(SecretRequestChange(sessionId))
                        }
                        if (!mutableState.value.isDeleted) {
                            loadInternal(
                                sessionId = sessionId,
                                forcePoll = false,
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                        }
                    }
                    is DeskRealtimeEvent.AgentTurnProgress -> {
                        if (event.sessionId == sessionId && !mutableState.value.isDeleted) {
                            val turnId = event.turnId.trim()
                            if (turnId.isNotEmpty() && turnId in terminalTurnIds) return@collect
                            if (turnId.isNotEmpty() && turnId != lastProgressTurnId) {
                                lastProgressTurnId = turnId
                                loadGeneration += 1L
                            }
                            val label = event.label.trim().takeIf { it.isNotEmpty() }
                            val current = mutableState.value
                            mutableState.value = current.copy(
                                liveProgressLabel = label ?: current.liveProgressLabel,
                                turnStartedAtEpochMs = current.turnStartedAtEpochMs ?: clockMs(),
                            )
                            ensurePolling(sessionId, forceActive = true)
                        }
                    }
                    is DeskRealtimeEvent.AgentTurnTerminal -> {
                        if (event.sessionId == sessionId) {
                            val turnId = event.turnId.trim()
                            if (turnId in terminalTurnIds) return@collect
                            recordTerminalTurn(turnId)
                            if (lastProgressTurnId == null || turnId == lastProgressTurnId) {
                                lastProgressTurnId = null
                                expectActivePollsRemaining = 0
                                mutableState.value = mutableState.value.copy(
                                    liveProgressLabel = null,
                                    turnStartedAtEpochMs = null,
                                )
                            }
                            loadInternal(
                                sessionId = sessionId,
                                forcePoll = false,
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                            loadWorkItemsInternal(sessionId, preserveError = true)
                        }
                    }
                    is DeskRealtimeEvent.SessionUpdated -> {
                        if (event.sessionId == sessionId && !mutableState.value.isDeleted) {
                            val current = mutableState.value
                            val updatedSession = current.session?.let { existing ->
                                val nextAutonomy = event.autonomy ?: existing.autonomy
                                val nextEffective = event.effectiveAutonomy ?: existing.effectiveAutonomy
                                val applyPin = event.hasPinnedField && !suppressRealtimePin(event.sessionId)
                                val nextPinnedAt = if (applyPin && !existing.isArchived) {
                                    event.pinnedAt?.trim()?.takeIf { it.isNotEmpty() }
                                } else {
                                    existing.pinnedAt
                                }
                                val existingProvider = existing.provider?.trim()?.lowercase().orEmpty()
                                val eventProvider = event.provider?.trim()?.lowercase().orEmpty()
                                val nextHostLoginInUse = when {
                                    event.hasAccountIdField && event.accountId != null -> false
                                    eventProvider.isNotEmpty() &&
                                        existingProvider.isNotEmpty() &&
                                        existingProvider != eventProvider -> false
                                    event.hostLoginInUse &&
                                        existing.accountId.isNullOrBlank() &&
                                        existingProvider.isNotEmpty() &&
                                        existingProvider == eventProvider -> true
                                    else -> existing.hostLoginInUse
                                }
                                val nextContextHandoff = event.contextHandoff ?: existing.contextHandoff
                                if (nextAutonomy != existing.autonomy ||
                                    nextEffective != existing.effectiveAutonomy ||
                                    nextPinnedAt != existing.pinnedAt ||
                                    nextHostLoginInUse != existing.hostLoginInUse ||
                                    nextContextHandoff != existing.contextHandoff
                                ) {
                                    existing.copy(
                                        autonomy = nextAutonomy,
                                        effectiveAutonomy = nextEffective,
                                        pinnedAt = nextPinnedAt,
                                        hostLoginInUse = nextHostLoginInUse,
                                        contextHandoff = nextContextHandoff,
                                    )
                                } else {
                                    existing
                                }
                            }
                            if (updatedSession != current.session) {
                                mutableState.value = current.copy(session = updatedSession)
                            }
                            if (event.isTerminal && lastProgressTurnId == null) {
                                expectActivePollsRemaining = 0
                                mutableState.value = mutableState.value.copy(
                                    liveProgressLabel = null,
                                    turnStartedAtEpochMs = null,
                                )
                            }
                            loadInternal(
                                sessionId = sessionId,
                                forcePoll = event.isActiveTurn,
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                            loadWorkItemsInternal(sessionId, preserveError = true)
                            if (mutableState.value.workItems.showHistory) {
                                loadWorkItemHistoryInternal(sessionId, mutableState.value.workItems.historyFilterItemId)
                            }
                        }
                    }
                    is DeskRealtimeEvent.SessionWorkItemsUpdated -> {
                        if (event.sessionId == sessionId) {
                            loadWorkItemsInternal(sessionId, preserveError = true)
                            if (mutableState.value.workItems.showHistory) {
                                loadWorkItemHistoryInternal(sessionId, mutableState.value.workItems.historyFilterItemId)
                            }
                        }
                    }
                    is DeskRealtimeEvent.SessionToolApprovalsChanged -> {
                        if (event.sessionId == sessionId) mutableToolApprovalChanges.tryEmit(sessionId)
                    }
                    is DeskRealtimeEvent.SessionSecretRequestUpdated -> {
                        if (event.sessionId == sessionId) {
                            mutableSecretRequestChanges.tryEmit(SecretRequestChange(sessionId, event))
                        }
                    }
                    is DeskRealtimeEvent.SessionLifecycleChanged -> {
                        if (!mutableState.value.isDeleted && (event.sessionId.isEmpty() || event.sessionId == sessionId)) {
                            if (event.eventType == "session.needs_input") {
                                mutableToolApprovalChanges.tryEmit(sessionId)
                            }
                            val isTurnStart = event.eventType == "agent.turn.started"
                            val needsRefresh = isTurnStart ||
                                event.eventType == "session.todo_plan.changed" ||
                                event.eventType == "session.archived" ||
                                event.eventType == "session.finished" ||
                                event.eventType == "session.failed" ||
                                event.eventType == "session.needs_input" ||
                                event.eventType == "session.pr_feedback" ||
                                event.eventType == "message.queued" ||
                                event.eventType == "message.dequeued" ||
                                event.eventType == "message.edited" ||
                                event.eventType == "conflict.resolved" ||
                                event.eventType == "checkpoint.created" ||
                                event.eventType.startsWith("session.queue.")
                            if (needsRefresh) {
                                loadInternal(
                                    sessionId = sessionId,
                                    forcePoll = isTurnStart || isTurnLikelyActive(mutableState.value),
                                    suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                                )
                            }
                        }
                    }
                    is DeskRealtimeEvent.ProviderLimitReached -> {
                        if (!mutableState.value.isDeleted && (event.sessionId.isEmpty() || event.sessionId == sessionId)) {
                            loadInternal(
                                sessionId = sessionId,
                                forcePoll = false,
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                        }
                    }
                    is DeskRealtimeEvent.WorkspaceDomainUpdated -> {
                        val currentProjectId = mutableState.value.session?.projectId
                        val matchesDomain = event.eventType == "git.updated" || event.eventType == "github.updated"
                        val matchesSession = event.sessionId == null || event.sessionId == sessionId
                        val matchesProject = event.projectId == null || currentProjectId == null || event.projectId == currentProjectId
                        if (!mutableState.value.isDeleted && matchesDomain && matchesSession && matchesProject) {
                            loadInternal(
                                sessionId = sessionId,
                                forcePoll = false,
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                        }
                    }
                    is DeskRealtimeEvent.Reconnected -> {
                        if (mutableState.value.isDeleted) return@collect
                        isRealtimeOpen = true
                        if (pollJob?.isActive == true && lastLoadSucceeded && !isTurnLikelyActive(mutableState.value) && expectActivePollsRemaining == 0) {
                            pollJob?.cancel()
                            pollJob = null
                            pollJobIsActiveMode = false
                        }
                        mutableToolApprovalChanges.tryEmit(sessionId)
                        mutableSecretRequestChanges.tryEmit(SecretRequestChange(sessionId))
                        val isRealReconnect = !event.sameConnection && (event.reason != "ws_connected" || hasSeenRealtimeDisconnect)
                        if (isRealReconnect || event.sameConnection) {
                            mutableState.value = mutableState.value.copy(failoverNotice = null)
                            if (isRealReconnect) {
                                hasSeenRealtimeDisconnect = false
                                freshEpoch += 1
                                cancelSubagentStopJobs()
                                val cleared = subagentCoordinator.clearAllControlIds()
                                mutableState.value = mutableState.value.copy(subagents = cleared)
                            }
                            loadInternal(
                                sessionId = sessionId,
                                forcePoll = isTurnLikelyActive(mutableState.value),
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                            loadWorkItemsInternal(sessionId, preserveError = false)
                            if (mutableState.value.workItems.showHistory) {
                                loadWorkItemHistoryInternal(sessionId, mutableState.value.workItems.historyFilterItemId)
                            }
                            val currentProjectId = mutableState.value.session?.projectId?.trim().orEmpty()
                            if (mutableState.value.messages.isEmpty() && currentProjectId.isNotEmpty() && mutableState.value.session?.isArchived != true) {
                                loadStarterIssuesInternal(sessionId, currentProjectId)
                                loadNextSessionMemoriesInternal(sessionId, currentProjectId)
                            }
                        } else {
                            if (event.hasConnectionId) {
                                cancelSubagentStopJobs()
                                val cleared = subagentCoordinator.clearAllControlIds()
                                mutableState.value = mutableState.value.copy(subagents = cleared)
                            }
                            loadInternal(
                                sessionId = sessionId,
                                forcePoll = isTurnLikelyActive(mutableState.value),
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                        }
                    }
                    else -> Unit
                }
            }
        }
    }

    private fun recordTerminalTurn(turnId: String) {
        val clean = turnId.trim()
        if (clean.isEmpty() || clean in terminalTurnIds) return
        terminalTurnIds.addLast(clean)
        while (terminalTurnIds.size > MAX_TERMINAL_TURN_IDS) {
            terminalTurnIds.removeFirst()
        }
    }

    private fun isTurnLikelyActive(uiState: ProjectSessionUiState): Boolean =
        uiState.session?.isActiveTurn == true || !uiState.liveProgressLabel.isNullOrBlank()

    suspend fun loadModels(sessionId: String) = repository.loadModels(sessionId)

    internal var suppressRealtimePin: (String) -> Boolean = { false }

    fun updateProjectMode(projectMode: ProjectMode?) {
        val current = mutableState.value
        if (current.projectMode == projectMode) return
        if (projectMode == ProjectMode.GENERAL) {
            starterIssuesJob?.cancel()
            starterIssuesJob = null
            starterRequestGuard.invalidate()
            cancelWorktreeConflicts()
            mutableState.value = current.copy(
                projectMode = projectMode,
                starter = current.starter.copy(
                    isLoading = false,
                    items = persistentListOf(),
                    detailIssue = null,
                    selectedIssueRef = null,
                    draftNotice = null,
                ),
                worktreeConflicts = persistentListOf(),
            )
        } else {
            mutableState.value = current.copy(projectMode = projectMode)
        }
    }

    fun applySessionServiceTier(sessionId: String, serviceTier: String?) {
        val current = mutableState.value
        val existing = current.session ?: return
        if (existing.sessionId != sessionId) return
        val normalized = serviceTier?.trim()?.lowercase()?.takeIf { it.isNotEmpty() && it != "standard" }
        if (existing.serviceTier == normalized) return
        mutableState.value = current.copy(session = existing.copy(serviceTier = normalized))
    }

    fun applySessionPinnedAt(sessionId: String, pinnedAt: String?) {
        val current = mutableState.value
        val existing = current.session ?: return
        if (existing.sessionId != sessionId) return
        val normalized = if (existing.isArchived) null else pinnedAt?.trim()?.takeIf { it.isNotEmpty() }
        if (existing.pinnedAt == normalized) return
        mutableState.value = current.copy(session = existing.copy(pinnedAt = normalized))
    }

    fun selectModel(selection: ChatModelOption?) {
        val current = mutableState.value
        if (selection == null) {
            selectedModelBaseProvider = null
            selectedModelBaseModel = null
            selectedModelBaseAccountId = null
        } else {
            selectedModelBaseProvider = current.session?.provider
            selectedModelBaseModel = current.session?.model
            selectedModelBaseAccountId = current.session?.accountId
        }
        failedModelHandoffRetry = null
        failedContextHandoffRequest = null
        val clearedFailed = current.modelHandoffState?.takeIf { it.status != NaraModelHandoffStatus.FAILED }
        mutableState.value = current.copy(
            selectedModel = selection,
            modelHandoffState = clearedFailed,
        )
    }

    fun evaluateContextHandoffEligibility(
        sessionsHandoffAvailable: Boolean,
        online: Boolean,
        authExpired: Boolean,
        scope: String?,
        estopActive: Boolean = false,
        projectArchived: Boolean = false,
    ): ContextHandoffEligibility {
        val current = mutableState.value
        val isTurnRunning = current.isSending || !current.liveProgressLabel.isNullOrBlank()
        return SessionContextHandoffPolicy.evaluate(
            sessionsHandoffAvailable = sessionsHandoffAvailable,
            online = online,
            authExpired = authExpired,
            scope = scope,
            estopActive = estopActive,
            session = current.session,
            projectArchived = projectArchived,
            isTurnRunning = isTurnRunning,
            isSessionDeleted = current.isDeleted,
            isInFlight = current.isContextHandoffInFlight,
        )
    }

    fun selectModelOrContextHandoff(
        selection: ChatModelOption?,
        sessionsHandoffAvailable: Boolean,
        online: Boolean,
        authExpired: Boolean,
        scope: String?,
        estopActive: Boolean = false,
        projectArchived: Boolean = false,
        providers: ProviderDirectory = ProviderDirectory(),
        note: String? = null,
    ): Boolean {
        val current = mutableState.value
        val existingSession = current.session
        val switchingTarget = selection != null &&
            existingSession != null &&
            isContextHandoffSelection(
                selection = selection,
                baseProvider = existingSession.provider,
                baseModel = existingSession.model,
                baseAccountId = existingSession.accountId,
            )
        if (switchingTarget && sessionsHandoffAvailable) {
            val eligibility = evaluateContextHandoffEligibility(
                sessionsHandoffAvailable = sessionsHandoffAvailable,
                online = online,
                authExpired = authExpired,
                scope = scope,
                estopActive = estopActive,
                projectArchived = projectArchived,
            )
            if (eligibility.allowed && sessionOverviewRepository != null) {
                performContextHandoff(selection = selection, note = note, providers = providers)
                return true
            }
            val blockedMsg = eligibility.blockedReasonKo?.takeIf { it.isNotBlank() }
            if (blockedMsg != null) {
                effectChannel.trySend(blockedMsg)
            }
            return true
        }
        selectModel(selection)
        return false
    }

    private fun performContextHandoff(
        selection: ChatModelOption,
        note: String? = null,
        providers: ProviderDirectory = ProviderDirectory(),
    ) {
        val repo = sessionOverviewRepository ?: return
        val host = hostRepository?.activeProfile?.value ?: return
        val current = mutableState.value
        val sid = current.sessionId
        if (sid.isBlank() || current.isDeleted || current.isContextHandoffInFlight) return
        val anchorBeforeHandoff = current.messages.lastOrNull()?.messageId
        val cleanAccountId = SessionContextHandoffPolicy.normalizeAccountId(selection.accountId)
        val clearAccount = cleanAccountId == null &&
            SessionContextHandoffPolicy.requestsHostDefaultAccount(selection.accountId) &&
            SessionContextHandoffPolicy.normalizeAccountId(current.session?.accountId) != null
        val request = ContextHandoffRequest(
            provider = selection.provider.trim(),
            model = selection.model.trim().takeIf { it.isNotEmpty() },
            accountId = cleanAccountId,
            clearAccount = clearAccount,
            effort = selection.effort?.trim()?.takeIf { it.isNotEmpty() },
            note = note?.takeIf { it.isNotBlank() },
        )
        failedContextHandoffRequest = null
        failedModelHandoffRetry = null
        contextHandoffJob?.cancel()
        mutableState.value = current.copy(
            isContextHandoffInFlight = true,
            errorMessage = null,
        )
        contextHandoffJob = viewModelScope.launch {
            val result = try {
                repo.contextHandoff(host = host, sessionId = sid, request = request)
            } catch (cancel: CancellationException) {
                if (mutableState.value.sessionId == sid && mutableState.value.isContextHandoffInFlight) {
                    mutableState.value = mutableState.value.copy(isContextHandoffInFlight = false)
                }
                throw cancel
            }
            if (mutableState.value.sessionId != sid || hostRepository?.activeProfile?.value != host) {
                return@launch
            }
            result.onSuccess { outcome ->
                selectedModelBaseProvider = null
                selectedModelBaseModel = null
                selectedModelBaseAccountId = null
                failedContextHandoffRequest = null
                failedModelHandoffRetry = null
                val latest = mutableState.value
                val mergedSession = outcome.session.copy(
                    title = outcome.session.title.ifBlank { latest.session?.title ?: "프로젝트 대화" },
                    linkedCardState = outcome.session.linkedCardState ?: latest.session?.linkedCardState,
                )
                val noticeMsg = outcome.noticeMessage
                val updatedMessages = if (noticeMsg != null && latest.messages.none { it.messageId == noticeMsg.messageId }) {
                    (latest.messages + noticeMsg).toImmutableList()
                } else {
                    latest.messages
                }
                val hasTimelineHandoff = updatedMessages.any {
                    it.noticeCode?.equals(SESSION_CONTEXT_HANDOFF_NOTICE_CODE, ignoreCase = true) == true &&
                        it.contextHandoff?.seqIndex == outcome.contextHandoff.seqIndex &&
                        it.contextHandoff?.hasChain == true
                }
                val nextDividerState = if (hasTimelineHandoff) {
                    null
                } else {
                    outcome.contextHandoff.toNaraModelHandoffState(
                        providers = providers,
                        status = NaraModelHandoffStatus.COMPLETED,
                        afterMessageId = anchorBeforeHandoff,
                    )
                }
                mutableState.value = latest.copy(
                    session = mergedSession,
                    messages = updatedMessages,
                    selectedModel = null,
                    modelHandoffState = nextDividerState,
                    isContextHandoffInFlight = false,
                    errorMessage = null,
                    isConnectionLost = false,
                )
                if (visibleSessionId == sid) {
                    loadInternal(
                        sessionId = sid,
                        forcePoll = false,
                        suppressFailureUi = updatedMessages.isNotEmpty(),
                    )
                }
            }.onFailure { error ->
                if (error is UnauthorizedSessionException) {
                    sessionExpiry?.expire(host)
                }
                val latest = mutableState.value
                val priorHops = latest.session?.contextHandoff?.chain
                    ?.map { it.toNaraModelHandoffHop(providers) }
                    ?.takeIf { it.isNotEmpty() }
                    ?: listOf(
                        ContextHandoffHop(
                            provider = latest.session?.provider.orEmpty(),
                            model = latest.session?.model,
                            accountId = latest.session?.accountId,
                        ).toNaraModelHandoffHop(providers),
                    )
                val targetHop = ContextHandoffHop(
                    provider = selection.provider,
                    model = selection.label.ifBlank { selection.model },
                    accountId = cleanAccountId,
                ).toNaraModelHandoffHop(providers)
                failedContextHandoffRequest = FailedContextHandoffRequest(
                    sessionId = sid,
                    selection = selection,
                    note = note,
                    providers = providers,
                )
                val failureMessage = error.message?.takeIf { it.isNotBlank() }
                    ?: "컨텍스트를 인계하지 못했어요."
                mutableState.value = latest.copy(
                    isContextHandoffInFlight = false,
                    modelHandoffState = NaraModelHandoffState(
                        hops = priorHops + targetHop,
                        status = NaraModelHandoffStatus.FAILED,
                        afterMessageId = anchorBeforeHandoff,
                        failureReason = failureMessage,
                    ),
                )
                effectChannel.trySend(failureMessage)
            }
        }
    }

    fun cancelModelHandoff() {
        contextHandoffJob?.cancel()
        contextHandoffJob = null
        failedContextHandoffRequest = null
        failedModelHandoffRetry = null
        selectedModelBaseProvider = null
        selectedModelBaseModel = null
        selectedModelBaseAccountId = null
        mutableState.value = mutableState.value.copy(
            selectedModel = null,
            modelHandoffState = null,
            isContextHandoffInFlight = false,
            errorMessage = null,
        )
    }

    fun retryModelHandoff(
        sessionsHandoffAvailable: Boolean = true,
        online: Boolean = true,
        authExpired: Boolean = false,
        scope: String? = hostRepository?.activeProfile?.value?.scope,
        estopActive: Boolean = false,
        projectArchived: Boolean = false,
    ) {
        val contextRetry = failedContextHandoffRequest
        if (contextRetry != null) {
            val current = mutableState.value
            if (current.sessionId != contextRetry.sessionId) return
            val eligibility = evaluateContextHandoffEligibility(
                sessionsHandoffAvailable = sessionsHandoffAvailable,
                online = online,
                authExpired = authExpired,
                scope = scope,
                estopActive = estopActive,
                projectArchived = projectArchived,
            )
            if (!eligibility.allowed) {
                val blockedMsg = eligibility.blockedReasonKo?.takeIf { it.isNotBlank() }
                    ?: "지금 상태에서는 컨텍스트를 인계할 수 없어요."
                mutableState.value = current.copy(
                    modelHandoffState = current.modelHandoffState?.copy(failureReason = blockedMsg),
                )
                effectChannel.trySend(blockedMsg)
                return
            }
            failedContextHandoffRequest = null
            performContextHandoff(
                selection = contextRetry.selection,
                note = contextRetry.note,
                providers = contextRetry.providers,
            )
            return
        }
        val retry = failedModelHandoffRetry ?: return
        val current = mutableState.value
        if (current.sessionId != retry.sessionId || current.isSending || current.isDeleted) return
        failedModelHandoffRetry = null
        send(
            sentText = retry.text,
            sentAttachments = retry.attachments,
            preservesDraft = retry.preservesDraft,
            choiceMessageId = retry.choiceMessageId,
            quoteRefs = retry.quoteRefs,
            excludeMemoryIds = retry.excludeMemoryIds,
            clientMessageId = retry.clientMessageId,
        )
    }

    private fun isContextHandoffSelection(
        selection: ChatModelOption?,
        baseProvider: String?,
        baseModel: String?,
        baseAccountId: String?,
    ): Boolean {
        if (selection == null) return false
        val sameProvider = selection.provider.equals(baseProvider.orEmpty(), ignoreCase = true)
        val sameModel = selection.model.equals(baseModel.orEmpty(), ignoreCase = true)
        val sameAccount = if (selection.accountId.isBlank()) {
            sameProvider
        } else {
            SessionContextHandoffPolicy.normalizeAccountId(selection.accountId) ==
                SessionContextHandoffPolicy.normalizeAccountId(baseAccountId)
        }
        return !(sameProvider && sameModel && sameAccount)
    }
    fun editInput(text: String) {
        val current = mutableState.value
        val nextStarter = current.starter.copy(
            selectedIssueRef = if (text.isBlank()) null else current.starter.selectedIssueRef,
            draftNotice = null,
            sendBlockStatus = null,
            sendBlockNotice = null,
        )
        mutableState.value = current.copy(
            inputText = text,
            errorMessage = null,
            composerNotice = null,
            starter = nextStarter,
            sideChat = if (current.sideChat.followUpErrorMessage != null) {
                current.sideChat.copy(followUpErrorMessage = null)
            } else {
                current.sideChat
            },
        )
        if (pendingRecallSends[current.sessionId]?.let { it.fingerprint.text != text.trim() } == true) {
            pendingRecallSends.remove(current.sessionId)
        }
        saveCurrentSessionDraft()
    }

    fun addAttachment(attachment: ChatAttachmentDraft) {
        val current = mutableState.value
        if (current.attachments.size >= ChatAttachmentDraft.MAX_ATTACHMENTS) {
            mutableState.value = current.copy(errorMessage = "첨부 파일은 최대 ${ChatAttachmentDraft.MAX_ATTACHMENTS}개까지 보낼 수 있습니다.")
            return
        }
        val nextTotal = current.attachments.sumOf { it.sizeBytes } + attachment.sizeBytes
        if (nextTotal > ChatAttachmentDraft.MAX_TOTAL_BYTES) {
            mutableState.value = current.copy(errorMessage = "전체 첨부 용량은 최대 12MB까지 보낼 수 있습니다.")
            return
        }
        mutableState.value = current.copy(
            attachments = (current.attachments + attachment).toImmutableList(),
            errorMessage = null,
        )
        saveCurrentSessionDraft()
    }

    fun removeAttachment(attachmentId: String) {
        val current = mutableState.value
        mutableState.value = current.copy(
            attachments = current.attachments.filterNot { it.id == attachmentId }.toImmutableList(),
            errorMessage = null,
        )
        saveCurrentSessionDraft()
    }

    fun reportAttachmentError(message: String) {
        mutableState.value = mutableState.value.copy(errorMessage = message)
    }

    fun refresh() {
        val current = mutableState.value
        val sid = current.sessionId
        if (sid.isBlank()) return
        mutableState.value = current.copy(reloadCount = current.reloadCount + 1)
        loadInternal(sid, suppressFailureUi = false)
        loadWorkItemsInternal(sid, preserveError = false)
        val projectId = current.session?.projectId?.trim().orEmpty()
        if (current.messages.isEmpty() && projectId.isNotEmpty() && current.session?.isArchived != true) {
            if (current.projectMode != ProjectMode.GENERAL) {
                loadStarterIssuesInternal(sid, projectId)
            }
            loadNextSessionMemoriesInternal(sid, projectId)
        }
    }

    fun refreshStarterIssues() {
        val current = mutableState.value
        val sid = current.sessionId
        val projectId = current.session?.projectId?.trim().orEmpty()
        if (sid.isBlank() || projectId.isEmpty() || current.messages.isNotEmpty() || current.session?.isArchived == true || current.projectMode == ProjectMode.GENERAL) {
            return
        }
        loadStarterIssuesInternal(sid, projectId)
    }

    fun selectUsageExample(exampleDraft: String) {
        val current = mutableState.value
        if (current.messages.isNotEmpty() || current.session?.isArchived == true) return
        val composerState = buildStarterComposerState(current)
        when (val outcome = StarterIssuesDraftPolicy.fillFromUsageExample(composerState, exampleDraft)) {
            is StarterDraftInsertionOutcome.Filled -> {
                mutableState.value = current.copy(
                    inputText = outcome.nextState.draftText,
                    errorMessage = null,
                    starter = current.starter.copy(
                        selectedIssueRef = null,
                        draftNotice = null,
                        sendBlockStatus = null,
                        sendBlockNotice = null,
                        cursorToEndRevision = current.starter.cursorToEndRevision + 1,
                    ),
                )
                saveCurrentSessionDraft()
            }
            is StarterDraftInsertionOutcome.PreservedExisting -> {
                mutableState.value = current.copy(
                    starter = current.starter.copy(
                        draftNotice = ProjectSessionStarterCopy.preservationNotice(outcome.reason),
                    ),
                )
            }
        }
    }

    fun selectStarterIssueForDraft(item: StarterIssueItem) {
        val current = mutableState.value
        if (current.messages.isNotEmpty() || current.session?.isArchived == true) return
        val projectId = current.session?.projectId?.trim().orEmpty()
        val composerState = buildStarterComposerState(current)
        when (val outcome = StarterIssuesDraftPolicy.fillFromStarterIssue(composerState, projectId, item)) {
            is StarterDraftInsertionOutcome.Filled -> {
                mutableState.value = current.copy(
                    inputText = outcome.nextState.draftText,
                    errorMessage = null,
                    starter = current.starter.copy(
                        selectedIssueRef = outcome.nextState.selectedIssueRef,
                        detailIssue = null,
                        draftNotice = null,
                        sendBlockStatus = null,
                        sendBlockNotice = null,
                        cursorToEndRevision = current.starter.cursorToEndRevision + 1,
                    ),
                )
                saveCurrentSessionDraft()
            }
            is StarterDraftInsertionOutcome.PreservedExisting -> {
                mutableState.value = current.copy(
                    starter = current.starter.copy(
                        detailIssue = null,
                        draftNotice = ProjectSessionStarterCopy.preservationNotice(outcome.reason),
                    ),
                )
            }
        }
    }

    fun openStarterIssueDetail(item: StarterIssueItem?) {
        val current = mutableState.value
        mutableState.value = current.copy(
            starter = current.starter.copy(detailIssue = item),
        )
    }

    fun clearSelectedStarterIssue() {
        val current = mutableState.value
        mutableState.value = current.copy(
            starter = current.starter.copy(
                selectedIssueRef = null,
                sendBlockStatus = null,
                sendBlockNotice = null,
            ),
        )
    }

    fun toggleStarterGuide(open: Boolean) {
        val current = mutableState.value
        mutableState.value = current.copy(
            starter = current.starter.copy(isGuideOpen = open),
        )
    }

    fun setStartersHidden(hidden: Boolean) {
        val current = mutableState.value
        mutableState.value = current.copy(
            starter = current.starter.copy(
                isHidden = hidden,
                isGuideOpen = if (hidden) false else current.starter.isGuideOpen,
            ),
        )
    }

    fun dismissStarterNotice() {
        val current = mutableState.value
        mutableState.value = current.copy(
            starter = current.starter.copy(
                draftNotice = null,
                sendBlockStatus = null,
                sendBlockNotice = null,
            ),
        )
    }

    fun setImeComposing(composing: Boolean) {
        val current = mutableState.value
        if (current.starter.isImeComposing == composing) return
        mutableState.value = current.copy(
            starter = current.starter.copy(isImeComposing = composing),
        )
    }

    private fun currentHostSessionKey(sessionId: String): String {
        val host = hostRepository?.activeProfile?.value
        val hostKey = host?.let { "${it.id}:${it.baseUrl}:${it.scope}:${it.pairedAtEpochMs}" } ?: "no-host"
        return "$hostKey|$sessionId"
    }

    private fun buildStarterComposerState(uiState: ProjectSessionUiState): StarterDraftComposerState {
        val isReadOnly = hostRepository?.activeProfile?.value?.scope?.let { !MobileScope.isMobileOwner(it) } ?: false
        return StarterDraftComposerState(
            draftText = uiState.inputText,
            hasAttachments = uiState.attachments.isNotEmpty(),
            isImeComposing = uiState.starter.isImeComposing,
            hasConflict = false,
            isSending = uiState.isSending || uiState.starter.isRevalidatingForSend,
            isRestoring = uiState.isLoading,
            selectedIssueRef = uiState.starter.selectedIssueRef,
            isReadOnlyScope = isReadOnly,
            activeProjectId = uiState.session?.projectId,
            hostSessionKey = currentHostSessionKey(uiState.sessionId),
        )
    }

    private fun loadStarterIssuesInternal(sessionId: String, projectId: String) {
        if (mutableState.value.projectMode == ProjectMode.GENERAL) return
        val repo = starterIssuesRepository ?: return
        val cleanProjectId = projectId.trim()
        if (cleanProjectId.isEmpty()) return
        val hostSessionKey = currentHostSessionKey(sessionId)
        starterIssuesJob?.cancel()
        val token = starterRequestGuard.beginRequest(cleanProjectId, hostSessionKey)
        val before = mutableState.value
        val shouldShowLoading = before.starter.items.isEmpty() || before.starter.loadedProjectId != cleanProjectId
        if (before.sessionId == sessionId) {
            mutableState.value = before.copy(
                starter = before.starter.copy(
                    isLoading = shouldShowLoading,
                    loadedProjectId = cleanProjectId,
                ),
            )
        }
        starterIssuesJob = viewModelScope.launch {
            val result = try {
                repo.listStarterIssues(
                    projectId = cleanProjectId,
                    limit = StarterIssuesListResult.DEFAULT_LIMIT,
                )
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (_: Throwable) {
                StarterIssuesListResult(
                    status = StarterIssuesStatus.SYNC_FAILED,
                    items = emptyList(),
                    errorCode = "unexpected_error",
                )
            }
            val currentKey = currentHostSessionKey(sessionId)
            if (!starterRequestGuard.isCurrent(token, cleanProjectId, currentKey) ||
                visibleSessionId != sessionId ||
                mutableState.value.sessionId != sessionId
            ) {
                if (currentKey != hostSessionKey &&
                    starterRequestGuard.isCurrent(token, cleanProjectId, hostSessionKey) &&
                    mutableState.value.sessionId == sessionId
                ) {
                    val staleLatest = mutableState.value
                    mutableState.value = staleLatest.copy(
                        starter = staleLatest.starter.copy(
                            isLoading = false,
                            items = persistentListOf(),
                            detailIssue = null,
                            selectedIssueRef = null,
                        ),
                    )
                }
                return@launch
            }
            val latest = mutableState.value
            if (latest.messages.isNotEmpty() ||
                latest.session?.isArchived == true ||
                latest.session?.projectId?.trim() != cleanProjectId
            ) {
                return@launch
            }
            if (result.status == StarterIssuesStatus.UNAUTHORIZED) {
                hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
            }
            val safeItems = result.safeItems.toImmutableList()
            val keptDetail = latest.starter.detailIssue?.takeIf { existing ->
                safeItems.any { it.number == existing.number && it.repo.equals(existing.repo, ignoreCase = true) }
            }
            val keptRef = latest.starter.selectedIssueRef?.takeIf {
                result.status != StarterIssuesStatus.UNAUTHORIZED && result.status != StarterIssuesStatus.UNLINKED
            }
            mutableState.value = latest.copy(
                starter = latest.starter.copy(
                    isLoading = false,
                    isLoadedOnce = true,
                    loadedProjectId = cleanProjectId,
                    status = result.status,
                    repo = result.repo,
                    syncedAt = result.syncedAt,
                    items = safeItems,
                    detailIssue = keptDetail,
                    selectedIssueRef = keptRef,
                    errorCode = result.errorCode,
                    forbiddenKind = result.forbiddenKind,
                    conflictKind = result.conflictKind,
                ),
            )
        }
    }

    fun refreshWorkItems() {
        val sid = mutableState.value.sessionId
        if (sid.isBlank()) return
        loadWorkItemsInternal(sid, preserveError = false)
        if (mutableState.value.workItems.showHistory) {
            loadWorkItemHistoryInternal(sid, mutableState.value.workItems.historyFilterItemId)
        }
    }

    fun dismissWorkItemsNotice() {
        val current = mutableState.value
        mutableState.value = current.copy(
            workItems = current.workItems.copy(noticeMessage = null, errorMessage = null),
        )
    }

    fun createWorkItem(
        title: String,
        assignee: String? = null,
        verbatimConstraint: String? = null,
        fromTodoSheet: Boolean = false,
    ) {
        val repo = workItemsRepository ?: return
        val current = mutableState.value
        val sid = current.sessionId
        val cleanTitle = title.trim()
        if (sid.isBlank() || cleanTitle.isEmpty() || current.workItems.isMutating) return
        if (current.isConnectionLost) {
            mutableState.value = current.copy(
                workItems = current.workItems.copy(
                    errorMessage = "오프라인 상태에서는 작업 항목을 수정할 수 없습니다.",
                    noticeMessage = null,
                ),
            )
            return
        }
        val cleanAssignee = assignee?.trim()?.takeIf { it.isNotEmpty() }
        val cleanConstraint = verbatimConstraint?.trim()?.takeIf { it.isNotEmpty() }
        val fingerprint = PendingCreateFingerprint(
            sessionId = sid,
            title = cleanTitle,
            assignee = cleanAssignee,
            verbatimConstraint = cleanConstraint,
        )
        val idempotencyKey = if (pendingCreateFingerprint == fingerprint && pendingCreateIdempotencyKey != null) {
            pendingCreateIdempotencyKey!!
        } else {
            "and-create-${UUID.randomUUID()}".also {
                pendingCreateFingerprint = fingerprint
                pendingCreateIdempotencyKey = it
            }
        }
        workItemsJob?.cancel()
        workItemsJob = null
        workItemsGeneration += 1L
        val mutationEpoch = ++workItemsSessionEpoch
        mutableState.value = current.copy(
            workItems = current.workItems.copy(isMutating = true, errorMessage = null, noticeMessage = null),
        )
        workItemsMutationJob?.cancel()
        workItemsMutationJob = viewModelScope.launch {
            repo.createWorkItem(
                sessionId = sid,
                request = CreateSessionWorkItemRequest(
                    title = cleanTitle,
                    assignee = cleanAssignee,
                    verbatimConstraint = cleanConstraint,
                    idempotencyKey = idempotencyKey,
                ),
            ).onSuccess { snapshot ->
                if (mutationEpoch != workItemsSessionEpoch || visibleSessionId != sid || mutableState.value.sessionId != sid) {
                    return@onSuccess
                }
                pendingCreateFingerprint = null
                pendingCreateIdempotencyKey = null
                workItemsGeneration += 1L
                val latest = mutableState.value
                mutableState.value = latest.copy(
                    isConnectionLost = false,
                    workItems = latest.workItems.copy(
                        items = mergeMonotonicWorkItems(latest.workItems.items, snapshot.workItems),
                        completionAuthority = snapshot.completionAuthority,
                        isRunDoneTruth = snapshot.isRunDoneTruth,
                        isMutating = false,
                        isLoadedOnce = true,
                        errorMessage = null,
                        noticeMessage = if (snapshot.deduplicated) "이미 반영된 작업 항목입니다 (중복 방지)" else null,
                        createSuccessSeq = latest.workItems.createSuccessSeq + 1L,
                        createSuccessFromTodoSheet = fromTodoSheet,
                    ),
                )
                if (latest.workItems.showHistory) {
                    loadWorkItemHistoryInternal(sid, latest.workItems.historyFilterItemId)
                }
            }.onFailure { error ->
                if (error is CancellationException) throw error
                if (error is UnauthorizedSessionException) {
                    hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
                }
                if (mutationEpoch != workItemsSessionEpoch || mutableState.value.sessionId != sid) return@onFailure
                val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                val latest = mutableState.value
                mutableState.value = latest.copy(
                    isConnectionLost = latest.isConnectionLost || offlineError,
                    workItems = latest.workItems.copy(
                        isMutating = false,
                        errorMessage = error.message ?: "작업 항목을 저장하지 못했습니다",
                    ),
                )
            }
        }
    }

    fun transitionWorkItem(
        itemId: String,
        targetStatus: SessionWorkItemStatus,
        evidenceRef: String? = null,
    ) {
        val repo = workItemsRepository ?: return
        val current = mutableState.value
        val sid = current.sessionId
        if (sid.isBlank() || current.workItems.isMutating) return
        if (current.isConnectionLost) {
            mutableState.value = current.copy(
                workItems = current.workItems.copy(
                    errorMessage = "오프라인 상태에서는 작업 항목을 수정할 수 없습니다.",
                    noticeMessage = null,
                ),
            )
            return
        }
        val item = current.workItems.items.firstOrNull { it.id == itemId } ?: return
        val allowReopen = if (item.status.isTerminal && !targetStatus.isTerminal) true else null
        val effectiveEvidence = evidenceRef?.trim()?.takeIf { it.isNotEmpty() }
        if (targetStatus == SessionWorkItemStatus.VERIFIED_DONE && effectiveEvidence == null) {
            mutableState.value = current.copy(
                workItems = current.workItems.copy(
                    errorMessage = "완료 확인에는 종결 근거를 입력해 주세요",
                    noticeMessage = null,
                ),
            )
            return
        }
        val idempotencyKey = buildTransitionIdempotencyKey(
            sessionId = sid,
            itemId = itemId,
            revision = item.revision,
            targetStatus = targetStatus,
            evidenceRef = effectiveEvidence,
        )
        workItemsJob?.cancel()
        workItemsJob = null
        workItemsGeneration += 1L
        val mutationEpoch = ++workItemsSessionEpoch
        mutableState.value = current.copy(
            workItems = current.workItems.copy(isMutating = true, errorMessage = null, noticeMessage = null),
        )
        workItemsMutationJob?.cancel()
        workItemsMutationJob = viewModelScope.launch {
            repo.transitionWorkItem(
                sessionId = sid,
                itemId = itemId,
                request = TransitionSessionWorkItemRequest(
                    status = targetStatus,
                    expectedRevision = item.revision,
                    evidenceRef = effectiveEvidence,
                    idempotencyKey = idempotencyKey,
                    allowReopen = allowReopen,
                ),
            ).onSuccess { snapshot ->
                if (mutationEpoch != workItemsSessionEpoch || visibleSessionId != sid || mutableState.value.sessionId != sid) {
                    return@onSuccess
                }
                workItemsGeneration += 1L
                val latest = mutableState.value
                mutableState.value = latest.copy(
                    isConnectionLost = false,
                    workItems = latest.workItems.copy(
                        items = mergeMonotonicWorkItems(latest.workItems.items, snapshot.workItems),
                        completionAuthority = snapshot.completionAuthority,
                        isRunDoneTruth = snapshot.isRunDoneTruth,
                        isMutating = false,
                        isLoadedOnce = true,
                        errorMessage = null,
                        noticeMessage = if (snapshot.deduplicated) "이미 반영된 상태 변경입니다 (중복 방지)" else null,
                        transitionSuccessSeq = latest.workItems.transitionSuccessSeq + 1L,
                        lastTransitionedItemId = itemId,
                    ),
                )
                if (latest.workItems.showHistory) {
                    loadWorkItemHistoryInternal(sid, latest.workItems.historyFilterItemId)
                }
            }.onFailure { error ->
                if (error is CancellationException) throw error
                if (error is UnauthorizedSessionException) {
                    hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
                }
                if (mutationEpoch != workItemsSessionEpoch || mutableState.value.sessionId != sid) return@onFailure
                val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                val latest = mutableState.value
                mutableState.value = latest.copy(
                    isConnectionLost = latest.isConnectionLost || offlineError,
                    workItems = latest.workItems.copy(
                        isMutating = false,
                        errorMessage = error.message ?: "작업 상태를 변경하지 못했습니다",
                    ),
                )
                if (error is SessionWorkItemConflictException) {
                    loadWorkItemsInternal(sid, preserveError = true)
                    if (latest.workItems.showHistory) {
                        loadWorkItemHistoryInternal(sid, latest.workItems.historyFilterItemId)
                    }
                }
            }
        }
    }

    fun toggleWorkItemHistory(itemId: String? = null) {
        val current = mutableState.value
        val sid = current.sessionId
        if (sid.isBlank()) return
        val nextShow = if (itemId == null && current.workItems.historyFilterItemId == null) {
            !current.workItems.showHistory
        } else if (itemId != null && current.workItems.showHistory && current.workItems.historyFilterItemId == itemId) {
            false
        } else {
            true
        }
        val nextFilter = if (nextShow) itemId else null
        val filterChanged = nextShow && nextFilter != current.workItems.historyFilterItemId
        mutableState.value = current.copy(
            workItems = current.workItems.copy(
                showHistory = nextShow,
                historyFilterItemId = nextFilter,
                history = if (filterChanged) persistentListOf() else current.workItems.history,
            ),
        )
        if (nextShow) {
            loadWorkItemHistoryInternal(sid, nextFilter)
        }
    }

    private fun mergeMonotonicWorkItems(
        existing: List<SessionWorkItem>,
        incoming: List<SessionWorkItem>,
    ): ImmutableList<SessionWorkItem> {
        if (existing.isEmpty()) return incoming.toImmutableList()
        val existingById = existing.associateBy { it.id }
        return incoming.map { item ->
            val prev = existingById[item.id]
            if (prev != null && prev.revision > item.revision) prev else item
        }.toImmutableList()
    }

    private fun buildTransitionIdempotencyKey(
        sessionId: String,
        itemId: String,
        revision: Long,
        targetStatus: SessionWorkItemStatus,
        evidenceRef: String?,
    ): String {
        val encoded = "${sessionId.length}:$sessionId|${itemId.length}:$itemId|$revision|${targetStatus.wire}|${evidenceRef?.length ?: -1}:${evidenceRef.orEmpty()}"
        val digest = MessageDigest.getInstance("SHA-256").digest(encoded.toByteArray(Charsets.UTF_8))
        val hex = digest.take(8).joinToString("") { b -> "%02x".format(b.toInt() and 0xff) }
        return "and-tr-$revision-${targetStatus.wire}-$hex"
    }

    private fun loadWorkItemsInternal(sessionId: String, preserveError: Boolean) {
        val repo = workItemsRepository ?: return
        workItemsJob?.cancel()
        val epoch = workItemsSessionEpoch
        val generation = ++workItemsGeneration
        workItemsJob = viewModelScope.launch {
            val before = mutableState.value
            if (before.sessionId == sessionId) {
                mutableState.value = before.copy(
                    workItems = before.workItems.copy(
                        isLoading = !before.workItems.isLoadedOnce,
                        errorMessage = if (preserveError) before.workItems.errorMessage else null,
                    ),
                )
            }
            repo.listWorkItems(sessionId)
                .onSuccess { snapshot ->
                    if (epoch != workItemsSessionEpoch ||
                        generation != workItemsGeneration ||
                        visibleSessionId != sessionId ||
                        mutableState.value.sessionId != sessionId
                    ) {
                        return@onSuccess
                    }
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        isConnectionLost = false,
                        workItems = latest.workItems.copy(
                            items = mergeMonotonicWorkItems(latest.workItems.items, snapshot.workItems),
                            completionAuthority = snapshot.completionAuthority,
                            isRunDoneTruth = snapshot.isRunDoneTruth,
                            isLoading = false,
                            isLoadedOnce = true,
                            errorMessage = if (preserveError) latest.workItems.errorMessage else null,
                        ),
                    )
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (error is UnauthorizedSessionException) {
                        hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
                    }
                    if (epoch != workItemsSessionEpoch ||
                        generation != workItemsGeneration ||
                        visibleSessionId != sessionId ||
                        mutableState.value.sessionId != sessionId
                    ) {
                        return@onFailure
                    }
                    val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        isConnectionLost = latest.isConnectionLost || offlineError,
                        workItems = latest.workItems.copy(
                            isLoading = false,
                            errorMessage = latest.workItems.errorMessage ?: (error.message ?: "작업 체크리스트를 불러오지 못했습니다"),
                        ),
                    )
                }
        }
    }

    private fun loadWorkItemHistoryInternal(sessionId: String, itemId: String?) {
        val repo = workItemsRepository ?: return
        workItemsHistoryJob?.cancel()
        val epoch = workItemsSessionEpoch
        val generation = ++workItemsHistoryGeneration
        workItemsHistoryJob = viewModelScope.launch {
            val before = mutableState.value
            if (before.sessionId == sessionId) {
                mutableState.value = before.copy(
                    workItems = before.workItems.copy(isLoadingHistory = true),
                )
            }
            repo.listHistory(sessionId, itemId)
                .onSuccess { snapshot ->
                    if (epoch != workItemsSessionEpoch ||
                        generation != workItemsHistoryGeneration ||
                        visibleSessionId != sessionId ||
                        mutableState.value.sessionId != sessionId
                    ) {
                        return@onSuccess
                    }
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        isConnectionLost = false,
                        workItems = latest.workItems.copy(
                            history = snapshot.history.toImmutableList(),
                            completionAuthority = snapshot.completionAuthority,
                            isRunDoneTruth = snapshot.isRunDoneTruth,
                            isLoadingHistory = false,
                        ),
                    )
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (error is UnauthorizedSessionException) {
                        hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
                    }
                    if (epoch != workItemsSessionEpoch ||
                        generation != workItemsHistoryGeneration ||
                        visibleSessionId != sessionId ||
                        mutableState.value.sessionId != sessionId
                    ) {
                        return@onFailure
                    }
                    val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        isConnectionLost = latest.isConnectionLost || offlineError,
                        workItems = latest.workItems.copy(
                            isLoadingHistory = false,
                            errorMessage = error.message ?: "작업 변경 이력을 불러오지 못했습니다",
                        ),
                    )
                }
        }
    }

    private fun refusesHeldQueueAction(messageId: String, waitsBehindHeld: Boolean): Boolean {
        val current = mutableState.value
        val index = current.queuedMessages.indexOfFirst { it.messageId == messageId }
        if (index < 0) return false
        val notice = when {
            current.queuedMessages[index].held -> NaraHeldQueueCopy.HELD_GUIDE
            waitsBehindHeld && current.queuedMessages.take(index).any { it.held } -> NaraHeldQueueCopy.BEHIND_GUIDE
            else -> return false
        }
        mutableState.value = current.copy(queueNoticeMessage = notice)
        return true
    }

    fun sendQueuedNow(messageId: String) {
        if (refusesHeldQueueAction(messageId, waitsBehindHeld = true)) return
        val current = mutableState.value
        val sid = current.sessionId
        val wasRunning = current.session?.isActiveTurn == true || !current.liveProgressLabel.isNullOrBlank()
        if (sid.isBlank() || messageId in current.busyQueuedMessageIds) return
        mutableState.value = current.copy(
            busyQueuedMessageIds = (current.busyQueuedMessageIds + messageId).toImmutableSet(),
            queueNoticeMessage = null,
        )
        viewModelScope.launch {
            repository.sendQueuedMessageNow(sid, messageId)
                .onSuccess {
                    if (mutableState.value.sessionId != sid) return@onSuccess
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        queuedMessages = latest.queuedMessages.filterNot { it.messageId == messageId }.toImmutableList(),
                        heldQueuedMessageIds = (latest.heldQueuedMessageIds - messageId).toImmutableSet(),
                        busyQueuedMessageIds = (latest.busyQueuedMessageIds - messageId).toImmutableSet(),
                        queueNoticeMessage = if (wasRunning) "하던 답을 멈추고 보냈어요." else "지금 보냈어요.",
                    )
                    refresh()
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (error is UnauthorizedSessionException) {
                        hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
                    }
                    if (mutableState.value.sessionId != sid) return@onFailure
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        busyQueuedMessageIds = (latest.busyQueuedMessageIds - messageId).toImmutableSet(),
                        queueNoticeMessage = error.message ?: "대기 말을 바로 보내지 못했어요.",
                    )
                }
        }
    }

    fun toggleKeepQueuedAfterTurn(messageId: String) {
        if (refusesHeldQueueAction(messageId, waitsBehindHeld = true)) return
        val current = mutableState.value
        val nextHeld = if (messageId in current.heldQueuedMessageIds) {
            current.heldQueuedMessageIds - messageId
        } else {
            current.heldQueuedMessageIds + messageId
        }
        mutableState.value = current.copy(
            heldQueuedMessageIds = nextHeld.toImmutableSet(),
            queueNoticeMessage = null,
        )
    }

    fun cancelQueuedMessage(messageId: String) {
        if (refusesHeldQueueAction(messageId, waitsBehindHeld = false)) return
        val current = mutableState.value
        val sid = current.sessionId
        val target = current.queuedMessages.firstOrNull { it.messageId == messageId } ?: return
        if (sid.isBlank() || messageId in current.busyQueuedMessageIds) return
        mutableState.value = current.copy(
            busyQueuedMessageIds = (current.busyQueuedMessageIds + messageId).toImmutableSet(),
            queueNoticeMessage = null,
        )
        viewModelScope.launch {
            repository.cancelQueuedMessage(sid, messageId)
                .onSuccess {
                    if (mutableState.value.sessionId != sid) return@onSuccess
                    val latest = mutableState.value
                    val restoredInput = when {
                        target.text.isBlank() -> latest.inputText
                        latest.inputText.isBlank() -> target.text
                        else -> "${latest.inputText}\n${target.text}"
                    }
                    val cancelNotice = if (target.text.isBlank()) {
                        "기다리던 말을 취소했어요."
                    } else {
                        "줄에서 빼고 입력창에 돌려놨어요."
                    }
                    mutableState.value = latest.copy(
                        queuedMessages = latest.queuedMessages.filterNot { it.messageId == messageId }.toImmutableList(),
                        heldQueuedMessageIds = (latest.heldQueuedMessageIds - messageId).toImmutableSet(),
                        busyQueuedMessageIds = (latest.busyQueuedMessageIds - messageId).toImmutableSet(),
                        inputText = restoredInput,
                        queueNoticeMessage = cancelNotice,
                    )
                    saveCurrentSessionDraft()
                    refresh()
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (error is UnauthorizedSessionException) {
                        hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
                    }
                    if (mutableState.value.sessionId != sid) return@onFailure
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        busyQueuedMessageIds = (latest.busyQueuedMessageIds - messageId).toImmutableSet(),
                        queueNoticeMessage = error.message ?: "대기 말을 취소하지 못했어요.",
                    )
                }
        }
    }

    fun interruptTurn(expectedSessionId: String = mutableState.value.sessionId) {
        val current = mutableState.value
        val sid = current.sessionId
        if (sid.isBlank() || sid != expectedSessionId || visibleSessionId != sid ||
            current.isInterrupting || current.isSending || current.session?.isArchived == true ||
            (current.session?.isActiveTurn != true && current.liveProgressLabel.isNullOrBlank())
        ) return
        val generation = ++interruptGeneration
        val progressId = lastProgressTurnId
        mutableState.value = current.copy(isInterrupting = true, errorMessage = null)
        viewModelScope.launch {
            val result = try {
                repository.interruptSession(sid).onFailure { error ->
                    if (error is CancellationException) throw error
                }
            } catch (cancel: CancellationException) {
                val latest = mutableState.value
                if (latest.sessionId == sid && generation == interruptGeneration && latest.isInterrupting) {
                    mutableState.value = latest.copy(isInterrupting = false)
                }
                throw cancel
            }
            val latest = mutableState.value
            if (latest.sessionId != sid || generation != interruptGeneration || !latest.isInterrupting) return@launch
            val error = result.exceptionOrNull()
            val status = result.getOrNull()
            val inactive = status == "idle" || status == "interrupted" || status == "stopped"
            val sameTurn = progressId == lastProgressTurnId && current.turnStartedAtEpochMs == latest.turnStartedAtEpochMs
            val failure = error?.message ?: if (error != null) "실행을 중단하지 못했습니다" else null
            mutableState.value = if (inactive && sameTurn) {
                progressId?.let(::recordTerminalTurn)
                lastProgressTurnId = null
                expectActivePollsRemaining = 0
                latest.copy(
                    isInterrupting = false,
                    liveProgressLabel = null,
                    turnStartedAtEpochMs = null,
                    errorMessage = null,
                )
            } else {
                latest.copy(isInterrupting = false, errorMessage = failure)
            }
            if (visibleSessionId == sid) {
                val notice = when {
                    failure != null -> failure
                    !inactive || !sameTurn -> "중단 결과를 확인하고 있습니다."
                    status == "idle" -> "서버에서 이 대화의 대기 상태를 확인했습니다. 파일 변경 여부는 확인되지 않았습니다."
                    else -> "서버에서 이 대화의 작업 중단을 확인했습니다. 파일 변경 여부는 확인되지 않았습니다."
                }
                effectChannel.trySend(notice)
                freshEpoch += 1
                loadInternal(sid, forcePoll = false, suppressFailureUi = latest.messages.isNotEmpty())
            }
        }
    }

    fun sendFollowup(prompt: String, providers: ProviderDirectory = ProviderDirectory()) {
        val trimmed = prompt.trim()
        val current = mutableState.value
        if (trimmed.isEmpty() ||
            current.sessionId.isBlank() ||
            current.isSending ||
            current.isContextHandoffInFlight ||
            current.sideChat.isSendingFollowUp ||
            current.sessionId in inFlightFollowUpTokens ||
            current.starter.isRevalidatingForSend ||
            current.recall.isVerifyingForSend
        ) {
            return
        }
        followupsRevision += 1L
        mutableState.value = current.copy(inputText = trimmed, followups = null)
        sendMessage(providers)
    }

    fun sendMessage(providers: ProviderDirectory = ProviderDirectory()) {
        val current = mutableState.value
        val sentText = current.inputText.trim()
        val sentAttachments = current.attachments
        if (current.sessionId.isBlank() ||
            current.session == null ||
            current.session.isArchived ||
            (sentText.isEmpty() && sentAttachments.isEmpty()) ||
            current.isSending ||
            current.isContextHandoffInFlight ||
            current.sideChat.isSendingFollowUp ||
            current.sessionId in inFlightFollowUpTokens ||
            current.starter.isRevalidatingForSend ||
            current.recall.isVerifyingForSend
        ) {
            return
        }
        val compactFocus = CompactCommand.focusOf(sentText)
        if (compactFocus != null) {
            requestCompact(current, sentText, compactFocus, providers)
            return
        }
        val clearNotice = current.composerNotice != null
        val clearCompaction =
            current.compaction.phase != SessionCompactionPhase.IDLE &&
                current.compaction.phase != SessionCompactionPhase.BUSY
        if (clearNotice || clearCompaction) {
            if (clearCompaction) compactionBySession.remove(current.sessionId)
            mutableState.value = current.copy(
                composerNotice = if (clearNotice) null else current.composerNotice,
                compaction = if (clearCompaction) SessionCompactionUiState() else current.compaction,
            )
        }
        val pending = mutableState.value
        val selectedRef = pending.starter.selectedIssueRef
        if (selectedRef == null) {
            verifyRecallAndSend(pending, sentText, sentAttachments)
            return
        }
        revalidateSelectedIssueAndSend(pending, selectedRef)
    }

    fun requestManualCompact(providers: ProviderDirectory, focus: String? = null, writable: Boolean = true) {
        val current = mutableState.value
        val sessionId = current.sessionId
        if (sessionId.isBlank() || sessionId in compactingSessionIds) return
        val normalizedFocus = focus?.trim().orEmpty()
        val host = hostRepository?.activeProfile?.value
        val refusal = CompactCommand.refusal(
            focus = normalizedFocus,
            writable = writable && host != null && MobileScope.isMobileOwner(host.scope),
            hasAttachments = false,
            hasLinkedTarget = false,
            provider = current.session?.provider,
            providers = providers,
        )
        val repository = compactRepository
        if (refusal != null || host == null || repository == null) {
            val failed = SessionCompactionUiState(
                phase = SessionCompactionPhase.FAILED,
                error = refusal ?: CompactCommand.FAILED_NOTICE,
                focus = normalizedFocus.takeIf { it.isNotEmpty() },
                requestSeq = ++compactRequestSeq,
            )
            compactionBySession[sessionId] = failed
            mutableState.value = current.copy(compaction = failed)
            return
        }
        launchCompaction(
            current = current,
            host = host,
            repository = repository,
            sessionId = sessionId,
            focus = normalizedFocus,
            sentText = null,
        )
    }

    fun retryCompaction(providers: ProviderDirectory, writable: Boolean = true) {
        val current = mutableState.value
        val existing = current.compaction
        if (existing.phase != SessionCompactionPhase.FAILED && existing.phase != SessionCompactionPhase.INTERRUPTED) return
        requestManualCompact(providers = providers, focus = existing.focus, writable = writable)
    }

    private fun requestCompact(
        current: ProjectSessionUiState,
        sentText: String,
        focus: String,
        providers: ProviderDirectory,
    ) {
        val sessionId = current.sessionId
        val host = hostRepository?.activeProfile?.value
        val refusal = CompactCommand.refusal(
            focus = focus,
            writable = host != null && MobileScope.isMobileOwner(host.scope),
            hasAttachments = current.attachments.isNotEmpty(),
            hasLinkedTarget = current.starter.selectedIssueRef != null || current.recall.attachedQuotes.isNotEmpty(),
            provider = current.session?.provider,
            providers = providers,
        )
        val repository = compactRepository
        if (refusal != null || host == null || repository == null) {
            mutableState.value = current.copy(composerNotice = refusal ?: CompactCommand.FAILED_NOTICE)
            return
        }
        launchCompaction(
            current = current,
            host = host,
            repository = repository,
            sessionId = sessionId,
            focus = focus,
            sentText = sentText,
        )
    }

    private fun launchCompaction(
        current: ProjectSessionUiState,
        host: com.agentflow.mobile.core.model.HostProfile,
        repository: SessionParityRepository,
        sessionId: String,
        focus: String,
        sentText: String?,
    ) {
        if (!compactingSessionIds.add(sessionId)) return
        val hostSessionKey = currentHostSessionKey(sessionId)
        val requestSeq = ++compactRequestSeq
        val (initialAnchorId, initialAnchorCaptured) = captureCompactionAnchor(current, sessionId)
        val busyState = SessionCompactionUiState(
            phase = SessionCompactionPhase.BUSY,
            error = null,
            focus = focus.takeIf { it.isNotEmpty() },
            requestSeq = requestSeq,
            anchorMessageId = initialAnchorId,
            anchorCaptured = initialAnchorCaptured,
        )
        compactionBySession[sessionId] = busyState
        mutableState.value = current.copy(
            composerNotice = null,
            compaction = busyState,
            errorMessage = null,
        )
        viewModelScope.launch {
            val result = try {
                repository.compactSession(host, sessionId, focus.takeIf { it.isNotEmpty() })
            } finally {
                compactingSessionIds.remove(sessionId)
            }
            val thrown = result.exceptionOrNull()
            if (thrown is CancellationException) {
                if (compactionBySession[sessionId]?.requestSeq == requestSeq) {
                    val interrupted = busyState.copy(phase = SessionCompactionPhase.INTERRUPTED)
                    compactionBySession[sessionId] = interrupted
                    if (mutableState.value.sessionId == sessionId) {
                        mutableState.value = mutableState.value.copy(compaction = interrupted)
                    }
                }
                throw thrown
            }
            if (currentHostSessionKey(sessionId) != hostSessionKey) return@launch
            val recorded = compactionBySession[sessionId] ?: return@launch
            if (recorded.requestSeq != requestSeq) return@launch
            val latest = mutableState.value
            val nextState = if (result.isSuccess) {
                val (anchorId, anchorCaptured) = if (recorded.anchorCaptured) {
                    recorded.anchorMessageId to true
                } else {
                    captureCompactionAnchor(latest, sessionId)
                }
                busyState.copy(
                    phase = SessionCompactionPhase.DONE,
                    error = null,
                    anchorMessageId = anchorId,
                    anchorCaptured = anchorCaptured,
                )
            } else {
                busyState.copy(
                    phase = SessionCompactionPhase.FAILED,
                    error = thrown?.message?.takeIf { it.isNotBlank() } ?: CompactCommand.FAILED_NOTICE,
                )
            }
            compactionBySession[sessionId] = nextState
            if (latest.sessionId != sessionId) {
                if (sentText != null) {
                    val saved = draftsBySessionId[sessionId]
                    if (result.isSuccess && saved != null && saved.composer.text.trim() == sentText) {
                        val cleared = saved.copy(composer = saved.composer.copy(text = ""))
                        if (cleared.hasContent) draftsBySessionId[sessionId] = cleared else draftsBySessionId.remove(sessionId)
                    }
                }
                return@launch
            }
            mutableState.value = latest.copy(
                inputText = if (sentText != null && result.isSuccess && latest.inputText.trim() == sentText) "" else latest.inputText,
                composerNotice = null,
                compaction = nextState,
            )
            saveCurrentSessionDraft()
            if (result.isSuccess && visibleSessionId == sessionId) {
                loadInternal(sessionId = sessionId, forcePoll = true, suppressFailureUi = true)
            }
        }
    }

    private fun revalidateSelectedIssueAndSend(
        snapshot: ProjectSessionUiState,
        selectedRef: StarterIssueRef,
    ) {
        val sessionId = snapshot.sessionId
        val hostSessionKey = currentHostSessionKey(sessionId)
        val repo = starterIssuesRepository
        if (repo == null) {
            val unavailable = StarterIssueRevalidationResult(
                valid = false,
                status = StarterIssueRevalidationStatus.UNSUPPORTED,
                number = selectedRef.number,
                errorCode = "starter_issues_unavailable",
            )
            applyBlockedPreSendOutcome(snapshot, unavailable)
            return
        }
        mutableState.value = snapshot.copy(
            starter = snapshot.starter.copy(
                isRevalidatingForSend = true,
                sendBlockStatus = null,
                sendBlockNotice = null,
                draftNotice = null,
            ),
            errorMessage = null,
        )
        starterRevalidationJob?.cancel()
        starterRevalidationJob = viewModelScope.launch {
            val revalidation = try {
                repo.revalidateStarterIssue(
                    projectId = selectedRef.projectId,
                    number = selectedRef.number,
                    expectedRepo = selectedRef.repo,
                    forSend = true,
                )
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (_: Throwable) {
                StarterIssueRevalidationResult(
                    valid = false,
                    status = StarterIssueRevalidationStatus.SYNC_FAILED,
                    number = selectedRef.number,
                    errorCode = "revalidation_failed",
                )
            }
            if (visibleSessionId != sessionId || mutableState.value.sessionId != sessionId) {
                return@launch
            }
            val latest = mutableState.value
            if (currentHostSessionKey(sessionId) != hostSessionKey) {
                mutableState.value = latest.copy(
                    starter = latest.starter.copy(
                        isRevalidatingForSend = false,
                        selectedIssueRef = null,
                        sendBlockStatus = StarterIssueRevalidationStatus.OFFLINE,
                        sendBlockNotice = ProjectSessionStarterCopy.sendBlockedMessage(
                            status = StarterIssueRevalidationStatus.OFFLINE,
                            conflictKind = null,
                            forbiddenKind = null,
                        ),
                    ),
                )
                return@launch
            }
            val latestTrimmed = latest.inputText.trim()
            if (latest.starter.selectedIssueRef != selectedRef ||
                (latestTrimmed.isEmpty() && latest.attachments.isEmpty())
            ) {
                mutableState.value = latest.copy(
                    starter = latest.starter.copy(isRevalidatingForSend = false),
                )
                return@launch
            }
            val composerState = buildStarterComposerState(
                latest.copy(starter = latest.starter.copy(isRevalidatingForSend = false)),
            )
            when (val outcome = StarterIssuesDraftPolicy.applyPreSendRevalidation(composerState, revalidation)) {
                is StarterPreSendOutcome.Allowed -> {
                    val updated = latest.copy(
                        starter = latest.starter.copy(
                            isRevalidatingForSend = false,
                            sendBlockStatus = null,
                            sendBlockNotice = null,
                        ),
                    )
                    mutableState.value = updated
                    verifyRecallAndSend(updated, latestTrimmed, latest.attachments)
                }
                is StarterPreSendOutcome.BlockedPreservingDraft -> {
                    applyBlockedPreSendOutcome(latest, revalidation, outcome)
                }
            }
        }
    }

    private fun applyBlockedPreSendOutcome(
        current: ProjectSessionUiState,
        revalidation: StarterIssueRevalidationResult,
        outcome: StarterPreSendOutcome.BlockedPreservingDraft? = null,
    ) {
        val resolvedOutcome = outcome ?: (
            StarterIssuesDraftPolicy.applyPreSendRevalidation(
                buildStarterComposerState(current.copy(starter = current.starter.copy(isRevalidatingForSend = false))),
                revalidation,
            ) as StarterPreSendOutcome.BlockedPreservingDraft
            )
        if (resolvedOutcome.status == StarterIssueRevalidationStatus.UNAUTHORIZED) {
            hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
        }
        val notice = ProjectSessionStarterCopy.sendBlockedMessage(
            status = resolvedOutcome.status,
            conflictKind = revalidation.conflictKind,
            forbiddenKind = revalidation.forbiddenKind,
        )
        mutableState.value = current.copy(
            starter = current.starter.copy(
                isRevalidatingForSend = false,
                selectedIssueRef = resolvedOutcome.nextState.selectedIssueRef,
                sendBlockStatus = resolvedOutcome.status,
                sendBlockNotice = notice,
            ),
        )
    }

    private fun verifyRecallAndSend(
        snapshot: ProjectSessionUiState,
        sentText: String,
        sentAttachments: List<ChatAttachmentDraft>,
    ) {
        val sessionId = snapshot.sessionId
        val attachedQuotes = snapshot.recall.attachedQuotes
        val isFirstTurn = snapshot.messages.isEmpty() && snapshot.session?.isArchived != true
        val hasPendingExcludedSend = pendingExcludedSendIds(
            sessionId = sessionId,
            text = sentText,
            attachments = sentAttachments,
            attachedQuotes = attachedQuotes,
            excludedMemoryIds = snapshot.recall.excludedMemoryIds,
            isArchived = snapshot.session?.isArchived == true,
        ) != null
        val rawExcludedIds = if (isFirstTurn || hasPendingExcludedSend) {
            snapshot.recall.excludedMemoryIds
        } else {
            emptySet()
        }
        if (attachedQuotes.isEmpty() && rawExcludedIds.isEmpty()) {
            send(
                sentText = sentText,
                sentAttachments = sentAttachments,
                clientMessageId = resolveRecallClientMessageId(
                    sessionId = sessionId,
                    text = sentText,
                    attachmentIds = sentAttachments.mapTo(HashSet()) { it.id },
                ),
            )
            return
        }
        val host = hostRepository?.activeProfile?.value
        if (host != null && sessionExpiry?.isExpired(host) == true) {
            reportRecallSendBlocked(ConversationRecallBlockReason.Unauthorized)
            return
        }
        if (host == null || snapshot.isConnectionLost) {
            reportRecallSendBlocked(ConversationRecallBlockReason.Offline)
            return
        }
        if (!MobileScope.isMobileOwner(host.scope)) {
            reportRecallSendBlocked(ConversationRecallBlockReason.Readonly)
            return
        }
        val repo = recallRepository
        if (repo == null) {
            reportRecallSendBlocked(ConversationRecallBlockReason.OldServer)
            return
        }
        val startHostSessionKey = currentHostSessionKey(sessionId)
        val startHostId = host.id
        val startProjectId = snapshot.session?.projectId?.trim()?.takeIf { it.isNotEmpty() }
        val epoch = recallEpoch
        val verifySeq = ++recallVerifySeq
        mutableState.value = snapshot.copy(
            recall = snapshot.recall.copy(
                isVerifyingForSend = true,
                sendBlockReason = null,
            ),
            errorMessage = null,
        )
        recallVerifyJob?.cancel()
        recallVerifyJob = viewModelScope.launch {
            val capsResult = repo.loadCapabilities()
            if (epoch != recallEpoch ||
                verifySeq != recallVerifySeq ||
                visibleSessionId != sessionId ||
                mutableState.value.sessionId != sessionId
            ) {
                return@launch
            }
            if (currentHostSessionKey(sessionId) != startHostSessionKey) {
                handleRecallHostContextChanged(sessionId)
                return@launch
            }
            val liveCaps = capsResult.getOrElse { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry?.expire(host)
                }
                reportRecallSendBlocked(reason)
                return@launch
            }
            mutableState.value = mutableState.value.copy(
                recall = mutableState.value.recall.copy(
                    capabilities = liveCaps,
                    capabilitiesError = null,
                ),
            )
            if (rawExcludedIds.isNotEmpty()) {
                val memoryGate = ConversationRecallPolicy.evaluateApprovedRecallGate(
                    capabilities = liveCaps,
                    isConnected = true,
                    authExpired = false,
                    scope = host.scope,
                )
                memoryGate.blockReason?.let { reason ->
                    reportRecallSendBlocked(reason)
                    return@launch
                }
                val latestBeforeQuotes = mutableState.value
                val latestForExcludes = latestBeforeQuotes.recall
                if (latestForExcludes.isLoadingMemories) {
                    reportRecallSendBlocked(ConversationRecallBlockReason.Checking)
                    return@launch
                }
                latestForExcludes.memoriesError?.let { reason ->
                    reportRecallSendBlocked(reason)
                    return@launch
                }
                val retryExcludedIds = pendingExcludedSendIds(
                    sessionId = sessionId,
                    text = latestBeforeQuotes.inputText,
                    attachments = latestBeforeQuotes.attachments,
                    attachedQuotes = latestForExcludes.attachedQuotes,
                    excludedMemoryIds = rawExcludedIds,
                    isArchived = latestBeforeQuotes.session?.isArchived == true,
                )
                val excludeValidation = runCatching {
                    if (retryExcludedIds != null) {
                        ConversationRecallPolicy.validateExcludeMemoryIds(retryExcludedIds)
                    } else {
                        ConversationRecallPolicy.validatedSendableExcludeMemoryIds(
                            excluded = rawExcludedIds,
                            plannedIds = latestForExcludes.nextSessionPlan?.memoryIds.orEmpty(),
                        )
                    }
                }
                if (excludeValidation.isFailure) {
                    reportRecallSendBlocked(
                        ConversationRecallPolicy.classifyError(excludeValidation.exceptionOrNull()!!),
                    )
                    return@launch
                }
            }
            val verifiedRefs = ArrayList<QuoteRef>(attachedQuotes.size)
            if (attachedQuotes.isNotEmpty()) {
                val quoteGate = ConversationRecallPolicy.evaluateQuoteGate(
                    capabilities = liveCaps,
                    isConnected = true,
                    authExpired = false,
                    scope = host.scope,
                    forWrite = true,
                )
                quoteGate.blockReason?.let { reason ->
                    reportRecallSendBlocked(reason)
                    return@launch
                }
                if (attachedQuotes.size > ConversationRecallContract.MAX_QUOTE_REFS) {
                    reportRecallSendBlocked(ConversationRecallBlockReason.RecallBudgetExceeded)
                    return@launch
                }
                for (draft in attachedQuotes) {
                    if (draft.hostId != startHostId) {
                        handleRecallHostContextChanged(sessionId)
                        return@launch
                    }
                    val sourceResult = repo.fetchItemSource(draft.ref.sessionId, draft.ref.itemId)
                    if (epoch != recallEpoch ||
                        verifySeq != recallVerifySeq ||
                        visibleSessionId != sessionId ||
                        mutableState.value.sessionId != sessionId
                    ) {
                        return@launch
                    }
                    if (currentHostSessionKey(sessionId) != startHostSessionKey) {
                        handleRecallHostContextChanged(sessionId)
                        return@launch
                    }
                    val source = sourceResult.getOrElse { error ->
                        if (error is CancellationException) throw error
                        val reason = ConversationRecallPolicy.classifyError(error)
                        if (reason == ConversationRecallBlockReason.Unauthorized) {
                            sessionExpiry?.expire(host)
                        }
                        reportRecallSendBlocked(reason)
                        return@launch
                    }
                    if (!source.matchesRevision(draft.ref)) {
                        reportRecallSendBlocked(ConversationRecallBlockReason.RevisionChanged)
                        return@launch
                    }
                    if (source.isSharedRoom || (startProjectId != null && source.projectId != startProjectId)) {
                        reportRecallSendBlocked(ConversationRecallBlockReason.CrossScopeRecallForbidden)
                        return@launch
                    }
                    verifiedRefs.add(source.quoteRef)
                }
            }
            val latest = mutableState.value
            if (epoch != recallEpoch ||
                verifySeq != recallVerifySeq ||
                visibleSessionId != sessionId ||
                latest.sessionId != sessionId
            ) {
                return@launch
            }
            if (currentHostSessionKey(sessionId) != startHostSessionKey) {
                handleRecallHostContextChanged(sessionId)
                return@launch
            }
            val finalQuotes = ConversationRecallPolicy.intersectVerifiedQuotesWithConsent(
                verified = verifiedRefs,
                currentAttached = latest.recall.attachedQuotes,
            )
            val latestIsFirstTurn = latest.messages.isEmpty() && latest.session?.isArchived != true
            val latestRetryExcludedIds = pendingExcludedSendIds(
                sessionId = sessionId,
                text = latest.inputText,
                attachments = latest.attachments,
                attachedQuotes = latest.recall.attachedQuotes,
                excludedMemoryIds = latest.recall.excludedMemoryIds,
                isArchived = latest.session?.isArchived == true,
            )
            val finalExcludes = if (latestIsFirstTurn || latestRetryExcludedIds != null) {
                runCatching {
                    if (latestRetryExcludedIds != null) {
                        ConversationRecallPolicy.validateExcludeMemoryIds(latestRetryExcludedIds)
                    } else {
                        ConversationRecallPolicy.validatedSendableExcludeMemoryIds(
                            excluded = latest.recall.excludedMemoryIds,
                            plannedIds = latest.recall.nextSessionPlan?.memoryIds.orEmpty(),
                        )
                    }
                }.getOrElse { error ->
                    reportRecallSendBlocked(ConversationRecallPolicy.classifyError(error))
                    return@launch
                }
            } else {
                emptyList()
            }
            mutableState.value = latest.copy(
                recall = latest.recall.copy(
                    isVerifyingForSend = false,
                    sendBlockReason = null,
                ),
            )
            val latestText = latest.inputText.trim()
            if (latestText.isEmpty() && latest.attachments.isEmpty()) {
                return@launch
            }
            val clientMessageId = resolveRecallClientMessageId(
                sessionId = sessionId,
                text = latestText,
                attachmentIds = latest.attachments.mapTo(HashSet()) { it.id },
                quoteRefs = finalQuotes,
                excludeMemoryIds = finalExcludes,
            )
            send(
                sentText = latestText,
                sentAttachments = latest.attachments,
                quoteRefs = finalQuotes,
                excludeMemoryIds = finalExcludes,
                clientMessageId = clientMessageId,
            )
        }
    }

    private fun resolveRecallClientMessageId(
        sessionId: String,
        text: String,
        attachmentIds: Set<String>,
        quoteRefs: List<QuoteRef> = emptyList(),
        excludeMemoryIds: List<String> = emptyList(),
    ): String {
        val fingerprint = PendingRecallSendFingerprint(
            sessionId = sessionId,
            text = text,
            attachmentIds = attachmentIds,
            quoteRefs = quoteRefs,
            excludeMemoryIds = excludeMemoryIds,
        )
        pendingRecallSends[sessionId]?.takeIf { it.fingerprint == fingerprint }?.let { return it.clientMessageId }
        val created = "and-recall-${UUID.randomUUID()}"
        pendingRecallSends[sessionId] = PendingRecallSend(fingerprint, created)
        return created
    }

    private fun pendingExcludedSendIds(
        sessionId: String,
        text: String,
        attachments: List<ChatAttachmentDraft>,
        attachedQuotes: List<AttachedQuoteDraft>,
        excludedMemoryIds: Set<String>,
        isArchived: Boolean,
    ): List<String>? {
        if (isArchived || excludedMemoryIds.isEmpty()) return null
        val pending = pendingRecallSends[sessionId] ?: return null
        val fp = pending.fingerprint
        if (fp.excludeMemoryIds.isEmpty()) return null
        val canonicalQuotes = ConversationRecallPolicy.canonicalizeQuoteRefs(attachedQuotes.map { it.ref })
        val matches = fp.text == text.trim() &&
            fp.attachmentIds == attachments.mapTo(HashSet()) { it.id } &&
            fp.quoteRefs == canonicalQuotes &&
            fp.excludeMemoryIds == excludedMemoryIds.sorted()
        return fp.excludeMemoryIds.takeIf { matches }
    }

    private fun forgetClientMessageId(clientMessageId: String) {
        pendingRecallSends.values.removeAll { it.clientMessageId == clientMessageId }
        choiceClientMessageIds.values.remove(clientMessageId)
    }

    private fun reportRecallSendBlocked(reason: ConversationRecallBlockReason) {
        val current = mutableState.value
        mutableState.value = current.copy(
            recall = current.recall.copy(
                isVerifyingForSend = false,
                sendBlockReason = reason,
            ),
        )
    }

    private fun handleRecallHostContextChanged(sessionId: String) {
        val current = mutableState.value
        if (current.sessionId != sessionId) return
        pendingRecallSends.remove(sessionId)
        draftsBySessionId[sessionId]?.let { saved ->
            val cleared = saved.withoutRecall()
            if (cleared.hasContent) {
                draftsBySessionId[sessionId] = cleared
            } else {
                draftsBySessionId.remove(sessionId)
            }
        }
        mutableState.value = current.copy(
            recall = ProjectSessionRecallUiState(
                sendBlockReason = ConversationRecallBlockReason.HostContextChanged,
            ),
        )
    }

    fun openRecallSearchSheet() {
        val current = mutableState.value
        if (current.sessionId.isBlank()) return
        mutableState.value = current.copy(
            recall = current.recall.copy(
                isSearchSheetOpen = true,
                searchError = null,
                sourceError = null,
                approveError = null,
                approveNotice = null,
            ),
        )
        loadRecallCapabilitiesInternal(current.sessionId)
    }

    fun dismissRecallSearchSheet() {
        val current = mutableState.value
        recallSearchJob?.cancel()
        recallSearchJob = null
        recallSourceJob?.cancel()
        recallSourceJob = null
        recallApproveJob?.cancel()
        recallApproveJob = null
        mutableState.value = current.copy(
            recall = current.recall.copy(
                isSearchSheetOpen = false,
                isSearching = false,
                isLoadingSource = false,
                isApproveDialogOpen = false,
                isApprovingMemory = false,
                inspectedHit = null,
                inspectedSource = null,
                sourceError = null,
                approveError = null,
            ),
        )
    }

    fun editRecallSearchQuery(query: String) {
        val current = mutableState.value
        mutableState.value = current.copy(
            recall = current.recall.copy(
                searchQuery = query,
                searchError = null,
            ),
        )
    }

    fun selectRecallSearchRole(role: String?) {
        val clean = role?.trim()?.takeIf { it in ConversationRecallContract.ALLOWED_SEARCH_ROLES }
        val current = mutableState.value
        mutableState.value = current.copy(
            recall = current.recall.copy(
                searchRoleFilter = clean,
                searchError = null,
            ),
        )
    }

    fun toggleRecallIncludeArchived(includeArchived: Boolean) {
        val current = mutableState.value
        mutableState.value = current.copy(
            recall = current.recall.copy(
                includeArchived = includeArchived,
                searchError = null,
            ),
        )
    }

    fun submitRecallSearch() {
        executeRecallSearch(appendCursor = null)
    }

    fun loadMoreRecallSearch() {
        val cursor = mutableState.value.recall.searchNextCursor ?: return
        executeRecallSearch(appendCursor = cursor)
    }

    private fun executeRecallSearch(appendCursor: String?) {
        val current = mutableState.value
        val sessionId = current.sessionId
        val query = current.recall.searchQuery.trim()
        if (sessionId.isBlank() || query.isEmpty()) return
        val host = hostRepository?.activeProfile?.value
        if (host != null && sessionExpiry?.isExpired(host) == true) {
            mutableState.value = current.copy(
                recall = current.recall.copy(searchError = ConversationRecallBlockReason.Unauthorized),
            )
            return
        }
        if (host == null || current.isConnectionLost) {
            mutableState.value = current.copy(
                recall = current.recall.copy(searchError = ConversationRecallBlockReason.Offline),
            )
            return
        }
        val repo = recallRepository
        if (repo == null) {
            mutableState.value = current.copy(
                recall = current.recall.copy(searchError = ConversationRecallBlockReason.OldServer),
            )
            return
        }
        val startHostKey = currentHostSessionKey(sessionId)
        val epoch = recallEpoch
        val projectId = current.session?.projectId?.trim()?.takeIf { it.isNotEmpty() }
        val role = current.recall.searchRoleFilter
        val includeArchived = current.recall.includeArchived
        recallSearchJob?.cancel()
        mutableState.value = current.copy(
            recall = current.recall.copy(
                isSearching = true,
                searchError = null,
                inspectedHit = if (appendCursor == null) null else current.recall.inspectedHit,
                inspectedSource = if (appendCursor == null) null else current.recall.inspectedSource,
                sourceError = if (appendCursor == null) null else current.recall.sourceError,
            ),
        )
        recallSearchJob = viewModelScope.launch {
            val existingCaps = mutableState.value.recall.capabilities
            val resolvedCaps = existingCaps ?: repo.loadCapabilities().getOrElse { error ->
                if (error is CancellationException) throw error
                if (epoch != recallEpoch || mutableState.value.sessionId != sessionId) return@launch
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry?.expire(host)
                }
                mutableState.value = mutableState.value.copy(
                    recall = mutableState.value.recall.copy(
                        isSearching = false,
                        capabilitiesError = reason,
                        searchError = reason,
                    ),
                )
                return@launch
            }
            if (epoch != recallEpoch || mutableState.value.sessionId != sessionId) return@launch
            if (currentHostSessionKey(sessionId) != startHostKey) {
                handleRecallHostContextChanged(sessionId)
                return@launch
            }
            val gate = ConversationRecallPolicy.evaluateQuoteGate(
                capabilities = resolvedCaps,
                isConnected = true,
                authExpired = false,
                scope = host.scope,
                forWrite = false,
            )
            gate.blockReason?.let { reason ->
                mutableState.value = mutableState.value.copy(
                    recall = mutableState.value.recall.copy(
                        capabilities = resolvedCaps,
                        isSearching = false,
                        searchError = reason,
                    ),
                )
                return@launch
            }
            val result = repo.searchOwnerTranscripts(
                query = query,
                projectId = projectId,
                sessionId = null,
                role = role,
                includeArchived = includeArchived,
                limit = ConversationRecallContract.DEFAULT_SEARCH_LIMIT,
                cursor = appendCursor,
            )
            if (epoch != recallEpoch || mutableState.value.sessionId != sessionId) return@launch
            if (currentHostSessionKey(sessionId) != startHostKey) {
                handleRecallHostContextChanged(sessionId)
                return@launch
            }
            result.onSuccess { response ->
                val latest = mutableState.value
                val mergedHits = if (appendCursor == null) {
                    response.hits
                } else {
                    (latest.recall.searchHits + response.hits).distinctBy { it.id }
                }
                mutableState.value = latest.copy(
                    recall = latest.recall.copy(
                        capabilities = resolvedCaps,
                        isSearching = false,
                        hasSearchedOnce = true,
                        searchHits = mergedHits.toImmutableList(),
                        searchNextCursor = response.nextCursor,
                        searchError = null,
                    ),
                )
            }.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry?.expire(host)
                }
                mutableState.value = mutableState.value.copy(
                    recall = mutableState.value.recall.copy(
                        capabilities = resolvedCaps,
                        isSearching = false,
                        searchError = reason,
                    ),
                )
            }
        }
    }

    fun inspectRecallSearchHit(hit: OwnerTranscriptSearchHit) {
        val current = mutableState.value
        val sessionId = current.sessionId
        val host = hostRepository?.activeProfile?.value
        val repo = recallRepository ?: return
        if (sessionId.isBlank() || host == null) return
        val startHostKey = currentHostSessionKey(sessionId)
        val epoch = recallEpoch
        recallSourceJob?.cancel()
        mutableState.value = current.copy(
            recall = current.recall.copy(
                inspectedHit = hit,
                inspectedSource = null,
                isLoadingSource = true,
                sourceError = null,
                approveError = null,
                approveNotice = null,
            ),
        )
        recallSourceJob = viewModelScope.launch {
            val result = repo.fetchItemSource(hit.sessionId, hit.itemId)
            if (epoch != recallEpoch || mutableState.value.sessionId != sessionId) return@launch
            if (currentHostSessionKey(sessionId) != startHostKey) {
                handleRecallHostContextChanged(sessionId)
                return@launch
            }
            result.onSuccess { source ->
                val latest = mutableState.value
                mutableState.value = latest.copy(
                    recall = latest.recall.copy(
                        inspectedHit = hit,
                        inspectedSource = source,
                        isLoadingSource = false,
                        sourceError = null,
                    ),
                )
            }.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry?.expire(host)
                }
                mutableState.value = mutableState.value.copy(
                    recall = mutableState.value.recall.copy(
                        inspectedHit = hit,
                        inspectedSource = null,
                        isLoadingSource = false,
                        sourceError = reason,
                    ),
                )
            }
        }
    }

    fun closeRecallSourceDetail() {
        recallSourceJob?.cancel()
        recallSourceJob = null
        val current = mutableState.value
        mutableState.value = current.copy(
            recall = current.recall.copy(
                inspectedHit = null,
                inspectedSource = null,
                isLoadingSource = false,
                sourceError = null,
                isApproveDialogOpen = false,
                approveError = null,
            ),
        )
    }

    fun attachQuoteFromSource(source: OwnerItemSource) {
        val current = mutableState.value
        val host = hostRepository?.activeProfile?.value
        if (host == null || current.isConnectionLost) {
            mutableState.value = current.copy(
                recall = current.recall.copy(sourceError = ConversationRecallBlockReason.Offline),
            )
            return
        }
        if (sessionExpiry?.isExpired(host) == true) {
            mutableState.value = current.copy(
                recall = current.recall.copy(sourceError = ConversationRecallBlockReason.Unauthorized),
            )
            return
        }
        if (!MobileScope.isMobileOwner(host.scope)) {
            mutableState.value = current.copy(
                recall = current.recall.copy(sourceError = ConversationRecallBlockReason.Readonly),
            )
            return
        }
        val targetProjectId = current.session?.projectId?.trim()?.takeIf { it.isNotEmpty() }
        if (source.isSharedRoom || (targetProjectId != null && source.projectId != targetProjectId)) {
            mutableState.value = current.copy(
                recall = current.recall.copy(sourceError = ConversationRecallBlockReason.CrossScopeRecallForbidden),
            )
            return
        }
        val existing = current.recall.attachedQuotes
        val draft = AttachedQuoteDraft.fromSource(source = source, hostId = host.id)
        val withoutDup = existing.filterNot { it.id == draft.id }
        if (withoutDup.size >= ConversationRecallContract.MAX_QUOTE_REFS) {
            mutableState.value = current.copy(
                recall = current.recall.copy(sourceError = ConversationRecallBlockReason.RecallBudgetExceeded),
            )
            return
        }
        mutableState.value = current.copy(
            recall = current.recall.copy(
                attachedQuotes = (withoutDup + draft).toImmutableList(),
                isSearchSheetOpen = false,
                inspectedHit = null,
                inspectedSource = null,
                sourceError = null,
                sendBlockReason = null,
            ),
        )
    }

    fun removeAttachedQuote(sessionId: String, itemId: String) {
        val current = mutableState.value
        if (current.isSending) return
        val targetKey = "$sessionId::$itemId"
        val updated = current.recall.attachedQuotes.filterNot { it.id == targetKey }
        if (updated.size == current.recall.attachedQuotes.size) return
        mutableState.value = current.copy(
            recall = current.recall.copy(
                attachedQuotes = updated.toImmutableList(),
                sendBlockReason = null,
            ),
        )
    }

    fun openRecallApproveDialog() {
        val current = mutableState.value
        val source = current.recall.inspectedSource ?: return
        val host = hostRepository?.activeProfile?.value
        if (host == null || current.isConnectionLost) {
            mutableState.value = current.copy(
                recall = current.recall.copy(approveError = ConversationRecallBlockReason.Offline),
            )
            return
        }
        if (sessionExpiry?.isExpired(host) == true) {
            mutableState.value = current.copy(
                recall = current.recall.copy(approveError = ConversationRecallBlockReason.Unauthorized),
            )
            return
        }
        val gate = ConversationRecallPolicy.evaluateApprovedRecallGate(
            capabilities = current.recall.capabilities,
            isConnected = true,
            authExpired = false,
            scope = host.scope,
        )
        gate.blockReason?.let { reason ->
            mutableState.value = current.copy(
                recall = current.recall.copy(approveError = reason),
            )
            return
        }
        if (source.isSharedRoom) {
            mutableState.value = current.copy(
                recall = current.recall.copy(approveError = ConversationRecallBlockReason.CrossScopeRecallForbidden),
            )
            return
        }
        mutableState.value = current.copy(
            recall = current.recall.copy(
                isApproveDialogOpen = true,
                approvePinned = false,
                approveError = null,
                approveNotice = null,
            ),
        )
    }

    fun dismissRecallApproveDialog() {
        val current = mutableState.value
        if (current.recall.isApprovingMemory) return
        mutableState.value = current.copy(
            recall = current.recall.copy(isApproveDialogOpen = false),
        )
    }

    fun toggleRecallApprovePinned(pinned: Boolean) {
        val current = mutableState.value
        mutableState.value = current.copy(
            recall = current.recall.copy(approvePinned = pinned),
        )
    }

    fun confirmApproveMemory() {
        val current = mutableState.value
        val sessionId = current.sessionId
        val source = current.recall.inspectedSource ?: return
        if (current.recall.isApprovingMemory) return
        val host = hostRepository?.activeProfile?.value
        val repo = recallRepository
        if (host == null || repo == null || current.isConnectionLost) {
            mutableState.value = current.copy(
                recall = current.recall.copy(
                    isApproveDialogOpen = false,
                    approveError = ConversationRecallBlockReason.Offline,
                ),
            )
            return
        }
        if (!MobileScope.isMobileOwner(host.scope)) {
            mutableState.value = current.copy(
                recall = current.recall.copy(
                    isApproveDialogOpen = false,
                    approveError = ConversationRecallBlockReason.Readonly,
                ),
            )
            return
        }
        val startHostKey = currentHostSessionKey(sessionId)
        val epoch = recallEpoch
        val pinned = current.recall.approvePinned
        mutableState.value = current.copy(
            recall = current.recall.copy(
                isApprovingMemory = true,
                approveError = null,
                approveNotice = null,
            ),
        )
        recallApproveJob?.cancel()
        recallApproveJob = viewModelScope.launch {
            val result = repo.approveMemory(
                ApproveRecallMemoryInput.fromSource(source = source, pinned = pinned),
            )
            if (epoch != recallEpoch || mutableState.value.sessionId != sessionId) return@launch
            if (currentHostSessionKey(sessionId) != startHostKey) {
                handleRecallHostContextChanged(sessionId)
                return@launch
            }
            result.onSuccess { outcome ->
                val latest = mutableState.value
                val notice = if (outcome.duplicate) {
                    "이미 승인된 기억입니다. 새 대화 첫 요청에 한 번 적용됩니다."
                } else {
                    "다음 새 대화에서도 사용할 기억으로 승인했습니다."
                }
                mutableState.value = latest.copy(
                    recall = latest.recall.copy(
                        isApprovingMemory = false,
                        isApproveDialogOpen = false,
                        approveError = null,
                        approveNotice = notice,
                    ),
                )
                val projectId = latest.session?.projectId?.trim().orEmpty()
                if (latest.messages.isEmpty() && latest.session?.isArchived != true && projectId.isNotEmpty()) {
                    loadNextSessionMemoriesInternal(sessionId, projectId)
                }
            }.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry?.expire(host)
                }
                mutableState.value = mutableState.value.copy(
                    recall = mutableState.value.recall.copy(
                        isApprovingMemory = false,
                        isApproveDialogOpen = false,
                        approveError = reason,
                    ),
                )
            }
        }
    }

    fun toggleExcludeMemoryForSend(memoryId: String) {
        val current = mutableState.value
        if (current.isSending || current.recall.isVerifyingForSend) return
        val trimmed = memoryId.trim()
        if (trimmed.isEmpty()) return
        val existing = current.recall.excludedMemoryIds
        val next = if (trimmed in existing) {
            (existing - trimmed).toImmutableSet()
        } else {
            (existing + trimmed).toImmutableSet()
        }
        mutableState.value = current.copy(
            recall = current.recall.copy(
                excludedMemoryIds = next,
                sendBlockReason = null,
            ),
        )
    }

    fun requestRevokeNextSessionMemory(memory: RecallMemory) {
        val current = mutableState.value
        if (current.sessionId.isBlank() || current.recall.revokingMemoryId != null || current.isSending) return
        mutableState.value = current.copy(
            recall = current.recall.copy(
                pendingRevokeMemory = memory,
                memoryNotice = null,
            ),
        )
    }

    fun dismissRevokeNextSessionMemoryDialog() {
        val current = mutableState.value
        if (current.recall.revokingMemoryId != null) return
        mutableState.value = current.copy(
            recall = current.recall.copy(pendingRevokeMemory = null),
        )
    }

    fun confirmRevokeNextSessionMemory() {
        val current = mutableState.value
        val target = current.recall.pendingRevokeMemory ?: return
        revokeNextSessionMemory(target.memoryId)
    }

    fun revokeNextSessionMemory(memoryId: String) {
        val current = mutableState.value
        val sessionId = current.sessionId
        val host = hostRepository?.activeProfile?.value
        val repo = recallRepository
        if (sessionId.isBlank() || current.recall.revokingMemoryId != null) return
        if (host == null || repo == null || current.isConnectionLost) {
            mutableState.value = current.copy(
                recall = current.recall.copy(
                    pendingRevokeMemory = null,
                    memoriesError = ConversationRecallBlockReason.Offline,
                ),
            )
            return
        }
        if (!MobileScope.isMobileOwner(host.scope)) {
            mutableState.value = current.copy(
                recall = current.recall.copy(
                    pendingRevokeMemory = null,
                    memoriesError = ConversationRecallBlockReason.Readonly,
                ),
            )
            return
        }
        val startHostKey = currentHostSessionKey(sessionId)
        val epoch = recallEpoch
        mutableState.value = current.copy(
            recall = current.recall.copy(
                revokingMemoryId = memoryId,
                memoryNotice = null,
            ),
        )
        recallRevokeJob?.cancel()
        recallRevokeJob = viewModelScope.launch {
            val result = repo.revokeMemory(memoryId)
            if (epoch != recallEpoch || mutableState.value.sessionId != sessionId) return@launch
            if (currentHostSessionKey(sessionId) != startHostKey) {
                handleRecallHostContextChanged(sessionId)
                return@launch
            }
            result.onSuccess { outcome ->
                val latest = mutableState.value
                val notice = if (outcome.alreadyRevoked) {
                    "이미 철회된 기억입니다."
                } else {
                    "기억을 영구 철회했습니다. 이후 새 대화에 포함되지 않습니다."
                }
                mutableState.value = latest.copy(
                    recall = latest.recall.copy(
                        pendingRevokeMemory = null,
                        revokingMemoryId = null,
                        excludedMemoryIds = (latest.recall.excludedMemoryIds - memoryId).toImmutableSet(),
                        memoryNotice = notice,
                    ),
                )
                val projectId = latest.session?.projectId?.trim().orEmpty()
                if (projectId.isNotEmpty()) {
                    loadNextSessionMemoriesInternal(sessionId, projectId)
                }
            }.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry?.expire(host)
                }
                mutableState.value = mutableState.value.copy(
                    recall = mutableState.value.recall.copy(
                        pendingRevokeMemory = null,
                        revokingMemoryId = null,
                        memoriesError = reason,
                    ),
                )
            }
        }
    }

    fun refreshNextSessionMemories() {
        val current = mutableState.value
        val sid = current.sessionId
        val projectId = current.session?.projectId?.trim().orEmpty()
        if (sid.isBlank() || projectId.isEmpty() || current.messages.isNotEmpty() || current.session?.isArchived == true) {
            return
        }
        loadNextSessionMemoriesInternal(sid, projectId)
    }

    fun dismissRecallSendBlock() {
        val current = mutableState.value
        mutableState.value = current.copy(
            recall = current.recall.copy(sendBlockReason = null),
        )
    }

    fun dismissRecallNotice() {
        val current = mutableState.value
        mutableState.value = current.copy(
            recall = current.recall.copy(
                approveNotice = null,
                approveError = null,
                memoryNotice = null,
            ),
        )
    }

    private fun loadRecallCapabilitiesInternal(sessionId: String) {
        val repo = recallRepository ?: return
        val host = hostRepository?.activeProfile?.value ?: return
        val startHostKey = currentHostSessionKey(sessionId)
        val epoch = recallEpoch
        recallCapabilitiesJob?.cancel()
        mutableState.value = mutableState.value.copy(
            recall = mutableState.value.recall.copy(
                isLoadingCapabilities = true,
                capabilitiesError = null,
            ),
        )
        recallCapabilitiesJob = viewModelScope.launch {
            val result = repo.loadCapabilities()
            if (epoch != recallEpoch || mutableState.value.sessionId != sessionId) return@launch
            if (currentHostSessionKey(sessionId) != startHostKey) {
                handleRecallHostContextChanged(sessionId)
                return@launch
            }
            result.onSuccess { caps ->
                mutableState.value = mutableState.value.copy(
                    recall = mutableState.value.recall.copy(
                        capabilities = caps,
                        capabilitiesError = null,
                        isLoadingCapabilities = false,
                    ),
                )
            }.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry?.expire(host)
                }
                mutableState.value = mutableState.value.copy(
                    recall = mutableState.value.recall.copy(
                        capabilitiesError = reason,
                        isLoadingCapabilities = false,
                    ),
                )
            }
        }
    }

    private fun loadNextSessionMemoriesInternal(sessionId: String, projectId: String) {
        val repo = recallRepository ?: return
        val host = hostRepository?.activeProfile?.value ?: return
        val cleanProjectId = projectId.trim()
        if (cleanProjectId.isEmpty()) return
        if (!MobileScope.isMobileOwner(host.scope)) {
            mutableState.value = mutableState.value.copy(
                recall = mutableState.value.recall.copy(
                    nextSessionMemories = persistentListOf(),
                    nextSessionPlan = null,
                    excludedMemoryIds = persistentSetOf(),
                    isLoadingMemories = false,
                    isLoadedMemoriesOnce = true,
                    loadedMemoriesProjectId = cleanProjectId,
                    memoriesError = null,
                ),
            )
            return
        }
        val startHostKey = currentHostSessionKey(sessionId)
        val epoch = recallEpoch
        recallMemoriesJob?.cancel()
        mutableState.value = mutableState.value.copy(
            recall = mutableState.value.recall.copy(
                isLoadingMemories = true,
                loadedMemoriesProjectId = cleanProjectId,
                memoriesError = null,
            ),
        )
        recallMemoriesJob = viewModelScope.launch {
            val capsResult = repo.loadCapabilities()
            if (epoch != recallEpoch ||
                visibleSessionId != sessionId ||
                mutableState.value.sessionId != sessionId
            ) {
                return@launch
            }
            if (currentHostSessionKey(sessionId) != startHostKey) {
                handleRecallHostContextChanged(sessionId)
                return@launch
            }
            val caps = capsResult.getOrElse { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry?.expire(host)
                }
                mutableState.value = mutableState.value.copy(
                    recall = mutableState.value.recall.copy(
                        isLoadingMemories = false,
                        isLoadedMemoriesOnce = true,
                        capabilitiesError = reason,
                    ),
                )
                return@launch
            }
            val gate = ConversationRecallPolicy.evaluateApprovedRecallGate(
                capabilities = caps,
                isConnected = true,
                authExpired = sessionExpiry?.isExpired(host) == true,
                scope = host.scope,
            )
            if (!gate.isAllowed) {
                mutableState.value = mutableState.value.copy(
                    recall = mutableState.value.recall.copy(
                        capabilities = caps,
                        nextSessionMemories = persistentListOf(),
                        nextSessionPlan = null,
                        excludedMemoryIds = persistentSetOf(),
                        isLoadingMemories = false,
                        isLoadedMemoriesOnce = true,
                        loadedMemoriesProjectId = cleanProjectId,
                        memoriesError = null,
                    ),
                )
                return@launch
            }
            val listResult = repo.listMemories(projectId = cleanProjectId, excludeMemoryIds = emptyList())
            if (epoch != recallEpoch ||
                visibleSessionId != sessionId ||
                mutableState.value.sessionId != sessionId
            ) {
                return@launch
            }
            if (currentHostSessionKey(sessionId) != startHostKey) {
                handleRecallHostContextChanged(sessionId)
                return@launch
            }
            val latest = mutableState.value
            if (latest.messages.isNotEmpty() || latest.session?.isArchived == true) {
                return@launch
            }
            listResult.onSuccess { response ->
                val validPlannedIds = response.nextSession?.memoryIds?.toSet().orEmpty()
                val keptExcludes = latest.recall.excludedMemoryIds.filter { it in validPlannedIds }.toImmutableSet()
                mutableState.value = latest.copy(
                    recall = latest.recall.copy(
                        capabilities = caps,
                        nextSessionMemories = response.items.toImmutableList(),
                        nextSessionPlan = response.nextSession,
                        excludedMemoryIds = keptExcludes,
                        isLoadingMemories = false,
                        isLoadedMemoriesOnce = true,
                        loadedMemoriesProjectId = cleanProjectId,
                        memoriesError = null,
                    ),
                )
            }.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry?.expire(host)
                }
                mutableState.value = latest.copy(
                    recall = latest.recall.copy(
                        capabilities = caps,
                        nextSessionMemories = persistentListOf(),
                        nextSessionPlan = null,
                        isLoadingMemories = false,
                        isLoadedMemoriesOnce = true,
                        loadedMemoriesProjectId = cleanProjectId,
                        memoriesError = reason,
                    ),
                )
            }
        }
    }

    suspend fun fetchSessionForOutcomeCheck(
        sessionId: String,
        focusItemId: String? = null,
        predicate: (ProjectSessionDetail) -> Boolean,
    ): Result<ProjectSessionDetail> {
        val cleanSession = sessionId.trim()
        val connGen = connectionGeneration
        val originatingHost = hostRepository?.activeProfile?.value
        val first = repository.loadSession(cleanSession)
        val firstDetail = first.getOrNull()
        if (firstDetail == null) {
            val err = first.exceptionOrNull()
            if (err is UnauthorizedSessionException &&
                connectionGeneration == connGen &&
                hostRepository?.activeProfile?.value == originatingHost
            ) {
                originatingHost?.let { sessionExpiry?.expire(it) }
            }
            return first
        }
        if (predicate(firstDetail) || focusItemId.isNullOrBlank()) {
            markOutcomeCheckConnected(connGen, originatingHost, cleanSession)
            return first
        }
        val targeted = repository.loadSessionAround(cleanSession, focusItemId)
        val targetedDetail = targeted.getOrNull()
        if (targetedDetail == null) {
            val err = targeted.exceptionOrNull()
            if (err is UnauthorizedSessionException &&
                connectionGeneration == connGen &&
                hostRepository?.activeProfile?.value == originatingHost
            ) {
                originatingHost?.let { sessionExpiry?.expire(it) }
            }
            return targeted
        }
        markOutcomeCheckConnected(connGen, originatingHost, cleanSession)
        return if (predicate(targetedDetail)) targeted else first
    }

    private fun markOutcomeCheckConnected(
        connGen: Long,
        originatingHost: com.agentflow.mobile.core.model.HostProfile?,
        sessionId: String,
    ) {
        if (connectionGeneration != connGen ||
            hostRepository?.activeProfile?.value != originatingHost ||
            mutableState.value.sessionId != sessionId
        ) {
            return
        }
        val latest = mutableState.value
        if (latest.isConnectionLost) {
            mutableState.value = latest.copy(isConnectionLost = false)
        }
    }

    private fun formatUserFacingFailure(error: Throwable?, fallback: String): String {
        val raw = error?.message?.takeIf { it.isNotBlank() }
        if (error is IOException) {
            val formatted = raw?.let(::formatUserFacingNetworkError)
            return if (formatted != null && formatted != raw && formatted.isNotBlank()) {
                formatted
            } else if (raw != null && HomeBriefingHelpers.isConnectivityError(raw)) {
                HomeBriefingHelpers.formatUserFacingError(raw)
            } else {
                formatUserFacingNetworkError("")
            }
        }
        return raw?.let { HomeBriefingHelpers.formatUserFacingError(formatUserFacingNetworkError(it)) } ?: fallback
    }

    fun checkExpressQuestionOutcome(
        messageId: String,
        source: NaraQuestionSource? = null,
        onSettled: (() -> Unit)? = null,
    ) {
        val current = mutableState.value
        val sid = current.sessionId
        if (sid.isBlank()) return
        if (current.choiceOutcomeStates[messageId]?.state == NaraQuestionCheckFirstState.CHECKING) return
        val scopeGen = choiceOutcomeScopeGeneration
        val originatingHost = hostRepository?.activeProfile?.value
        val expectedText = unconfirmedExpressReplies[messageId]
            ?.takeIf { it.first == sid }
            ?.second
        if (source == null && expectedText.isNullOrBlank()) {
            mutableState.value = current.copy(
                choiceOutcomeStates = (current.choiceOutcomeStates + (
                    messageId to NaraQuestionOutcomeState(
                        state = NaraQuestionCheckFirstState.ERROR,
                        message = NaraQuestionDockCopy.CHECK_FAILED_NOTICE,
                    )
                    )).toImmutableMap(),
            )
            return
        }
        mutableState.value = current.copy(
            choiceOutcomeStates = (current.choiceOutcomeStates + (
                messageId to NaraQuestionOutcomeState(
                    state = NaraQuestionCheckFirstState.CHECKING,
                    message = null,
                )
                )).toImmutableMap(),
        )
        viewModelScope.launch {
            val firstResult = repository.loadSession(sid)
            val firstDetail = firstResult.getOrNull()
            if (firstDetail == null) {
                val err = firstResult.exceptionOrNull()
                if (err is CancellationException) throw err
                if (choiceOutcomeScopeGeneration != scopeGen ||
                    mutableState.value.sessionId != sid ||
                    hostRepository?.activeProfile?.value != originatingHost
                ) {
                    return@launch
                }
                if (err is UnauthorizedSessionException) {
                    originatingHost?.let { sessionExpiry?.expire(it) }
                }
                applyExpressOutcomeCheckError(scopeGen, sid, originatingHost, messageId, err)
                return@launch
            }
            val cancelledIds = mutableSetOf<String>()
            var evaluation = evaluateExpressReplyInMessages(firstDetail.messages, messageId, source, expectedText, cancelledIds)
            if (evaluation == ExpressReplyCheckStatus.MISSING) {
                val targetedResult = repository.loadSessionAround(sid, messageId)
                val targetedDetail = targetedResult.getOrNull()
                if (targetedDetail == null) {
                    val err = targetedResult.exceptionOrNull()
                    if (err is CancellationException) throw err
                    if (choiceOutcomeScopeGeneration != scopeGen ||
                        mutableState.value.sessionId != sid ||
                        hostRepository?.activeProfile?.value != originatingHost
                    ) {
                        return@launch
                    }
                    if (err is UnauthorizedSessionException) {
                        originatingHost?.let { sessionExpiry?.expire(it) }
                    }
                    applyExpressOutcomeCheckError(scopeGen, sid, originatingHost, messageId, err)
                    return@launch
                }
                evaluation = evaluateExpressReplyInMessages(targetedDetail.messages, messageId, source, expectedText, cancelledIds)
                if (evaluation == ExpressReplyCheckStatus.OPEN) {
                    evaluation = evaluateExpressReplies(firstDetail.messages, source, expectedText, cancelledIds)
                }
            }
            if (choiceOutcomeScopeGeneration != scopeGen ||
                mutableState.value.sessionId != sid ||
                hostRepository?.activeProfile?.value != originatingHost
            ) {
                return@launch
            }
            val latest = mutableState.value
            when (evaluation) {
                ExpressReplyCheckStatus.SETTLED -> {
                    seenCancelledChoices.remove(sid to messageId)
                    unconfirmedExpressReplies.remove(messageId)
                    choiceClientMessageIds.keys.removeAll { it.first == sid && it.second == messageId }
                    mutableState.value = latest.copy(
                        choiceOutcomeStates = (latest.choiceOutcomeStates - messageId).toImmutableMap(),
                        choiceOutcomeNotices = (latest.choiceOutcomeNotices - messageId).toImmutableMap(),
                        submittedChoiceMessageId = messageId,
                        errorMessage = null,
                        isConnectionLost = false,
                    )
                    onSettled?.invoke()
                    refresh()
                }
                ExpressReplyCheckStatus.OPEN -> {
                    if (cancelledIds.isNotEmpty() &&
                        seenCancelledChoices.getOrPut(sid to messageId) { mutableSetOf() }.addAll(cancelledIds)
                    ) {
                        unconfirmedExpressReplies.remove(messageId)
                        choiceClientMessageIds.keys.removeAll { it.first == sid && it.second == messageId }
                    }
                    mutableState.value = latest.copy(
                        choiceOutcomeStates = (latest.choiceOutcomeStates - messageId).toImmutableMap(),
                        choiceOutcomeNotices = (latest.choiceOutcomeNotices + (
                            messageId to NaraQuestionDockCopy.STILL_OPEN_NOTICE
                            )).toImmutableMap(),
                        errorMessage = null,
                        isConnectionLost = false,
                    )
                }
                ExpressReplyCheckStatus.MISSING -> {
                    mutableState.value = latest.copy(
                        choiceOutcomeStates = (latest.choiceOutcomeStates + (
                            messageId to NaraQuestionOutcomeState(
                                state = NaraQuestionCheckFirstState.ERROR,
                                message = NaraQuestionDockCopy.MISSING_OUTCOME_NOTICE,
                            )
                            )).toImmutableMap(),
                    )
                }
            }
        }
    }

    private fun applyExpressOutcomeCheckError(
        scopeGen: Long,
        sessionId: String,
        originatingHost: com.agentflow.mobile.core.model.HostProfile?,
        messageId: String,
        error: Throwable?,
    ) {
        if (choiceOutcomeScopeGeneration != scopeGen ||
            mutableState.value.sessionId != sessionId ||
            hostRepository?.activeProfile?.value != originatingHost
        ) {
            return
        }
        val latest = mutableState.value
        val msg = formatUserFacingFailure(error, NaraQuestionDockCopy.CHECK_FAILED_NOTICE)
        mutableState.value = latest.copy(
            choiceOutcomeStates = (latest.choiceOutcomeStates + (
                messageId to NaraQuestionOutcomeState(
                    state = NaraQuestionCheckFirstState.ERROR,
                    message = msg,
                )
                )).toImmutableMap(),
        )
    }

    private enum class ExpressReplyCheckStatus {
        SETTLED,
        OPEN,
        MISSING,
    }

    private fun matchesExpressUserMessage(
        message: ProjectSessionMessage,
        source: NaraQuestionSource?,
        expectedText: String?,
    ): Boolean {
        if (message.role != BotChatRole.USER) return false
        val candidates = listOfNotNull(message.rawUserText, message.content)
        val normalizedExpected = expectedText?.replace("\r\n", "\n")?.trim()?.takeIf { it.isNotEmpty() }
        return candidates.any { raw ->
            val normalized = raw.replace("\r\n", "\n").trim()
            (source != null && matchesA2UiExpressReply(source, normalized)) ||
                (normalizedExpected != null && normalized == normalizedExpected)
        }
    }

    private fun evaluateExpressReplyInMessages(
        messages: List<ProjectSessionMessage>,
        messageId: String,
        source: NaraQuestionSource?,
        expectedText: String?,
        cancelledIds: MutableSet<String>,
    ): ExpressReplyCheckStatus {
        val cardIndex = messages.indexOfFirst { it.messageId == messageId }
        if (cardIndex < 0) return ExpressReplyCheckStatus.MISSING
        return evaluateExpressReplies(messages.subList(cardIndex + 1, messages.size), source, expectedText, cancelledIds)
    }

    private fun evaluateExpressReplies(
        messages: List<ProjectSessionMessage>,
        source: NaraQuestionSource?,
        expectedText: String?,
        cancelledIds: MutableSet<String>,
    ): ExpressReplyCheckStatus {
        for (msg in messages) {
            if (!matchesExpressUserMessage(msg, source, expectedText)) continue
            if (msg.turnState != SessionMessageTurnState.CANCELLED) return ExpressReplyCheckStatus.SETTLED
            cancelledIds.add(msg.messageId)
        }
        return ExpressReplyCheckStatus.OPEN
    }

    private fun isUncertainSendError(error: Throwable): Boolean = when {
        error is UnauthorizedSessionException -> false
        error is ConversationRecallApiException ->
            error.statusCode == 0 || error.statusCode == 408 || error.statusCode >= 500
        error is SessionSendException ->
            error.httpStatus == 0 || error.httpStatus == 408 || error.httpStatus >= 500
        error is IOException || error is SerializationException || HomeBriefingHelpers.isConnectivityError(error.message) -> true
        else -> false
    }

    fun submitChoice(optionText: String) {
        val current = mutableState.value
        if (!current.canSubmitChoice || current.isContextHandoffInFlight) return
        val answer = optionText.trim()
        val questionId = (current.lastSentMessage ?: return).messageId
        if (questionId in current.choiceOutcomeStates) return
        send(
            sentText = answer,
            sentAttachments = persistentListOf(),
            preservesDraft = true,
            choiceMessageId = questionId,
            clientMessageId = choiceClientMessageIds.getOrPut(Triple(current.sessionId, questionId, answer)) {
                "and-choice-${UUID.randomUUID()}"
            },
        )
    }

    private fun send(
        sentText: String,
        sentAttachments: List<ChatAttachmentDraft>,
        preservesDraft: Boolean = false,
        choiceMessageId: String? = null,
        quoteRefs: List<QuoteRef> = emptyList(),
        excludeMemoryIds: List<String> = emptyList(),
        clientMessageId: String,
    ) {
        val current = mutableState.value
        val sentSessionId = current.sessionId
        val sentSelection = current.selectedModel
        if (sentSessionId.isBlank() || (sentText.isEmpty() && sentAttachments.isEmpty()) || current.isSending || current.isContextHandoffInFlight || current.isDeleted) return

        val sentAttachmentIds = sentAttachments.mapTo(mutableSetOf()) { it.id }
        val sendId = ++nextSendId
        activeSendId = sendId
        pendingSendsById[sendId] = PendingSend(
            sessionId = sentSessionId,
            submittedText = sentText,
            submittedAttachmentIds = sentAttachmentIds,
            preservesDraft = preservesDraft,
            submittedQuoteRefs = quoteRefs.toSet(),
            submittedExcludeMemoryIds = excludeMemoryIds.toSet(),
        )
        loadGeneration += 1L
        followupsRevision += 1L
        mutableState.value = current.copy(
            isSending = true,
            sendingAttachmentCount = sentAttachments.size,
            scrollToLatestSignal = current.scrollToLatestSignal + 1,
            errorMessage = null,
            choiceOutcomeNotices = if (choiceMessageId != null) {
                (current.choiceOutcomeNotices - choiceMessageId).toImmutableMap()
            } else {
                current.choiceOutcomeNotices
            },
            followups = null,
        )
        val originatingHost = hostRepository?.activeProfile?.value
        viewModelScope.launch {
            repository.deliverMessage(
                sessionId = sentSessionId,
                text = sentText,
                selection = current.selectedModel,
                attachments = sentAttachments,
                quoteRefs = quoteRefs,
                excludeMemoryIds = excludeMemoryIds,
                clientMessageId = clientMessageId,
            )
                .onSuccess { sent ->
                    forgetClientMessageId(clientMessageId)
                    if (choiceMessageId != null) {
                        unconfirmedExpressReplies.remove(choiceMessageId)
                    }
                    val pending = pendingSendsById.remove(sendId) ?: return@onSuccess
                    val next = sent.sessionId?.takeIf { it.isNotBlank() && it != pending.sessionId }
                    movedSessions.record(originatingHost, pending.sessionId, next, sendId)
                    val shown = movedSessions.target(hostRepository?.activeProfile?.value, pending.sessionId)
                    if (mutableState.value.sessionId == pending.sessionId) {
                        mutableState.value = mutableState.value.copy(continuedSessionId = shown)
                    }
                    val latest = mutableState.value
                    if (latest.sessionId == pending.sessionId && activeSendId == sendId) {
                        activeSendId = null
                        val shouldClearInput = !pending.preservesDraft && latest.inputText.trim() == pending.submittedText
                        val shouldClearModel = sentSelection != null && latest.selectedModel == sentSelection
                        if (shouldClearModel) {
                            selectedModelBaseProvider = null
                            selectedModelBaseModel = null
                            selectedModelBaseAccountId = null
                        }
                        failedModelHandoffRetry = null
                        val nextHandoffState = latest.modelHandoffState?.takeIf {
                            it.status != NaraModelHandoffStatus.FAILED
                        }
                        val nextSession = if (shouldClearModel && latest.session != null) {
                            val sentTier = when {
                                sentSelection.clearServiceTier -> null
                                sentSelection.serviceTier != null -> sentSelection.serviceTier
                                else -> latest.session.serviceTier
                            }
                            if (sentTier != latest.session.serviceTier) {
                                latest.session.copy(serviceTier = sentTier)
                            } else {
                                latest.session
                            }
                        } else {
                            latest.session
                        }
                        mutableState.value = latest.copy(
                            session = nextSession,
                            inputText = if (shouldClearInput) "" else latest.inputText,
                            attachments = latest.attachments.filterNot { it.id in pending.submittedAttachmentIds }.toImmutableList(),
                            selectedModel = if (shouldClearModel) null else latest.selectedModel,
                            modelHandoffState = nextHandoffState,
                            isSending = false,
                            sendingAttachmentCount = 0,
                            submittedChoiceMessageId = choiceMessageId ?: latest.submittedChoiceMessageId,
                            choiceOutcomeStates = if (choiceMessageId != null) {
                                (latest.choiceOutcomeStates - choiceMessageId).toImmutableMap()
                            } else {
                                latest.choiceOutcomeStates
                            },
                            choiceOutcomeNotices = if (choiceMessageId != null) {
                                (latest.choiceOutcomeNotices - choiceMessageId).toImmutableMap()
                            } else {
                                latest.choiceOutcomeNotices
                            },
                            turnStartedAtEpochMs = clockMs(),
                            scrollToLatestSignal = latest.scrollToLatestSignal + 1,
                            errorMessage = null,
                            isConnectionLost = false,
                            starter = if (pending.preservesDraft) {
                                latest.starter
                            } else {
                                latest.starter.copy(
                                    selectedIssueRef = null,
                                    detailIssue = null,
                                    draftNotice = null,
                                    sendBlockStatus = null,
                                    sendBlockNotice = null,
                                )
                            },
                            recall = if (pending.preservesDraft) {
                                latest.recall
                            } else {
                                latest.recall.copy(
                                    attachedQuotes = persistentListOf(),
                                    excludedMemoryIds = persistentSetOf(),
                                    sendBlockReason = null,
                                    isVerifyingForSend = false,
                                )
                            },
                        )
                        saveCurrentSessionDraft()
                        if (next != null && next == shown && screenSessionId == pending.sessionId) {
                            followedSessionId = next
                            mutableState.value = mutableState.value.copy(followSessionId = next)
                        } else if (visibleSessionId == pending.sessionId) {
                            expectActivePollsRemaining = POST_SEND_EXPECT_ACTIVE_POLLS
                            loadInternal(
                                sessionId = pending.sessionId,
                                forcePoll = true,
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                        }
                    } else if (!pending.preservesDraft) {
                        if (latest.sessionId == pending.sessionId) {
                            if (!latest.isSending) {
                                val remainingText = if (latest.inputText.trim() == pending.submittedText) "" else latest.inputText
                                val remainingAttachments = latest.attachments
                                    .filterNot { it.id in pending.submittedAttachmentIds }
                                    .toImmutableList()
                                mutableState.value = latest.copy(
                                    inputText = remainingText,
                                    attachments = remainingAttachments,
                                    recall = latest.recall.copy(
                                        attachedQuotes = latest.recall.attachedQuotes
                                            .filterNot { it.ref in pending.submittedQuoteRefs }
                                            .toImmutableList(),
                                        excludedMemoryIds = latest.recall.excludedMemoryIds
                                            .filterNot { it in pending.submittedExcludeMemoryIds }
                                            .toImmutableSet(),
                                        sendBlockReason = null,
                                    ),
                                )
                                saveCurrentSessionDraft()
                            }
                        } else {
                            val saved = draftsBySessionId[pending.sessionId]
                            if (saved != null) {
                                val remainingText = if (saved.composer.text.trim() == pending.submittedText) "" else saved.composer.text
                                val remainingAttachments = saved.composer.attachments
                                    .filterNot { it.id in pending.submittedAttachmentIds }
                                    .toImmutableList()
                                val reconciled = saved.withoutRecall().copy(
                                    composer = ComposerDraftSnapshot(
                                        text = remainingText,
                                        attachments = remainingAttachments,
                                    ),
                                )
                                if (reconciled.hasContent) {
                                    draftsBySessionId[pending.sessionId] = reconciled
                                } else {
                                    draftsBySessionId.remove(pending.sessionId)
                                }
                            }
                        }
                    }
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (error is UnauthorizedSessionException) {
                        originatingHost?.let { sessionExpiry?.expire(it) }
                    }
                    val isKeyConflict = error is ConversationRecallApiException &&
                        ConversationRecallPolicy.classifyError(error) ==
                        ConversationRecallBlockReason.IdempotencyKeyConflict
                    if (isKeyConflict) forgetClientMessageId(clientMessageId)
                    val pending = pendingSendsById.remove(sendId) ?: return@onFailure
                    val latest = mutableState.value
                    if (latest.sessionId == pending.sessionId && activeSendId == sendId) {
                        activeSendId = null
                        val isRecallError = ConversationRecallPolicy.isRecallSendError(
                            error = error,
                            sentQuotes = quoteRefs.isNotEmpty(),
                            sentExcludes = excludeMemoryIds.isNotEmpty(),
                        )
                        if (isRecallError) {
                            val reason = ConversationRecallPolicy.classifyError(error)
                            mutableState.value = latest.copy(
                                isSending = false,
                                sendingAttachmentCount = 0,
                                recall = latest.recall.copy(sendBlockReason = reason),
                            )
                            effectChannel.trySend(reason.userFacingMessageKo)
                        } else {
                            val msg = if (isKeyConflict) {
                                ConversationRecallBlockReason.IdempotencyKeyConflict.userFacingMessageKo
                            } else {
                                error.message ?: "메시지를 보내지 못했습니다"
                            }
                            val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                            val uncertainChoice = choiceMessageId != null && !isKeyConflict && isUncertainSendError(error)
                            if (uncertainChoice && choiceMessageId != null) {
                                unconfirmedExpressReplies[choiceMessageId] = pending.sessionId to pending.submittedText
                            }
                            mutableState.value = latest.copy(
                                isSending = false,
                                sendingAttachmentCount = 0,
                                errorMessage = if (uncertainChoice) null else msg,
                                isConnectionLost = offlineError,
                                choiceOutcomeStates = if (uncertainChoice && choiceMessageId != null) {
                                    (latest.choiceOutcomeStates + (
                                        choiceMessageId to NaraQuestionOutcomeState(
                                            state = NaraQuestionCheckFirstState.IDLE,
                                            message = NaraQuestionDockCopy.UNKNOWN_OUTCOME_NOTICE,
                                        )
                                        )).toImmutableMap()
                                } else {
                                    latest.choiceOutcomeStates
                                },
                            )
                            effectChannel.trySend(
                                if (uncertainChoice) NaraQuestionDockCopy.UNKNOWN_OUTCOME_NOTICE else msg,
                            )
                        }
                    }
                }
        }
    }

    private fun loadInternal(
        sessionId: String,
        forcePoll: Boolean = false,
        suppressFailureUi: Boolean = false,
    ) {
        loadJob?.cancel()
        loadJob = viewModelScope.launch {
            if (mutableState.value.messages.isEmpty()) {
                mutableState.value = mutableState.value.copy(isLoading = true, errorMessage = null)
            }
            if (!suppressFailureUi && mutableState.value.isConnectionLost) {
                mutableState.value = mutableState.value.copy(isReconnecting = true)
            }
            val outcome = fetchSessionDetail(sessionId, suppressFailureUi)
            if (outcome != LoadOutcome.SUPERSEDED && mutableState.value.isReconnecting) {
                mutableState.value = mutableState.value.copy(isReconnecting = false)
            }
            when (outcome) {
                LoadOutcome.APPLIED -> {
                    lastLoadSucceeded = true
                    val isActiveTurn = mutableState.value.session?.isActiveTurn == true
                    ensurePolling(sessionId, forceActive = forcePoll || isActiveTurn)
                }
                LoadOutcome.FAILED -> {
                    lastLoadSucceeded = false
                    ensurePolling(sessionId, forceActive = forcePoll)
                }
                LoadOutcome.SUPERSEDED -> Unit
            }
        }
    }

    private suspend fun fetchSessionDetail(
        sessionId: String,
        suppressFailureUi: Boolean,
    ): LoadOutcome {
        val requestGeneration = ++loadGeneration
        val capturedSubagentEpoch = subagentStopEpoch
        val capturedTodoRevision = reportedTodoRevision
        val capturedFollowupsRevision = followupsRevision
        val around = focusItemId
        val result = if (around == null) repository.loadSession(sessionId) else repository.loadSessionAround(sessionId, around)
        if (requestGeneration != loadGeneration ||
            mutableState.value.sessionId != sessionId ||
            visibleSessionId != sessionId
        ) {
            return LoadOutcome.SUPERSEDED
        }
        var outcome = LoadOutcome.FAILED
        result.onSuccess { detail ->
            applyLoadedDetail(
                detail = detail,
                stripSubagentControls = capturedSubagentEpoch != subagentStopEpoch,
                keepLiveTodo = capturedTodoRevision != reportedTodoRevision,
                keepLiveFollowups = capturedFollowupsRevision != followupsRevision,
            )
            outcome = LoadOutcome.APPLIED
        }.onFailure { error ->
            if (error is CancellationException) throw error
            val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
            val clearedSubagents = if (offlineError || error is UnauthorizedSessionException) {
                cancelSubagentStopJobs()
                subagentCoordinator.clearAllControlIds()
            } else {
                mutableState.value.subagents
            }
            if (error is UnauthorizedSessionException) {
                hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
            }
            val fetchErr = error as? com.agentflow.mobile.core.model.SessionDetailFetchException
            val isInaccessibleError = fetchErr?.httpStatus == 403 || fetchErr?.httpStatus == 404
            if (!suppressFailureUi || mutableState.value.messages.isEmpty() || isInaccessibleError) {
                mutableState.value = mutableState.value.copy(
                    isLoading = false,
                    errorMessage = error.message ?: "대화를 불러오지 못했습니다",
                    errorHttpStatus = fetchErr?.httpStatus,
                    errorCode = fetchErr?.errorCode,
                    isConnectionLost = offlineError,
                    isReconnecting = false,
                    subagents = clearedSubagents,
                )
            } else if (
                mutableState.value.isLoading ||
                mutableState.value.isReconnecting ||
                offlineError ||
                clearedSubagents != mutableState.value.subagents
            ) {
                mutableState.value = mutableState.value.copy(
                    isLoading = false,
                    isConnectionLost = offlineError || mutableState.value.isConnectionLost,
                    isReconnecting = false,
                    subagents = clearedSubagents,
                )
            }
        }
        return outcome
    }

    private fun refreshWorktreeConflicts(sessionId: String, session: ProjectSessionSummary) {
        val projectId = session.projectId.trim()
        if (projectId.isEmpty() || session.isArchived || mutableState.value.projectMode == ProjectMode.GENERAL) {
            cancelWorktreeConflicts()
            mutableState.value = mutableState.value.copy(worktreeConflicts = persistentListOf())
            return
        }
        val key = "$sessionId|$projectId|${session.status}|$freshEpoch|${mutableState.value.reloadCount}"
        if (key == requestedWorktreeConflictsKey && worktreeConflictsJob?.isActive == true) return
        val age = clockMs() - worktreeConflictsLoadedAtMs
        if (key == loadedWorktreeConflictsKey && age in 0 until WORKTREE_CONFLICTS_TTL_MS) return
        requestedWorktreeConflictsKey = key
        worktreeConflictsJob?.cancel()
        worktreeConflictsJob = viewModelScope.launch {
            repository.loadWorktreeConflicts(projectId, sessionId).onSuccess { conflicts ->
                if (mutableState.value.sessionId == sessionId) {
                    loadedWorktreeConflictsKey = key
                    worktreeConflictsLoadedAtMs = clockMs()
                    mutableState.value = mutableState.value.copy(worktreeConflicts = conflicts.toImmutableList())
                }
            }
        }
    }

    private fun cancelWorktreeConflicts() {
        worktreeConflictsJob?.cancel()
        worktreeConflictsJob = null
        requestedWorktreeConflictsKey = null
        loadedWorktreeConflictsKey = null
    }

    private fun resolveTurnStartMs(
        serverStartedAtEpochMs: Long?,
        currentStartedAtEpochMs: Long?,
        serverUpdatedAtEpochMs: Long,
    ): Long {
        val now = clockMs()
        val serverStart = serverStartedAtEpochMs?.takeIf { it in 1L..now }
            ?: return currentStartedAtEpochMs ?: serverUpdatedAtEpochMs.takeIf { it in 1L..now } ?: now
        val sameMoment = currentStartedAtEpochMs != null &&
            abs(currentStartedAtEpochMs - serverStart) < TURN_START_TOLERANCE_MS
        return if (sameMoment) currentStartedAtEpochMs else serverStart
    }

    private fun applyLoadedDetail(
        detail: ProjectSessionDetail,
        stripSubagentControls: Boolean = false,
        keepLiveTodo: Boolean = false,
        keepLiveFollowups: Boolean = false,
    ) {
        val current = mutableState.value
        val resolvedTitle = detail.session.title.ifBlank {
            current.session?.title ?: "프로젝트 대화"
        }
        val sameAfRun = !current.session?.afRun.isNullOrBlank() && current.session?.afRun == detail.session.afRun
        val resolvedCardState = if (detail.hasResolvedCardState || detail.session.linkedCardState != null) {
            detail.session.linkedCardState
        } else if (sameAfRun) {
            current.session?.linkedCardState
        } else {
            null
        }
        val mergedSession = detail.session.copy(
            title = resolvedTitle,
            linkedCardState = resolvedCardState,
        )
        val turnActive = mergedSession.isActiveTurn
        if (!turnActive && lastProgressTurnId != null) {
            expectActivePollsRemaining = 0
            lastProgressTurnId?.let(::recordTerminalTurn)
            lastProgressTurnId = null
        }
        val resolvedTurnStart = if (turnActive) {
            resolveTurnStartMs(
                serverStartedAtEpochMs = detail.activeTurnStartedAtEpochMs,
                currentStartedAtEpochMs = current.turnStartedAtEpochMs,
                serverUpdatedAtEpochMs = mergedSession.updatedAtEpochMs,
            )
        } else {
            null
        }
        val shouldClearStarters = detail.messages.isNotEmpty() || mergedSession.isArchived
        val nextStarter = if (shouldClearStarters) {
            starterIssuesJob?.cancel()
            starterIssuesJob = null
            starterRequestGuard.invalidate()
            current.starter.copy(
                isLoading = false,
                items = persistentListOf(),
                detailIssue = null,
                selectedIssueRef = null,
                draftNotice = null,
            )
        } else {
            current.starter
        }
        val targetSessionId = current.sessionId.ifBlank { mergedSession.sessionId }
        val keepsPendingExcludes = !mergedSession.isArchived && pendingExcludedSendIds(
            sessionId = targetSessionId,
            text = current.inputText,
            attachments = current.attachments,
            attachedQuotes = current.recall.attachedQuotes,
            excludedMemoryIds = current.recall.excludedMemoryIds,
            isArchived = mergedSession.isArchived,
        ) != null
        val nextRecall = if (shouldClearStarters) {
            recallMemoriesJob?.cancel()
            recallMemoriesJob = null
            current.recall.copy(
                nextSessionMemories = persistentListOf(),
                nextSessionPlan = null,
                excludedMemoryIds = if (keepsPendingExcludes) {
                    current.recall.excludedMemoryIds
                } else {
                    persistentSetOf()
                },
                isLoadingMemories = false,
                memoriesError = null,
            )
        } else {
            current.recall
        }
        val detailSubagents = if (stripSubagentControls) {
            detail.subagents.map { it.withoutControl() }
        } else {
            detail.subagents
        }
        val nextSubagents = subagentCoordinator.reconcileSnapshot(targetSessionId, detailSubagents)
        var nextSelectedModel = current.selectedModel
        var remoteModelChangedNotice = false
        if (nextSelectedModel != null) {
            if (current.session == null) {
                selectedModelBaseProvider = mergedSession.provider
                selectedModelBaseModel = mergedSession.model
            } else {
                val baseProvider = selectedModelBaseProvider ?: current.session.provider
                val baseModel = selectedModelBaseModel ?: current.session.model
                val remoteChanged = mergedSession.provider != baseProvider || mergedSession.model != baseModel
                if (remoteChanged) {
                    remoteModelChangedNotice = mergedSession.provider != nextSelectedModel.provider ||
                        mergedSession.model != nextSelectedModel.model
                    nextSelectedModel = null
                    selectedModelBaseProvider = null
                    selectedModelBaseModel = null
                }
            }
        }
        val existingCompaction = compactionBySession[targetSessionId] ?: SessionCompactionUiState()
        val nextCompaction = when {
            isCompactionDoneSuperseded(existingCompaction, detail.messages) -> {
                compactionBySession.remove(targetSessionId)
                SessionCompactionUiState()
            }
            existingCompaction.phase == SessionCompactionPhase.BUSY && !existingCompaction.anchorCaptured -> {
                existingCompaction.copy(
                    anchorMessageId = detail.messages.lastOrNull { it.turnState.isSent }?.messageId,
                    anchorCaptured = true,
                ).also { compactionBySession[targetSessionId] = it }
            }
            else -> existingCompaction
        }
        val hasServerHandoffNotice = detail.messages.any {
            it.noticeCode?.equals(SESSION_CONTEXT_HANDOFF_NOTICE_CODE, ignoreCase = true) == true &&
                it.contextHandoff?.hasChain == true
        }
        val reconciledHandoffState = if (
            hasServerHandoffNotice &&
            current.modelHandoffState?.status == NaraModelHandoffStatus.COMPLETED
        ) {
            null
        } else {
            current.modelHandoffState
        }
        val preservePreloadedEarlier = current.sessionId == targetSessionId &&
            (current.earlierTurnsState == EarlierTurnsState.LOADED || current.earlierTurnsState == EarlierTurnsState.START_REACHED) &&
            current.messages.isNotEmpty() &&
            detail.messages.isNotEmpty()
        val firstIncomingId = detail.messages.firstOrNull()?.messageId
        val overlapIndex = if (preservePreloadedEarlier && firstIncomingId != null) {
            current.messages.indexOfFirst { it.messageId == firstIncomingId }
        } else {
            -1
        }
        val mergedMessages = if (overlapIndex > 0) {
            val incomingIds = detail.messages.mapTo(HashSet()) { it.messageId }
            val preservedPrefix = current.messages.subList(0, overlapIndex).filter { it.messageId !in incomingIds }
            (preservedPrefix + detail.messages).toImmutableList()
        } else {
            detail.messages
        }
        val preservedEarlierActive = overlapIndex > 0
        mutableState.value = current.copy(
            historyEpoch = freshEpoch,
            session = mergedSession,
            messages = mergedMessages,
            modelHandoffState = reconciledHandoffState,
            compaction = nextCompaction,
            completionChecks = detail.completionChecks,
            automaticReturns = detail.automaticReturns,
            selectedModel = nextSelectedModel,
            isLoading = false,
            isDeleted = false,
            awaitingRefresh = false,
            resumesAtMessageId = detail.resumesAtMessageId,
            hasEarlierTurns = if (preservedEarlierActive) current.hasEarlierTurns else detail.hasEarlierTurns,
            earlierTurnsCount = if (preservedEarlierActive) current.earlierTurnsCount else detail.earlierTurnsCount,
            oldestTurnId = if (preservedEarlierActive) {
                current.oldestTurnId ?: mergedMessages.firstOrNull()?.messageId
            } else {
                detail.oldestTurnId ?: detail.messages.firstOrNull()?.messageId
            },
            earlierTurnsState = when {
                preservedEarlierActive -> current.earlierTurnsState
                !detail.hasEarlierTurns && current.earlierTurnsState == EarlierTurnsState.LOADED -> EarlierTurnsState.START_REACHED
                current.earlierTurnsState == EarlierTurnsState.LOADING -> EarlierTurnsState.LOADING
                else -> EarlierTurnsState.IDLE
            },
            earlierTurnsError = null,
            liveProgressLabel = if (turnActive) current.liveProgressLabel else null,
            turnStartedAtEpochMs = resolvedTurnStart,
            errorMessage = null,
            errorHttpStatus = null,
            errorCode = null,
            isConnectionLost = false,
            isReconnecting = false,
            starter = nextStarter,
            recall = nextRecall,
            subagents = nextSubagents,
            reportedTodo = if (keepLiveTodo) current.reportedTodo else detail.reportedTodo,
            activeTodoPlan = detail.activeTodoPlan,
            workTasks = detail.workTasks,
            activeTodoPlanOuterTurnState = detail.activeTodoPlanOuterTurnState,
            limitState = detail.limitState,
            limitCheckedAtEpochMs = detail.limitState?.let { clockMs() },
            turnTiming = detail.turnTiming,
            queuedMessages = detail.queuedMessages,
            heldQueuedMessageIds = current.heldQueuedMessageIds.intersect(detail.queuedMessages.map { it.messageId }.toSet()).toImmutableSet(),
            followups = when {
                turnActive -> null
                keepLiveFollowups -> current.followups
                else -> detail.followups
            },
        )
        if (remoteModelChangedNotice) {
            effectChannel.trySend("다른 기기에서 모델이 바뀌어 선택을 새로 고쳤어요.")
        }
        val isGeneralProject = current.projectMode == ProjectMode.GENERAL
        if (!shouldClearStarters) {
            val projectId = mergedSession.projectId.trim()
            val activeSessionId = current.sessionId.ifBlank { mergedSession.sessionId }
            if (!isGeneralProject &&
                projectId.isNotEmpty() &&
                (!nextStarter.isLoadedOnce || nextStarter.loadedProjectId != projectId) &&
                starterIssuesJob?.isActive != true
            ) {
                loadStarterIssuesInternal(activeSessionId, projectId)
            }
            if (projectId.isNotEmpty() &&
                (!nextRecall.isLoadedMemoriesOnce || nextRecall.loadedMemoriesProjectId != projectId) &&
                recallMemoriesJob?.isActive != true
            ) {
                loadNextSessionMemoriesInternal(activeSessionId, projectId)
            }
        }
        if (isGeneralProject) {
            cancelWorktreeConflicts()
            if (mutableState.value.worktreeConflicts.isNotEmpty()) {
                mutableState.value = mutableState.value.copy(worktreeConflicts = persistentListOf())
            }
        } else {
            refreshWorktreeConflicts(targetSessionId, mergedSession)
        }
    }

    private fun ensurePolling(sessionId: String, forceActive: Boolean = false) {
        if (visibleSessionId != sessionId || mutableState.value.sessionId != sessionId) return
        val desiredActiveMode = forceActive || expectActivePollsRemaining > 0 || isTurnLikelyActive(mutableState.value)
        if (forceActive && expectActivePollsRemaining == 0) {
            expectActivePollsRemaining = 1
        }
        if (isRealtimeOpen && lastLoadSucceeded && !desiredActiveMode) {
            pollJob?.cancel()
            pollJob = null
            pollJobIsActiveMode = false
            return
        }
        if (pollJob?.isActive == true) {
            if (pollJobIsActiveMode == desiredActiveMode) return
            pollJob?.cancel()
        }
        pollJobIsActiveMode = desiredActiveMode
        lateinit var launchedJob: Job
        launchedJob = viewModelScope.launch {
            var activePolls = 0
            var consecutiveFailures = 0
            try {
                while (isActive && visibleSessionId == sessionId && mutableState.value.sessionId == sessionId) {
                    val isTurnActive = expectActivePollsRemaining > 0 || isTurnLikelyActive(mutableState.value)
                    if (isRealtimeOpen && lastLoadSucceeded && !isTurnActive) {
                        break
                    }
                    val useActiveInterval = isTurnActive && activePolls < maxActivePolls
                    pollJobIsActiveMode = useActiveInterval
                    val baseDelayMs = if (useActiveInterval) {
                        activePolls += 1
                        activePollIntervalMs
                    } else {
                        if (!isTurnActive) {
                            activePolls = 0
                        }
                        idlePollIntervalMs
                    }
                    val nextDelayMs = if (consecutiveFailures == 0) {
                        baseDelayMs
                    } else {
                        (baseDelayMs shl consecutiveFailures.coerceAtMost(3)).coerceAtMost(MAX_POLL_BACKOFF_MS)
                    }
                    delay(nextDelayMs)
                    if (!isActive || visibleSessionId != sessionId || mutableState.value.sessionId != sessionId) break
                    val suppressFailureUi = consecutiveFailures + 1 < MAX_SILENT_POLL_FAILURES
                    when (fetchSessionDetail(sessionId, suppressFailureUi = suppressFailureUi)) {
                        LoadOutcome.APPLIED -> {
                            lastLoadSucceeded = true
                            consecutiveFailures = 0
                            val nowActive = mutableState.value.session?.isActiveTurn == true
                            if (nowActive) {
                                expectActivePollsRemaining = 0
                            } else if (expectActivePollsRemaining > 0) {
                                expectActivePollsRemaining -= 1
                            }
                            if (!nowActive && expectActivePollsRemaining == 0) {
                                activePolls = 0
                            }
                        }
                        LoadOutcome.SUPERSEDED -> {
                            consecutiveFailures = 0
                        }
                        LoadOutcome.FAILED -> {
                            lastLoadSucceeded = false
                            consecutiveFailures += 1
                        }
                    }
                }
            } finally {
                if (pollJob === launchedJob) {
                    pollJob = null
                    pollJobIsActiveMode = false
                }
            }
        }
        pollJob = launchedJob
    }

    override fun onCleared() {
        visibleSessionId = null
        loadGeneration += 1L
        loadJob?.cancel()
        pollJob?.cancel()
        realtimeJob?.cancel()
        workItemsJob?.cancel()
        workItemsMutationJob?.cancel()
        workItemsHistoryJob?.cancel()
        starterIssuesJob?.cancel()
        starterRevalidationJob?.cancel()
        cancelRecallJobs()
        pendingRecallSends.clear()
        cancelSubagentStopJobs()
        contextHandoffJob?.cancel()
        contextHandoffJob = null
        subagentCoordinator.reset("")
        starterRequestGuard.invalidate()
        super.onCleared()
    }

    fun stopSubagent(itemId: String) {
        val current = mutableState.value
        val activeProfile = hostRepository?.activeProfile?.value
        val authExpired = activeProfile != null && sessionExpiry?.isExpired(activeProfile) == true
        val canWrite = activeProfile != null && MobileScope.isMobileOwner(activeProfile.scope) && !authExpired
        val isOffline = current.isConnectionLost ||
            (!authExpired && HomeBriefingHelpers.isConnectivityError(current.errorMessage))
        val parentTurnActive = current.isSending ||
            current.session?.isActiveTurn == true ||
            !current.liveProgressLabel.isNullOrBlank()
        val begin = subagentCoordinator.beginStop(
            itemId = itemId,
            canWrite = canWrite,
            isOffline = isOffline,
            authExpired = authExpired,
            isArchived = current.session?.isArchived == true,
            parentTurnActive = parentTurnActive,
        )
        if (begin !is SubagentStopBeginResult.Proceed) return
        mutableState.value = current.copy(subagents = begin.uiState)
        val capturedEpoch = subagentStopEpoch
        subagentStopJobs[begin.itemId]?.cancel()
        lateinit var launchedJob: Job
        launchedJob = viewModelScope.launch(start = CoroutineStart.LAZY) {
            try {
                val result = repository.stopSubagent(
                    sessionId = begin.sessionId,
                    itemId = begin.itemId,
                    controlId = begin.controlId,
                )
                if (capturedEpoch != subagentStopEpoch || mutableState.value.sessionId != begin.sessionId) {
                    return@launch
                }
                result.onSuccess { stopResult ->
                    val next = subagentCoordinator.onStopAccepted(
                        itemId = begin.itemId,
                        controlId = begin.controlId,
                        outcome = stopResult.status,
                    )
                    mutableState.value = mutableState.value.copy(subagents = next)
                    ensurePolling(begin.sessionId, forceActive = true)
                }.onFailure { error ->
                    if (error is CancellationException) throw error
                    val effect = subagentCoordinator.onStopFailed(
                        itemId = begin.itemId,
                        controlId = begin.controlId,
                        error = error,
                    )
                    mutableState.value = mutableState.value.copy(subagents = effect.uiState)
                    if (effect.isUnauthorized) {
                        hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
                    }
                    if (effect.shouldRefreshSnapshot) {
                        loadInternal(
                            sessionId = begin.sessionId,
                            forcePoll = isTurnLikelyActive(mutableState.value),
                            suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                        )
                    }
                }
            } finally {
                if (subagentStopJobs[begin.itemId] === launchedJob) {
                    subagentStopJobs.remove(begin.itemId)
                }
            }
        }
        subagentStopJobs[begin.itemId] = launchedJob
        launchedJob.start()
    }

    fun dismissSubagentNotice(itemId: String) {
        val next = subagentCoordinator.dismissNotice(itemId)
        mutableState.value = mutableState.value.copy(subagents = next)
    }

    private fun cancelSubagentStopJobs() {
        subagentStopEpoch += 1L
        subagentStopJobs.values.forEach { it.cancel() }
        subagentStopJobs.clear()
    }

    private companion object {
        const val ACTIVE_POLL_INTERVAL_MS = 2_000L
        const val IDLE_POLL_INTERVAL_MS = 5_000L
        const val WORKTREE_CONFLICTS_TTL_MS = 20_000L
        const val MAX_POLL_BACKOFF_MS = 15_000L
        const val MAX_ACTIVE_POLLS = 310
        const val POST_SEND_EXPECT_ACTIVE_POLLS = 4
        const val TURN_START_TOLERANCE_MS = 3_000L
        const val MAX_TERMINAL_TURN_IDS = 64
        const val MAX_SILENT_POLL_FAILURES = 3
        const val SIDE_CHAT_MAX_POLLS = 120

        fun captureCompactionAnchor(
            state: ProjectSessionUiState,
            sessionId: String,
        ): Pair<String?, Boolean> {
            if (state.sessionId != sessionId) return null to false
            if (state.messages.isEmpty() && state.isLoading) return null to false
            return state.lastSentMessage?.messageId to true
        }
    }
}

internal fun isCompactionDoneSuperseded(
    compaction: SessionCompactionUiState,
    messages: List<ProjectSessionMessage>,
): Boolean {
    if (compaction.phase != SessionCompactionPhase.DONE) return false
    if (!compaction.anchorCaptured) return true
    val latestSentId = messages.lastOrNull { it.turnState.isSent }?.messageId
    return when (val anchorId = compaction.anchorMessageId) {
        null -> latestSentId != null
        else -> latestSentId != null && latestSentId != anchorId
    }
}

internal fun ContextHandoffHop.toNaraModelHandoffHop(
    providers: ProviderDirectory = ProviderDirectory(),
): NaraModelHandoffHop {
    val cleanProvider = provider.trim()
    val providerName = providers.entry(cleanProvider)?.displayName?.takeIf { it.isNotBlank() }
        ?: cleanProvider
    val cleanAlias = accountDisplayName?.trim()?.takeIf { it.isNotEmpty() }
    val baseModel = model?.trim()?.takeIf { it.isNotEmpty() }
        ?: providerName.ifBlank { cleanProvider.ifBlank { "모델" } }
    val modelLabel = if (cleanAlias != null && !cleanAlias.equals(baseModel, ignoreCase = true)) {
        "$baseModel ($cleanAlias)"
    } else {
        baseModel
    }
    return NaraModelHandoffHop(
        providerId = cleanProvider,
        providerName = providerName.ifBlank { cleanProvider },
        modelLabel = modelLabel,
        accountBadge = cleanAlias?.takeIf { !it.equals(baseModel, ignoreCase = true) }?.take(2),
    )
}

internal fun SessionContextHandoff.toNaraModelHandoffState(
    providers: ProviderDirectory = ProviderDirectory(),
    status: NaraModelHandoffStatus = NaraModelHandoffStatus.COMPLETED,
    afterMessageId: String? = null,
    failureReason: String? = null,
): NaraModelHandoffState = NaraModelHandoffState(
    hops = chain.map { it.toNaraModelHandoffHop(providers) },
    status = status,
    afterMessageId = afterMessageId,
    failureReason = failureReason,
)
