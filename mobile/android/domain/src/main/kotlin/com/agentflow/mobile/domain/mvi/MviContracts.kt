package com.agentflow.mobile.domain.mvi

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.agui.AgUiStateReducer
import com.agentflow.mobile.core.agui.AgUiStreamState
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableMap
import kotlinx.collections.immutable.toImmutableSet
import com.agentflow.mobile.core.model.A2UiRawJson
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ApprovalDispatchMetrics
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotAutomationSummary
import com.agentflow.mobile.core.model.BotBrowserCapabilityState
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotIntegrationSummary
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.McpInstallSummary
import com.agentflow.mobile.core.model.McpPreviewServer
import com.agentflow.mobile.core.model.OutboundSendCard
import com.agentflow.mobile.core.model.OutboundSendResult
import com.agentflow.mobile.core.model.PairingParseResult
import com.agentflow.mobile.core.model.PairingSas
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.PairingUriParser
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.PairingFailedException
import com.agentflow.mobile.domain.repository.PairingFailureReason
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import com.agentflow.mobile.domain.usecase.GenUiHold

data class Reduction<S, E>(
    val state: S,
    val effects: List<E> = emptyList(),
)

interface MviReducer<S, I, E> {
    fun reduce(state: S, intent: I): Reduction<S, E>
}

data class HomeUiState(
    val isLoading: Boolean = false,
    val filter: BoardFilter = BoardFilter.ALL,
    val snapshot: DeskSnapshot? = null,
    val activeHost: HostProfile? = null,
    val vpnState: VpnTransportState = VpnTransportState(),
    val errorMessage: String? = null,
    val authExpired: Boolean = false,
    val connectionLost: Boolean = false,
    val failedLoads: Int = 0,
    val reconnectRequested: Boolean = false,
) {
    val isHostOffline: Boolean
        get() = activeHost != null && !authExpired && (connectionLost || !errorMessage.isNullOrBlank())

    val isReconnecting: Boolean
        get() = isHostOffline && (reconnectRequested || failedLoads < RECONNECT_FAILURE_LIMIT)

    private companion object {
        const val RECONNECT_FAILURE_LIMIT = 2
    }
}

sealed interface HomeUiIntent {
    data object Refresh : HomeUiIntent
    data object Reconnect : HomeUiIntent
    data class SnapshotLoaded(val snapshot: DeskSnapshot) : HomeUiIntent
    data class LoadFailed(val message: String, val authExpired: Boolean = false) : HomeUiIntent
    data class HostChanged(val host: HostProfile?, val vpn: VpnTransportState) : HomeUiIntent
    data class OpenBotLive(val botId: String) : HomeUiIntent
    data class SelectFilter(val filter: BoardFilter) : HomeUiIntent
    data object OpenGlobalHalt : HomeUiIntent
    data class BotDeleted(val botId: String) : HomeUiIntent
    data class SessionPinChanged(val sessionId: String, val pinnedAt: String?) : HomeUiIntent
}

sealed interface HomeUiEffect {
    data class NavigateToBotLive(val botId: String) : HomeUiEffect
    data object ShowGlobalHaltSheet : HomeUiEffect
}

object HomeReducer : MviReducer<HomeUiState, HomeUiIntent, HomeUiEffect> {
    override fun reduce(state: HomeUiState, intent: HomeUiIntent): Reduction<HomeUiState, HomeUiEffect> =
        when (intent) {
            HomeUiIntent.Refresh -> Reduction(state.copy(isLoading = true, errorMessage = null))
            HomeUiIntent.Reconnect -> Reduction(state.copy(reconnectRequested = true))
            is HomeUiIntent.SnapshotLoaded -> Reduction(
                state.copy(
                    isLoading = false,
                    snapshot = intent.snapshot,
                    errorMessage = null,
                    authExpired = false,
                    connectionLost = false,
                    failedLoads = 0,
                    reconnectRequested = false,
                ),
            )
            is HomeUiIntent.LoadFailed -> Reduction(
                state.copy(
                    isLoading = false,
                    errorMessage = intent.message,
                    authExpired = intent.authExpired,
                    connectionLost = !intent.authExpired,
                    failedLoads = if (intent.authExpired) 0 else state.failedLoads + 1,
                    reconnectRequested = false,
                ),
            )
            is HomeUiIntent.HostChanged -> Reduction(
                state.copy(
                    activeHost = intent.host,
                    vpnState = intent.vpn,
                    authExpired = if (intent.host != state.activeHost) false else state.authExpired,
                    connectionLost = if (intent.host != state.activeHost) false else state.connectionLost,
                    failedLoads = if (intent.host != state.activeHost) 0 else state.failedLoads,
                    reconnectRequested = state.reconnectRequested && intent.host == state.activeHost,
                    snapshot = state.snapshot.takeIf { intent.host == state.activeHost },
                    errorMessage = state.errorMessage.takeIf { intent.host == state.activeHost },
                    isLoading = state.isLoading && intent.host == state.activeHost,
                ),
            )
            is HomeUiIntent.OpenBotLive -> Reduction(state, listOf(HomeUiEffect.NavigateToBotLive(intent.botId)))
            is HomeUiIntent.SelectFilter -> Reduction(state.copy(filter = intent.filter))
            HomeUiIntent.OpenGlobalHalt -> Reduction(state, listOf(HomeUiEffect.ShowGlobalHaltSheet))
            is HomeUiIntent.BotDeleted -> {
                val current = state.snapshot ?: return Reduction(state)
                val remainingBots = current.bots.filterNot { it.botId == intent.botId }
                val remainingApprovals = current.approvals.filterNot { it.botId == intent.botId }
                val removedApprovalIds = current.approvals
                    .filter { it.botId == intent.botId }
                    .mapTo(mutableSetOf()) { it.approvalId }
                val remainingCards = current.boardCards.filterNot { card ->
                    card.approvalId != null && card.approvalId in removedApprovalIds
                }
                Reduction(
                    state.copy(
                        snapshot = current.copy(
                            bots = remainingBots,
                            approvals = remainingApprovals,
                            boardCards = remainingCards,
                        ),
                    ),
                )
            }
            is HomeUiIntent.SessionPinChanged -> {
                val current = state.snapshot ?: return Reduction(state)
                val normalizedPin = intent.pinnedAt?.trim()?.takeIf { it.isNotEmpty() }
                val updatedProjects = current.projects.map { project ->
                    if (project.sessions.none { it.sessionId == intent.sessionId }) {
                        project
                    } else {
                        project.copy(
                            sessions = project.sessions.map { session ->
                                if (session.sessionId == intent.sessionId) {
                                    session.copy(pinnedAt = if (session.isArchived) null else normalizedPin)
                                } else {
                                    session
                                }
                            }.toImmutableList(),
                        )
                    }
                }
                val updatedProjectless = current.projectlessSessions.map { session ->
                    if (session.sessionId == intent.sessionId) {
                        session.copy(pinnedAt = if (session.isArchived) null else normalizedPin)
                    } else {
                        session
                    }
                }
                Reduction(
                    state.copy(
                        snapshot = current.copy(
                            projects = updatedProjects,
                            projectlessSessions = updatedProjectless,
                        ),
                    ),
                )
            }
        }
}

data class InboxUiState(
    val isLoading: Boolean = false,
    val approvals: List<BotApprovalItem> = emptyList(),
    val pendingApprovalIds: Set<String> = emptySet(),
    val awaitingSnapshotIds: Set<String> = emptySet(),
    val terminalApprovalIds: Set<String> = emptySet(),
    val readState: ApprovalScreenReadState = ApprovalScreenReadState.Authoritative,
    val dispatchMetrics: ApprovalDispatchMetrics = ApprovalDispatchMetrics(),
    val lastOutcome: ApprovalOutcome? = null,
    val rejectDraftById: Map<String, String> = emptyMap(),
    val errorMessage: String? = null,
    val outboundSends: Map<String, OutboundSendCard> = emptyMap(),
)

sealed interface InboxUiIntent {
    data object Refresh : InboxUiIntent
    data class Loaded(val items: List<BotApprovalItem>) : InboxUiIntent
    data class LoadFailed(val message: String) : InboxUiIntent
    data class FeedReadStateChanged(val readState: ApprovalScreenReadState) : InboxUiIntent
    data class HostSessionReset(val readState: ApprovalScreenReadState) : InboxUiIntent
    data class DispatchMetricsChanged(
        val metrics: ApprovalDispatchMetrics,
        val terminalApprovalIds: Set<String>,
    ) : InboxUiIntent
    data class UpdateRejectDraft(val approvalId: String, val reason: String) : InboxUiIntent
    data class RequestDecision(val item: BotApprovalItem, val scope: ApprovalScopeChoice) : InboxUiIntent
    data class DecisionCompleted(val outcome: ApprovalOutcome) : InboxUiIntent
    data class DecisionFailed(val approvalId: String, val message: String) : InboxUiIntent
    data class OutboundSendApproved(val approvalId: String) : InboxUiIntent
    data class OutboundSendSettled(val approvalId: String, val result: OutboundSendResult) : InboxUiIntent
    data class CheckOutboundSend(val approvalId: String) : InboxUiIntent
    data class OpenOutboundSendRetry(val approvalId: String) : InboxUiIntent
}

sealed interface InboxUiEffect {
    /** The repository runs the biometric prompt itself, only for decisions the host wants signed. */
    data class ExecuteDecision(
        val item: BotApprovalItem,
        val scope: ApprovalScopeChoice,
        val rejectionReason: String?,
    ) : InboxUiEffect
    data class ExecuteOutboundSend(val item: BotApprovalItem, val needsApproval: Boolean) : InboxUiEffect
    data class CheckOutboundSend(val item: BotApprovalItem) : InboxUiEffect
    data class OpenApproval(val approvalId: String) : InboxUiEffect
    data object RefreshApprovals : InboxUiEffect
    data class ShowMessage(
        val message: String,
        val isRefusal: Boolean,
        val isError: Boolean = isRefusal,
    ) : InboxUiEffect
}

object InboxReducer : MviReducer<InboxUiState, InboxUiIntent, InboxUiEffect> {
    fun matchesCurrentApproval(
        state: InboxUiState,
        item: BotApprovalItem,
        latest: List<BotApprovalItem> = state.approvals,
    ): Boolean {
        if (state.isLoading || state.readState != ApprovalScreenReadState.Authoritative || item.approvalId.isBlank()) return false
        fun matches(items: List<BotApprovalItem>) = items.singleOrNull { it.approvalId == item.approvalId } == item
        return matches(state.approvals) && (latest === state.approvals || matches(latest))
    }

    private val terminalConflictMarkers = listOf(
        "approval_not_pending",
        "approval_already_consumed",
        "approval_epoch_mismatch",
        "ticket_already_consumed",
        "approval_expired",
        "approval_not_found",
    )

    override fun reduce(state: InboxUiState, intent: InboxUiIntent): Reduction<InboxUiState, InboxUiEffect> =
        when (intent) {
            InboxUiIntent.Refresh -> Reduction(state.copy(isLoading = true, errorMessage = null))
            is InboxUiIntent.Loaded -> {
                val activeIds = intent.items.mapTo(mutableSetOf()) { it.approvalId }
                Reduction(
                    state.copy(
                        isLoading = false,
                        approvals = intent.items,
                        awaitingSnapshotIds = state.awaitingSnapshotIds.intersect(activeIds),
                        outboundSends = OutboundSendReducer.loaded(state, activeIds),
                        errorMessage = (state.readState as? ApprovalScreenReadState.Error)?.message,
                    ),
                )
            }
            is InboxUiIntent.LoadFailed -> Reduction(state.copy(isLoading = false, errorMessage = intent.message))
            is InboxUiIntent.FeedReadStateChanged -> Reduction(
                state.copy(
                    readState = intent.readState,
                    isLoading = intent.readState is ApprovalScreenReadState.Loading,
                    errorMessage = (intent.readState as? ApprovalScreenReadState.Error)?.message,
                ),
            )
            is InboxUiIntent.HostSessionReset -> Reduction(
                InboxUiState(
                    isLoading = intent.readState is ApprovalScreenReadState.Loading,
                    readState = intent.readState,
                    errorMessage = (intent.readState as? ApprovalScreenReadState.Error)?.message,
                ),
            )
            is InboxUiIntent.DispatchMetricsChanged -> Reduction(
                state.copy(
                    dispatchMetrics = intent.metrics,
                    terminalApprovalIds = intent.terminalApprovalIds,
                ),
            )
            is InboxUiIntent.UpdateRejectDraft -> Reduction(
                state.copy(rejectDraftById = state.rejectDraftById + (intent.approvalId to intent.reason)),
            )
            is InboxUiIntent.OutboundSendApproved -> OutboundSendReducer.approved(state, intent.approvalId)
            is InboxUiIntent.OutboundSendSettled -> OutboundSendReducer.settled(state, intent.approvalId, intent.result)
            is InboxUiIntent.CheckOutboundSend -> OutboundSendReducer.checkAgain(state, intent.approvalId)
            is InboxUiIntent.OpenOutboundSendRetry -> OutboundSendReducer.openRetry(state, intent.approvalId)
            is InboxUiIntent.RequestDecision -> {
                val approvalId = intent.item.approvalId
                val actionClass = intent.item.descriptor.actionClass
                when {
                    OutboundSendReducer.handles(intent) -> OutboundSendReducer.request(state, intent.item)
                    approvalId in state.pendingApprovalIds ||
                        approvalId in state.awaitingSnapshotIds ||
                        approvalId in state.terminalApprovalIds -> Reduction(state)
                    !matchesCurrentApproval(state, intent.item) ->
                        Reduction(
                            state,
                            listOf(InboxUiEffect.ShowMessage("승인 요청이 바뀌었습니다. 목록에서 다시 확인하세요.", isRefusal = true)),
                        )
                    intent.scope == ApprovalScopeChoice.ALWAYS && !actionClass.allowsAlwaysPromotion ->
                        Reduction(
                            state,
                            listOf(InboxUiEffect.ShowMessage("이 작업 종류는 자동 실행 불가 (매번 확인 필수)", isRefusal = true)),
                        )
                    else ->
                        Reduction(
                            state.copy(pendingApprovalIds = state.pendingApprovalIds + approvalId),
                            listOf(
                                InboxUiEffect.ExecuteDecision(
                                    item = intent.item,
                                    scope = intent.scope,
                                    rejectionReason = state.rejectDraftById[approvalId],
                                ),
                            ),
                        )
                }
            }
            is InboxUiIntent.DecisionFailed -> Reduction(
                state.copy(pendingApprovalIds = state.pendingApprovalIds - intent.approvalId),
                listOf(InboxUiEffect.ShowMessage(intent.message, isRefusal = false, isError = true)),
            )
            is InboxUiIntent.DecisionCompleted -> {
                val nextAwaiting = if (intent.outcome.accepted) {
                    state.awaitingSnapshotIds + intent.outcome.approvalId
                } else {
                    state.awaitingSnapshotIds
                }
                val isTerminalConflict = !intent.outcome.accepted &&
                    terminalConflictMarkers.any { intent.outcome.detail.contains(it) }
                val nextTerminal = if (isTerminalConflict) {
                    state.terminalApprovalIds + intent.outcome.approvalId
                } else {
                    state.terminalApprovalIds
                }
                Reduction(
                    state.copy(
                        pendingApprovalIds = state.pendingApprovalIds - intent.outcome.approvalId,
                        awaitingSnapshotIds = nextAwaiting,
                        terminalApprovalIds = nextTerminal,
                        lastOutcome = intent.outcome,
                        outboundSends = when {
                            intent.outcome.accepted -> OutboundSendReducer.without(
                                state.outboundSends,
                                setOf(intent.outcome.approvalId),
                            )
                            isTerminalConflict && state.outboundSends[intent.outcome.approvalId]
                                ?.let { !it.approved && !it.isBusy } == true ->
                                state.outboundSends - intent.outcome.approvalId
                            else -> state.outboundSends
                        },
                    ),
                    listOf(
                        InboxUiEffect.ShowMessage(
                            message = if (intent.outcome.accepted) "접수했습니다" else intent.outcome.detail,
                            isRefusal = intent.outcome.exitCode.isRefusal,
                            isError = !intent.outcome.accepted,
                        ),
                    ),
                )
            }
        }
}

@Immutable
data class BotChatComposerState(
    val input: String = "",
    val attachments: ImmutableList<com.agentflow.mobile.core.model.ChatAttachmentDraft> = persistentListOf(),
    val selectedModel: ChatModelOption? = null,
    val deepDrill: Boolean = false,
    val isSending: Boolean = false,
    val errorMessage: String? = null,
)

object BotChatComposerReducer {
    fun edit(state: BotChatComposerState, text: String): BotChatComposerState =
        state.copy(input = text, errorMessage = null)

    fun addAttachment(
        state: BotChatComposerState,
        attachment: com.agentflow.mobile.core.model.ChatAttachmentDraft,
    ): BotChatComposerState {
        if (state.attachments.size >= com.agentflow.mobile.core.model.ChatAttachmentDraft.MAX_ATTACHMENTS) {
            return state.copy(errorMessage = "첨부 파일은 최대 ${com.agentflow.mobile.core.model.ChatAttachmentDraft.MAX_ATTACHMENTS}개까지 보낼 수 있습니다.")
        }
        val nextTotal = state.attachments.sumOf { it.sizeBytes } + attachment.sizeBytes
        if (nextTotal > com.agentflow.mobile.core.model.ChatAttachmentDraft.MAX_TOTAL_BYTES) {
            return state.copy(errorMessage = "전체 첨부 용량은 최대 12MB까지 보낼 수 있습니다.")
        }
        return state.copy(
            attachments = (state.attachments + attachment).toImmutableList(),
            errorMessage = null,
        )
    }

    fun removeAttachment(state: BotChatComposerState, attachmentId: String): BotChatComposerState =
        state.copy(
            attachments = state.attachments.filterNot { it.id == attachmentId }.toImmutableList(),
            errorMessage = null,
        )

    fun sending(state: BotChatComposerState): BotChatComposerState =
        state.copy(isSending = true, errorMessage = null)

    fun sent(
        state: BotChatComposerState,
        sentInput: String? = null,
        sentAttachmentIds: Set<String> = emptySet(),
    ): BotChatComposerState = if (sentInput == null && sentAttachmentIds.isEmpty()) {
        BotChatComposerState(selectedModel = state.selectedModel)
    } else {
        state.copy(
            input = if (state.input.trim() == sentInput) "" else state.input,
            attachments = state.attachments.filterNot { it.id in sentAttachmentIds }.toImmutableList(),
            isSending = false,
            errorMessage = null,
        )
    }

    fun failed(state: BotChatComposerState, message: String): BotChatComposerState =
        state.copy(isSending = false, errorMessage = message)
}

@Immutable
enum class McpFailureSource {
    LOAD,
    TOGGLE,
}

@Immutable
data class BotStopTarget(
    val botId: String,
    val conversationId: String,
    val messageId: String,
)

fun isValidBotStopSegment(value: String): Boolean {
    val trimmed = value.trim()
    return trimmed.isNotEmpty() &&
        trimmed == value &&
        trimmed != "." &&
        trimmed != ".." &&
        '/' !in trimmed &&
        '\\' !in trimmed
}

enum class BotStopPhase {
    IN_FLIGHT,
    REQUESTED,
    UNCONFIRMED;

    val isInProgress: Boolean
        get() = this == IN_FLIGHT || this == REQUESTED
}

@Immutable
data class BotStopState(
    val target: BotStopTarget,
    val phase: BotStopPhase,
    val error: String? = null,
)

@Immutable
data class BotLiveUiState(
    val bot: BotSummary? = null,
    val streamState: AgUiStreamState = AgUiStreamState(),
    val genUiBlocks: ImmutableList<GenUiGateResult> = persistentListOf(),
    val genUiHold: GenUiHold = GenUiHold(),
    val isLiveAttached: Boolean = false,
    val conversationId: String? = null,
    val chatMessages: ImmutableList<BotChatMessage> = persistentListOf(),
    val isLoadingHistory: Boolean = false,
    val historyError: String? = null,
    val isHistoryForbidden: Boolean = false,
    val mcpInstalls: ImmutableList<McpInstallSummary> = persistentListOf(),
    val mcpBusyInstallIds: Set<String> = emptySet(),
    val mcpError: String? = null,
    val mcpErrorSource: McpFailureSource? = null,
    val mcpPreviewServers: ImmutableList<McpPreviewServer> = persistentListOf(),
    val browserCapability: BotBrowserCapabilityState = BotBrowserCapabilityState(),
    val routines: ImmutableList<BotRoutineSummary> = persistentListOf(),
    val workflows: ImmutableList<WorkflowRunSummary> = persistentListOf(),
    val integrations: ImmutableList<BotIntegrationSummary> = persistentListOf(),
    val automations: ImmutableList<BotAutomationSummary> = persistentListOf(),
    val busyRoutineIds: ImmutableSet<String> = persistentSetOf(),
    val isSavingRoutine: Boolean = false,
    val routineErrorRoutineId: String? = null,
    val routineErrorMessage: String? = null,
    val routineErrorSeq: Int = 0,
    val busyWorkflowRunIds: ImmutableSet<String> = persistentSetOf(),
    val isTogglingBotState: Boolean = false,
    val isDeletingBot: Boolean = false,
    val isResolvingBrowserWall: Boolean = false,
    val dismissedWallKeys: ImmutableSet<String> = persistentSetOf(),
    val detailError: String? = null,
    val activeStopTarget: BotStopTarget? = null,
    val conversationStop: BotStopState? = null,
    val historyEpoch: Int = 0,
) {
    val hasPendingReply: Boolean
        get() = chatMessages.any { it.role == BotChatRole.ASSISTANT && it.isStillBeingWritten }
}

val BotChatMessage.isStillBeingWritten: Boolean
    get() = phase.isActiveProgress || (!phase.isFinal && isFinal == false)

@Immutable
data class BotHistoryRequestBinding(
    val botId: String?,
    val conversationId: String?,
)

@Stable
sealed interface BotLiveUiIntent {
    @Immutable data class BotLoaded(val bot: BotSummary) : BotLiveUiIntent
    @Immutable data class StreamUpdated(val signal: AgUiStreamSignal) : BotLiveUiIntent
    @Immutable data class GenUiEvaluated(val results: List<GenUiGateResult>) : BotLiveUiIntent
    @Immutable data class GenUiHoldChanged(val hold: GenUiHold) : BotLiveUiIntent
    @Immutable data class GenUiRecovered(val blockIds: Set<String>) : BotLiveUiIntent
    @Immutable data object HistoryLoading : BotLiveUiIntent
    @Immutable data class HistoryLoaded(
        val conversationId: String?,
        val messages: List<BotChatMessage>,
        val replaceConversation: Boolean = false,
        val request: BotHistoryRequestBinding? = null,
    ) : BotLiveUiIntent
    @Immutable data class HistoryFailed(
        val message: String,
        val isForbidden: Boolean = false,
    ) : BotLiveUiIntent
    @Immutable data class ChatMessagesAppended(
        val conversationId: String?,
        val appended: List<BotChatMessage>,
    ) : BotLiveUiIntent
    @Immutable data class McpInstallsLoaded(val installs: List<McpInstallSummary>) : BotLiveUiIntent
    @Immutable data class McpToggleStarted(val installId: String) : BotLiveUiIntent
    @Immutable data class McpToggled(val install: McpInstallSummary) : BotLiveUiIntent
    @Immutable data class McpLoadFailed(val message: String) : BotLiveUiIntent
    @Immutable data class McpToggleFailed(val message: String, val installId: String? = null) : BotLiveUiIntent
    @Immutable data class McpPreviewLoaded(val servers: List<McpPreviewServer>) : BotLiveUiIntent
    @Immutable data class DetailLoaded(
        val bot: BotSummary,
        val browserCapability: BotBrowserCapabilityState,
        val routines: List<BotRoutineSummary>,
        val workflows: List<WorkflowRunSummary>,
        val integrations: List<BotIntegrationSummary> = emptyList(),
        val automations: List<BotAutomationSummary> = emptyList(),
    ) : BotLiveUiIntent
    @Immutable data class DetailFailed(val message: String) : BotLiveUiIntent
    @Immutable data object BotStateToggleStarted : BotLiveUiIntent
    @Immutable data class BotStateToggled(val bot: BotSummary) : BotLiveUiIntent
    @Immutable data class BotStateToggleFailed(val message: String) : BotLiveUiIntent
    @Immutable data class RoutineToggleStarted(val routineId: String) : BotLiveUiIntent
    @Immutable data class RoutineToggled(val updated: BotRoutineSummary) : BotLiveUiIntent
    @Immutable data class RoutineActionFinished(val routineId: String) : BotLiveUiIntent
    @Immutable data object RoutineSaveStarted : BotLiveUiIntent
    @Immutable data object RoutineSaveFinished : BotLiveUiIntent
    @Immutable data class RoutineSaveFailed(val message: String) : BotLiveUiIntent
    @Immutable data class RoutineToggleFailed(val routineId: String, val message: String) : BotLiveUiIntent
    @Immutable data class WorkflowActionStarted(val workflowRunId: String) : BotLiveUiIntent
    @Immutable data class WorkflowUpdated(val updated: WorkflowRunSummary) : BotLiveUiIntent
    @Immutable data class WorkflowStepsLoaded(val updated: WorkflowRunSummary) : BotLiveUiIntent
    @Immutable data class WorkflowActionFailed(val workflowRunId: String, val message: String) : BotLiveUiIntent
    @Immutable data object BrowserWallResolveStarted : BotLiveUiIntent
    @Immutable data class BrowserWallResolved(val wallKey: String) : BotLiveUiIntent
    @Immutable data class BrowserWallResolveFailed(val message: String) : BotLiveUiIntent
    @Immutable data class ProgressEventReceived(val event: AgUiEvent) : BotLiveUiIntent
    @Immutable data class TerminalTurnRecorded(val turnId: String) : BotLiveUiIntent
    @Immutable data class TerminalMessageRecorded(
        val messageId: String,
        val conversationId: String? = null,
    ) : BotLiveUiIntent
    @Immutable data object BotDeleteStarted : BotLiveUiIntent
    @Immutable data object BotDeleted : BotLiveUiIntent
    @Immutable data class BotDeleteFailed(val message: String) : BotLiveUiIntent
}

@Stable
sealed interface BotLiveUiEffect {
    @Immutable data class OpenApprovalInbox(val approvalId: String) : BotLiveUiEffect
}

object BotLiveReducer : MviReducer<BotLiveUiState, BotLiveUiIntent, BotLiveUiEffect> {
    override fun reduce(state: BotLiveUiState, intent: BotLiveUiIntent): Reduction<BotLiveUiState, BotLiveUiEffect> =
        when (intent) {
            is BotLiveUiIntent.BotLoaded -> Reduction(state.copy(bot = intent.bot))
            is BotLiveUiIntent.StreamUpdated -> {
                val stream = when (val signal = intent.signal) {
                    is AgUiStreamSignal.ConnectionChanged -> state.streamState.copy(connectionStatus = signal.status)
                    is AgUiStreamSignal.EventReceived -> AgUiStateReducer.reduce(state.streamState, signal.event)
                    is AgUiStreamSignal.StreamError -> state.streamState.copy(
                        connectionStatus = if (signal.willRetry) AgUiConnectionStatus.RECONNECTING else AgUiConnectionStatus.FAILED,
                    )
                    AgUiStreamSignal.GenUiAmbiguous -> state.streamState
                }
                Reduction(state.copy(streamState = stream, isLiveAttached = true))
            }
            is BotLiveUiIntent.GenUiEvaluated -> Reduction(
                state.copy(genUiBlocks = intent.results.toImmutableList()),
            )
            is BotLiveUiIntent.GenUiHoldChanged -> Reduction(state.copy(genUiHold = intent.hold))
            is BotLiveUiIntent.GenUiRecovered -> reduceGenUiRecovered(state, intent.blockIds)
            BotLiveUiIntent.HistoryLoading -> Reduction(
                state.copy(isLoadingHistory = true, historyError = null),
            )
            is BotLiveUiIntent.HistoryLoaded -> reduceHistoryLoaded(state, intent)
            is BotLiveUiIntent.HistoryFailed -> Reduction(
                state.copy(
                    isLoadingHistory = false,
                    historyError = intent.message,
                    isHistoryForbidden = state.isHistoryForbidden || intent.isForbidden,
                ),
            )
            is BotLiveUiIntent.ChatMessagesAppended -> reduceChatMessagesAppended(state, intent)
            is BotLiveUiIntent.McpInstallsLoaded -> Reduction(
                state.copy(
                    mcpInstalls = intent.installs.toImmutableList(),
                    mcpError = null,
                    mcpErrorSource = null,
                ),
            )
            is BotLiveUiIntent.McpToggleStarted -> Reduction(
                state.copy(
                    mcpBusyInstallIds = state.mcpBusyInstallIds + intent.installId,
                    mcpError = null,
                    mcpErrorSource = null,
                ),
            )
            is BotLiveUiIntent.McpToggled -> Reduction(
                state.copy(
                    mcpBusyInstallIds = state.mcpBusyInstallIds - intent.install.installId,
                    mcpInstalls = state.mcpInstalls
                        .map { if (it.installId == intent.install.installId) intent.install else it }
                        .toImmutableList(),
                    mcpError = null,
                    mcpErrorSource = null,
                ),
            )
            is BotLiveUiIntent.McpLoadFailed -> Reduction(
                state.copy(
                    mcpError = intent.message,
                    mcpErrorSource = McpFailureSource.LOAD,
                ),
            )
            is BotLiveUiIntent.McpToggleFailed -> Reduction(
                state.copy(
                    mcpBusyInstallIds = if (intent.installId != null) {
                        state.mcpBusyInstallIds - intent.installId
                    } else {
                        emptySet()
                    },
                    mcpError = intent.message,
                    mcpErrorSource = McpFailureSource.TOGGLE,
                ),
            )
            is BotLiveUiIntent.McpPreviewLoaded -> Reduction(
                state.copy(mcpPreviewServers = intent.servers.toImmutableList()),
            )
            is BotLiveUiIntent.DetailLoaded -> Reduction(
                state.copy(
                    bot = intent.bot,
                    browserCapability = intent.browserCapability,
                    routines = intent.routines.toImmutableList(),
                    workflows = intent.workflows.toImmutableList(),
                    integrations = intent.integrations.toImmutableList(),
                    automations = intent.automations.toImmutableList(),
                    detailError = null,
                ),
            )
            is BotLiveUiIntent.DetailFailed -> Reduction(state.copy(detailError = intent.message))
            BotLiveUiIntent.BotStateToggleStarted -> Reduction(state.copy(isTogglingBotState = true))
            is BotLiveUiIntent.BotStateToggled -> Reduction(
                state.copy(
                    bot = intent.bot.copy(browserCapability = state.browserCapability),
                    isTogglingBotState = false,
                ),
            )
            is BotLiveUiIntent.BotStateToggleFailed -> Reduction(
                state.copy(isTogglingBotState = false, detailError = intent.message),
            )
            is BotLiveUiIntent.RoutineToggleStarted -> Reduction(
                state.copy(busyRoutineIds = (state.busyRoutineIds + intent.routineId).toImmutableSet()),
            )
            is BotLiveUiIntent.RoutineToggled -> Reduction(
                state.copy(
                    busyRoutineIds = (state.busyRoutineIds - intent.updated.routineId).toImmutableSet(),
                    routines = state.routines.map { current ->
                        if (current.routineId == intent.updated.routineId) {
                            current.copy(
                                paused = intent.updated.paused,
                                state = intent.updated.state,
                            )
                        } else {
                            current
                        }
                    }.toImmutableList(),
                ),
            )
            is BotLiveUiIntent.RoutineActionFinished -> Reduction(
                state.copy(busyRoutineIds = (state.busyRoutineIds - intent.routineId).toImmutableSet()),
            )
            is BotLiveUiIntent.RoutineSaveStarted -> Reduction(
                state.copy(
                    isSavingRoutine = true,
                    routineErrorMessage = null,
                ),
            )
            is BotLiveUiIntent.RoutineSaveFinished -> Reduction(
                state.copy(
                    isSavingRoutine = false,
                    routineErrorMessage = null,
                ),
            )
            is BotLiveUiIntent.RoutineSaveFailed -> Reduction(
                state.copy(
                    isSavingRoutine = false,
                    routineErrorRoutineId = null,
                    routineErrorMessage = intent.message,
                    routineErrorSeq = state.routineErrorSeq + 1,
                ),
            )
            is BotLiveUiIntent.RoutineToggleFailed -> Reduction(
                state.copy(
                    busyRoutineIds = (state.busyRoutineIds - intent.routineId).toImmutableSet(),
                    detailError = intent.message,
                    routineErrorRoutineId = intent.routineId,
                    routineErrorMessage = intent.message,
                    routineErrorSeq = state.routineErrorSeq + 1,
                ),
            )
            is BotLiveUiIntent.WorkflowActionStarted -> Reduction(
                state.copy(busyWorkflowRunIds = (state.busyWorkflowRunIds + intent.workflowRunId).toImmutableSet()),
            )
            is BotLiveUiIntent.WorkflowUpdated -> Reduction(
                state.copy(
                    busyWorkflowRunIds = (state.busyWorkflowRunIds - intent.updated.workflowRunId).toImmutableSet(),
                    workflows = state.workflows.map { current ->
                        if (current.workflowRunId == intent.updated.workflowRunId) {
                            intent.updated.copy(name = intent.updated.name.ifBlank { current.name })
                        } else {
                            current
                        }
                    }.toImmutableList(),
                ),
            )
            is BotLiveUiIntent.WorkflowStepsLoaded -> Reduction(
                state.copy(
                    workflows = state.workflows.map { current ->
                        if (current.workflowRunId == intent.updated.workflowRunId) {
                            intent.updated.copy(name = intent.updated.name.ifBlank { current.name })
                        } else {
                            current
                        }
                    }.toImmutableList(),
                ),
            )
            is BotLiveUiIntent.WorkflowActionFailed -> Reduction(
                state.copy(
                    busyWorkflowRunIds = (state.busyWorkflowRunIds - intent.workflowRunId).toImmutableSet(),
                    detailError = intent.message,
                ),
            )
            BotLiveUiIntent.BrowserWallResolveStarted -> Reduction(state.copy(isResolvingBrowserWall = true))
            is BotLiveUiIntent.BrowserWallResolved -> Reduction(
                state.copy(
                    isResolvingBrowserWall = false,
                    dismissedWallKeys = (state.dismissedWallKeys + intent.wallKey).toImmutableSet(),
                ),
            )
            is BotLiveUiIntent.BrowserWallResolveFailed -> Reduction(
                state.copy(isResolvingBrowserWall = false, detailError = intent.message),
            )
            is BotLiveUiIntent.ProgressEventReceived -> Reduction(
                state.copy(streamState = AgUiStateReducer.reduce(state.streamState, intent.event)),
            )
            is BotLiveUiIntent.TerminalTurnRecorded -> Reduction(
                state.copy(streamState = AgUiStateReducer.recordTerminalTurn(state.streamState, intent.turnId)),
            )
            is BotLiveUiIntent.TerminalMessageRecorded -> {
                val incomingConv = intent.conversationId?.trim()
                val activeConv = state.conversationId?.trim()?.takeIf { it.isNotEmpty() }
                if (incomingConv != null && (incomingConv.isEmpty() || (activeConv != null && incomingConv != activeConv))) {
                    Reduction(state)
                } else {
                    Reduction(
                        state.copy(streamState = AgUiStateReducer.recordTerminalMessage(state.streamState, intent.messageId)),
                    )
                }
            }
            BotLiveUiIntent.BotDeleteStarted -> Reduction(state.copy(isDeletingBot = true, detailError = null))
            BotLiveUiIntent.BotDeleted -> Reduction(state.copy(bot = null, isDeletingBot = false, detailError = null))
            is BotLiveUiIntent.BotDeleteFailed -> Reduction(
                state.copy(isDeletingBot = false, detailError = intent.message),
            )
        }

    private fun reduceGenUiRecovered(
        state: BotLiveUiState,
        blockIds: Set<String>,
    ): Reduction<BotLiveUiState, BotLiveUiEffect> {
        val activities = state.streamState.activities.filterNot { (messageId, activity) ->
            A2UiRawJson.isGenUiActivity(activity.activityType) &&
                GenUiActivityMapper.boundBlockId(messageId, activity) in blockIds
        }
        val cards = state.genUiBlocks.filterNot { card ->
            val isFinished = card is GenUiGateResult.Allowed && !card.isOpen
            !isFinished && GenUiActivityMapper.cardKey(card) in blockIds
        }
        return Reduction(
            state.copy(
                streamState = state.streamState.copy(activities = activities.toImmutableMap()),
                genUiBlocks = cards.toImmutableList(),
            ),
        )
    }

    private fun reduceHistoryLoaded(
        state: BotLiveUiState,
        intent: BotLiveUiIntent.HistoryLoaded,
    ): Reduction<BotLiveUiState, BotLiveUiEffect> {
        val activeBotId = state.bot?.botId?.trim()?.takeIf { it.isNotEmpty() }
        val activeConvId = state.conversationId?.trim()?.takeIf { it.isNotEmpty() }
        val respConvId = intent.conversationId?.trim()?.takeIf { it.isNotEmpty() }
        val request = intent.request
        if (request == null && intent.replaceConversation && respConvId == null && intent.messages.isEmpty()) {
            return Reduction(
                state.copy(
                    conversationId = null,
                    chatMessages = persistentListOf(),
                    isLoadingHistory = false,
                    historyError = null,
                    isHistoryForbidden = false,
                ),
            )
        }
        val targetConvId = if (request != null) {
            resolveBotHistoryTarget(
                activeBotId = activeBotId,
                activeConversationId = activeConvId,
                requestedBotId = request.botId,
                requestedConversationId = request.conversationId,
                responseConversationId = respConvId,
            )
        } else if (intent.replaceConversation) {
            respConvId
        } else if (activeConvId != null) {
            if (respConvId == null || respConvId == activeConvId) activeConvId else null
        } else {
            respConvId
        }

        if (targetConvId == null) {
            val requestMatchesCurrent = if (request != null) {
                val reqBot = request.botId?.trim()?.takeIf { it.isNotEmpty() }
                val reqConv = request.conversationId?.trim()?.takeIf { it.isNotEmpty() }
                reqBot == activeBotId && reqConv == activeConvId && activeConvId == null && respConvId == null
            } else {
                activeConvId == null && respConvId == null
            }
            return if (requestMatchesCurrent) {
                Reduction(state.copy(isLoadingHistory = false, historyError = null, isHistoryForbidden = false))
            } else {
                Reduction(state)
            }
        }

        val scopedIncoming = filterMessagesForConversation(intent.messages, targetConvId)
        val existingScoped = if (intent.replaceConversation) {
            emptyList()
        } else {
            filterMessagesForConversation(state.chatMessages, targetConvId)
        }
        val nextMessages = mergeChatMessages(existingScoped, scopedIncoming)
        val nextStreamState = releaseFinalizedStreams(state.streamState, targetConvId, nextMessages)
        return Reduction(
            state.copy(
                conversationId = targetConvId,
                chatMessages = nextMessages,
                streamState = nextStreamState,
                isLoadingHistory = false,
                historyError = null,
                isHistoryForbidden = false,
            ),
        )
    }

    private fun reduceChatMessagesAppended(
        state: BotLiveUiState,
        intent: BotLiveUiIntent.ChatMessagesAppended,
    ): Reduction<BotLiveUiState, BotLiveUiEffect> {
        val activeConvId = state.conversationId?.trim()?.takeIf { it.isNotEmpty() }
        val incomingConvId = intent.conversationId?.trim()?.takeIf { it.isNotEmpty() }
        val targetConvId = incomingConvId ?: activeConvId
            ?: return Reduction(state.copy(historyError = null))
        val conversationChanged = activeConvId != null && targetConvId != activeConvId
        val existingScoped = if (conversationChanged) {
            emptyList()
        } else {
            filterMessagesForConversation(state.chatMessages, targetConvId)
        }
        val scopedAppended = filterMessagesForConversation(intent.appended, targetConvId)
        val nextMessages = mergeChatMessages(existingScoped, scopedAppended)
        val nextStreamState = releaseFinalizedStreams(state.streamState, targetConvId, nextMessages)
        return Reduction(
            state.copy(
                conversationId = targetConvId,
                chatMessages = nextMessages,
                streamState = nextStreamState,
                historyError = null,
            ),
        )
    }

    private fun releaseFinalizedStreams(
        streamState: AgUiStreamState,
        conversationId: String,
        mergedMessages: List<BotChatMessage>,
    ): AgUiStreamState {
        var next = streamState
        for (message in mergedMessages) {
            if (message.role == BotChatRole.ASSISTANT &&
                shouldReleaseBotStream(message.messageId, conversationId, mergedMessages)
            ) {
                next = AgUiStateReducer.recordTerminalMessage(next, message.messageId)
            }
        }
        return next
    }

    private fun mergeChatMessages(
        existing: List<BotChatMessage>,
        incoming: List<BotChatMessage>,
    ): ImmutableList<BotChatMessage> {
        val byId = LinkedHashMap<String, BotChatMessage>()
        existing.forEach { byId[it.messageId] = it }
        incoming.forEach { candidate ->
            byId[candidate.messageId] = pickBotChatMessage(byId[candidate.messageId], candidate)
        }
        return byId.values
            .sortedWith(compareBy<BotChatMessage> { it.seq }.thenBy { it.createdAtEpochMs })
            .toImmutableList()
    }
}

fun resolveBotHistoryTarget(
    activeBotId: String?,
    activeConversationId: String?,
    requestedBotId: String?,
    requestedConversationId: String?,
    responseConversationId: String?,
): String? {
    val activeBot = activeBotId?.trim()?.takeIf { it.isNotEmpty() } ?: return null
    val reqBot = requestedBotId?.trim()?.takeIf { it.isNotEmpty() } ?: return null
    if (reqBot != activeBot) return null
    val activeConv = activeConversationId?.trim()?.takeIf { it.isNotEmpty() }
    val reqConv = requestedConversationId?.trim()?.takeIf { it.isNotEmpty() }
    if (reqConv != activeConv) return null
    val respConv = responseConversationId?.trim()?.takeIf { it.isNotEmpty() }
    if (reqConv != null) {
        return if (respConv == null || respConv == reqConv) reqConv else null
    }
    return respConv
}

fun filterMessagesForConversation(
    messages: List<BotChatMessage>,
    activeConversationId: String?,
): List<BotChatMessage> {
    val target = activeConversationId?.trim()?.takeIf { it.isNotEmpty() } ?: return emptyList()
    return messages.filter { message ->
        val messageConv = message.conversationId.trim()
        messageConv.isNotEmpty() && messageConv == target
    }
}

fun pickBotChatMessage(
    local: BotChatMessage?,
    incoming: BotChatMessage,
): BotChatMessage {
    if (local == null) return incoming
    val localRevision = local.contentRevision ?: 0L
    val incomingRevision = incoming.contentRevision ?: 0L
    val winner = when {
        incomingRevision != localRevision -> if (incomingRevision > localRevision) incoming else local
        local.phase.isFinal && !incoming.phase.isFinal -> local
        else -> incoming
    }
    if (winner === incoming && incoming.toolEvents.isEmpty() && local.toolEvents.isNotEmpty()) {
        return incoming.copy(toolEvents = local.toolEvents)
    }
    return winner
}

fun shouldReleaseBotStream(
    streamMessageId: String,
    streamConversationId: String,
    mergedMessages: List<BotChatMessage>,
    terminalEvent: DeskRealtimeEvent.BotChatMessageTerminal? = null,
): Boolean {
    val targetMessageId = streamMessageId.trim()
    val targetConversationId = streamConversationId.trim()
    if (targetMessageId.isEmpty() || targetConversationId.isEmpty()) return false
    if (terminalEvent != null &&
        terminalEvent.phase.isFinal &&
        terminalEvent.messageId.trim() == targetMessageId &&
        terminalEvent.conversationId.trim() == targetConversationId
    ) {
        return true
    }
    val row = mergedMessages.firstOrNull { it.messageId == targetMessageId } ?: return false
    return row.conversationId.trim() == targetConversationId && row.phase.isFinal
}

data class PendingPairingConfirmation(
    val rawPayload: String,
    val payload: PairingPayload,
    val existingProfile: HostProfile? = null,
    val activeProfile: HostProfile? = null,
) {
    val willOverwriteExistingProfile: Boolean
        get() = existingProfile != null

    val willSwitchActiveHost: Boolean
        get() = activeProfile != null && activeProfile.baseUrl != payload.primaryBaseUrl

    /** `af-pair-sas-v1` comparison code (`9ED — CA4`) derived from the QR facts the desktop also used. */
    val comparisonCode: String?
        get() {
            val env = payload.environmentId?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            if (!payload.isExchangeCode) return null
            return PairingSas.verificationCode(
                code = payload.pairingCodeOrToken,
                host = payload.sasHost ?: payload.primaryBaseUrl,
                environmentId = env,
                scope = payload.scope,
            )
        }
}

enum class PairingStep(val indexLabel: String?) {
    /** QR / link / pasted payload not read yet. */
    ENTRY(null),
    HOST_CONFIRM("1 / 4"),
    QR_SUMMARY("2 / 4"),
    SCOPE("3 / 4"),
    REGISTERING("3 / 4"),
    PERMISSIONS("4 / 4"),
    DONE(null),
    FAILED(null),
}

/** [retryPayload] is set only when the same QR can be sent again safely: the exchange never reached the host and the QR is still valid. */
data class PairingFailure(
    val reason: PairingFailureReason,
    val detail: String,
    val retryPayload: PairingPayload? = null,
) {
    companion object {
        private val reasonsThatNeedNewQr = setOf(
            PairingFailureReason.TICKET_EXPIRED,
            PairingFailureReason.CODE_REJECTED,
            PairingFailureReason.CODE_MISMATCH,
            PairingFailureReason.ENVIRONMENT_MISMATCH,
        )

        fun from(error: Throwable, payload: PairingPayload): PairingFailure {
            if (error !is PairingFailedException) {
                return PairingFailure(PairingFailureReason.OTHER, error.message ?: "페어링에 실패했습니다")
            }
            val canResendSameQr = !error.exchangeRequestSent && error.reason !in reasonsThatNeedNewQr
            return PairingFailure(
                reason = error.reason,
                detail = error.message.orEmpty(),
                retryPayload = payload.takeIf { canResendSameQr },
            )
        }
    }
}

data class PairingFailureCopy(val title: String, val body: String) {
    companion object {
        fun of(failure: PairingFailure): PairingFailureCopy = when (failure.reason) {
            PairingFailureReason.HOST_NOT_FOUND -> PairingFailureCopy(
                "Mac의 Tailscale 주소를 찾을 수 없어요",
                "휴대폰에서 Tailscale VPN을 켜고 Tailscale 앱에서 MagicDNS(Tailscale DNS 사용)가 켜져 있는지 확인한 뒤 다시 연결해 주세요.",
            )
            PairingFailureReason.NOT_ON_TAILNET -> PairingFailureCopy(
                "Mac에 연결할 수 없어요",
                "휴대폰이 Mac과 같은 Tailnet에 있어야 해요. Tailscale VPN을 켠 뒤 다시 연결해 주세요.",
            )
            PairingFailureReason.TLS_FAILED -> PairingFailureCopy(
                "보안 연결을 만들지 못했어요",
                "Mac의 HTTPS 인증서를 확인하지 못했어요. 데스크톱에서 Tailscale Serve가 켜져 있는지 확인해 주세요.",
            )
            PairingFailureReason.TIMED_OUT -> PairingFailureCopy(
                "Mac이 응답하지 않아요",
                "Mac이 켜져 있고 잠자기 상태가 아닌지, 휴대폰의 Tailscale VPN이 켜져 있는지 확인해 주세요.",
            )
            PairingFailureReason.CODE_REJECTED -> PairingFailureCopy(
                "연결 코드가 만료됐거나 이미 사용됐어요",
                "데스크톱에서 새 QR을 띄운 뒤 다시 읽어 주세요.",
            )
            PairingFailureReason.TICKET_EXPIRED -> PairingFailureCopy(
                "QR 유효 시간이 지났어요",
                "데스크톱에서 새 QR을 띄운 뒤 다시 읽어 주세요.",
            )
            PairingFailureReason.CODE_MISMATCH -> PairingFailureCopy(
                "코드가 달라 연결을 중단했어요",
                "다른 기기가 같은 QR을 읽었을 수 있어요. 데스크톱에서 새 QR을 띄워 처음부터 다시 시작해 주세요.",
            )
            PairingFailureReason.ENVIRONMENT_MISMATCH -> PairingFailureCopy(
                "QR과 호스트의 환경이 달라 연결을 중단했어요",
                "QR 코드의 환경 정보와 응답한 호스트가 일치하지 않아 연결 코드를 보내지 않았습니다. 데스크톱에서 새 QR을 띄운 뒤 다시 읽어 주세요.",
            )
            PairingFailureReason.RESPONSE_LOST -> PairingFailureCopy(
                "Mac의 응답을 받지 못했어요",
                "연결 요청은 보냈지만 응답이 끊겼어요. 이미 사용된 코드일 수 있으니 데스크톱에서 새 QR을 띄워 다시 읽어 주세요.",
            )
            PairingFailureReason.SERVER_REJECTED -> PairingFailureCopy(
                "Mac이 연결을 거절했어요",
                failure.detail.ifBlank { "데스크톱에서 모바일 연결 설정을 확인해 주세요." },
            )
            PairingFailureReason.OTHER -> PairingFailureCopy(
                "연결하지 못했어요",
                failure.detail.ifBlank { "잠시 뒤 다시 시도해 주세요." },
            )
        }
    }
}

object PairingExpiryLabel {
    fun of(expiresAtEpochMs: Long?, nowMs: Long): String {
        if (expiresAtEpochMs == null) return "1회용 QR"
        val remainingSeconds = ((expiresAtEpochMs - nowMs) + 999L) / 1000L
        if (remainingSeconds <= 0L) return "QR 유효 시간이 지났어요"
        return "QR 유효 시간 ${remainingSeconds}초 남음"
    }
}

data class ConnectionUiState(
    val profiles: List<HostProfile> = emptyList(),
    val activeProfile: HostProfile? = null,
    val vpnState: VpnTransportState = VpnTransportState(),
    val manualHostInput: String = "",
    val manualNameInput: String = "",
    val manualTokenInput: String = "",
    val pairingInput: String = "",
    val pendingPairingConfirmation: PendingPairingConfirmation? = null,
    val hostPreview: HostPreview? = null,
    val pairingStep: PairingStep = PairingStep.ENTRY,
    val pairingFailure: PairingFailure? = null,
    val inFlightPayload: PairingPayload? = null,
    val lastProbe: HostProbeResult? = null,
    val lastProbeHostUrl: String? = null,
    val isBusy: Boolean = false,
    val statusMessage: String? = null,
    val errorMessage: String? = null,
    val hasLoadedProfiles: Boolean = false,
) {
    fun isHostReachable(baseUrl: String?): Boolean =
        baseUrl != null && lastProbeHostUrl == baseUrl && lastProbe?.reachable == true

    fun probedServerVersion(baseUrl: String?): String? =
        if (baseUrl != null && lastProbeHostUrl == baseUrl) {
            lastProbe?.serverVersion?.takeIf { it.isNotBlank() }
        } else {
            null
        }
}

object FirstRunPairingPolicy {
    fun shouldAutoPresent(
        hasLoadedProfiles: Boolean,
        profilesIsEmpty: Boolean,
        hasActiveProfile: Boolean,
        hasEverRegistered: Boolean,
        hasSkippedFirstRun: Boolean,
        hasEvaluatedThisLaunch: Boolean,
        hasPendingDeepLink: Boolean,
        isPairingOpen: Boolean,
    ): Boolean = hasLoadedProfiles &&
        profilesIsEmpty &&
        !hasActiveProfile &&
        !hasEverRegistered &&
        !hasSkippedFirstRun &&
        !hasEvaluatedThisLaunch &&
        !hasPendingDeepLink &&
        !isPairingOpen
}

sealed interface ConnectionUiIntent {
    data class ProfilesUpdated(
        val profiles: List<HostProfile>,
        val active: HostProfile?,
        val vpn: VpnTransportState,
        val loaded: Boolean = true,
    ) : ConnectionUiIntent
    data class UpdateManualHost(val value: String) : ConnectionUiIntent
    data class UpdateManualName(val value: String) : ConnectionUiIntent
    data class UpdateManualToken(val value: String) : ConnectionUiIntent
    data class UpdatePairingInput(val value: String) : ConnectionUiIntent
    data object ClearPairingError : ConnectionUiIntent
    data class IncomingPairingDeepLink(val rawPayload: String) : ConnectionUiIntent
    data object ConfirmQrSummary : ConnectionUiIntent
    data class HostPreviewLoaded(val preview: HostPreview) : ConnectionUiIntent
    data object CodesMatch : ConnectionUiIntent
    data object CodesDiffer : ConnectionUiIntent
    data object ConfirmPendingPairing : ConnectionUiIntent
    data class StartPairing(val payload: PairingPayload) : ConnectionUiIntent
    data class RetryPairing(val nowMs: Long) : ConnectionUiIntent
    data object DismissPendingPairing : ConnectionUiIntent
    data class PairingFailed(val failure: PairingFailure) : ConnectionUiIntent
    data object PairingSucceeded : ConnectionUiIntent
    data object FinishPairing : ConnectionUiIntent
    data object RestartPairing : ConnectionUiIntent
    data object BeginWork : ConnectionUiIntent
    data class ProbeCompleted(val result: HostProbeResult, val hostUrl: String? = null) : ConnectionUiIntent
    data class ClearFailedProbe(val hostUrl: String) : ConnectionUiIntent
    data class OperationSucceeded(val message: String) : ConnectionUiIntent
    data class OperationFailed(val message: String) : ConnectionUiIntent
}

sealed interface ConnectionUiEffect {
    data class Notify(val message: String, val isError: Boolean = false) : ConnectionUiEffect
    data class ExecutePairing(val payload: PairingPayload) : ConnectionUiEffect
}

object ConnectionReducer : MviReducer<ConnectionUiState, ConnectionUiIntent, ConnectionUiEffect> {
    override fun reduce(
        state: ConnectionUiState,
        intent: ConnectionUiIntent,
    ): Reduction<ConnectionUiState, ConnectionUiEffect> =
        when (intent) {
            is ConnectionUiIntent.ProfilesUpdated -> Reduction(
                state.copy(
                    profiles = intent.profiles,
                    activeProfile = intent.active,
                    vpnState = intent.vpn,
                    hasLoadedProfiles = intent.loaded,
                ),
            )
            is ConnectionUiIntent.UpdateManualHost -> Reduction(state.copy(manualHostInput = intent.value, errorMessage = null))
            is ConnectionUiIntent.UpdateManualName -> Reduction(state.copy(manualNameInput = intent.value))
            is ConnectionUiIntent.UpdateManualToken -> Reduction(state.copy(manualTokenInput = intent.value, errorMessage = null))
            is ConnectionUiIntent.UpdatePairingInput -> Reduction(state.copy(pairingInput = intent.value, errorMessage = null))
            ConnectionUiIntent.ClearPairingError -> Reduction(state.copy(errorMessage = null))
            is ConnectionUiIntent.IncomingPairingDeepLink -> {
                when (val parsed = PairingUriParser.parse(intent.rawPayload)) {
                    is PairingParseResult.Failure -> {
                        val nextState = if (state.inFlightPayload != null) {
                            state
                        } else {
                            state.copy(
                                isBusy = false,
                                pendingPairingConfirmation = null,
                                pairingFailure = null,
                                hostPreview = null,
                                pairingStep = PairingStep.ENTRY,
                                errorMessage = parsed.reason,
                                statusMessage = null,
                            )
                        }
                        Reduction(
                            nextState,
                            listOf(ConnectionUiEffect.Notify(parsed.reason, isError = true)),
                        )
                    }
                    is PairingParseResult.Success -> {
                        val payload = parsed.payload
                        val hostName = payload.primaryBaseUrl.substringAfter("://").substringBefore("/")
                        val derivedId = "pair-${hostName.replace(":", "-").replace(".", "-")}"
                        val existing = state.profiles.firstOrNull { profile ->
                            profile.id == derivedId ||
                                profile.baseUrl == payload.primaryBaseUrl ||
                                (!payload.environmentId.isNullOrBlank() && profile.environmentId == payload.environmentId)
                        }
                        Reduction(
                            state.copy(
                                pairingInput = intent.rawPayload,
                                pendingPairingConfirmation = PendingPairingConfirmation(
                                    rawPayload = intent.rawPayload,
                                    payload = payload,
                                    existingProfile = existing,
                                    activeProfile = state.activeProfile,
                                ),
                                pairingStep = PairingStep.HOST_CONFIRM,
                                hostPreview = null,
                                pairingFailure = null,
                                errorMessage = null,
                                statusMessage = null,
                            ),
                        )
                    }
                }
            }
            ConnectionUiIntent.ConfirmQrSummary ->
                if (state.pendingPairingConfirmation == null) Reduction(state) else Reduction(state.copy(pairingStep = PairingStep.SCOPE))
            is ConnectionUiIntent.HostPreviewLoaded -> Reduction(state.copy(hostPreview = intent.preview))
            ConnectionUiIntent.CodesMatch ->
                if (state.pendingPairingConfirmation == null) {
                    Reduction(state)
                } else {
                    Reduction(state.copy(pairingStep = PairingStep.QR_SUMMARY))
                }
            ConnectionUiIntent.CodesDiffer -> Reduction(
                state.copy(
                    pendingPairingConfirmation = null,
                    pairingStep = PairingStep.FAILED,
                    pairingFailure = PairingFailure(
                        PairingFailureReason.CODE_MISMATCH,
                        "사용자가 코드가 다르다고 확인해 연결을 중단했습니다",
                    ),
                ),
            )
            ConnectionUiIntent.ConfirmPendingPairing -> {
                val pending = state.pendingPairingConfirmation
                if (pending == null) {
                    Reduction(state)
                } else {
                    startRegistering(state, pending.payload)
                }
            }
            is ConnectionUiIntent.StartPairing -> startRegistering(state, intent.payload)
            is ConnectionUiIntent.RetryPairing -> retry(state, intent.nowMs)
            ConnectionUiIntent.DismissPendingPairing -> Reduction(
                state.copy(pendingPairingConfirmation = null, pairingStep = PairingStep.ENTRY),
            )
            is ConnectionUiIntent.PairingFailed -> Reduction(
                state.copy(
                    isBusy = false,
                    pendingPairingConfirmation = null,
                    inFlightPayload = null,
                    pairingStep = PairingStep.FAILED,
                    pairingFailure = intent.failure,
                ),
            )
            ConnectionUiIntent.PairingSucceeded -> Reduction(
                state.copy(
                    isBusy = false,
                    pairingStep = PairingStep.PERMISSIONS,
                    pairingFailure = null,
                    inFlightPayload = null,
                    pairingInput = "",
                    errorMessage = null,
                ),
            )
            ConnectionUiIntent.FinishPairing -> Reduction(state.copy(pairingStep = PairingStep.DONE))
            ConnectionUiIntent.RestartPairing -> Reduction(
                state.copy(
                    pendingPairingConfirmation = null,
                    pairingStep = PairingStep.ENTRY,
                    hostPreview = null,
                    pairingFailure = null,
                    inFlightPayload = null,
                    pairingInput = "",
                    errorMessage = null,
                ),
            )
            ConnectionUiIntent.BeginWork -> Reduction(state.copy(isBusy = true, errorMessage = null, statusMessage = null))
            is ConnectionUiIntent.ProbeCompleted -> Reduction(
                state.copy(
                    isBusy = false,
                    lastProbe = intent.result,
                    lastProbeHostUrl = intent.hostUrl ?: state.activeProfile?.baseUrl,
                    statusMessage = if (intent.result.reachable) "호스트가 응답했습니다 (${intent.result.latencyMs}ms)" else null,
                    errorMessage = if (intent.result.reachable) null else intent.result.errorMessage,
                ),
            )
            is ConnectionUiIntent.ClearFailedProbe -> Reduction(
                if (state.lastProbeHostUrl == intent.hostUrl && state.lastProbe?.reachable == false) {
                    val keepOtherError = state.errorMessage != null && state.errorMessage != state.lastProbe?.errorMessage
                    state.copy(
                        lastProbe = null,
                        lastProbeHostUrl = null,
                        errorMessage = if (keepOtherError) state.errorMessage else null,
                    )
                } else {
                    state
                },
            )
            is ConnectionUiIntent.OperationSucceeded -> Reduction(
                state.copy(
                    isBusy = false,
                    pendingPairingConfirmation = null,
                    statusMessage = intent.message,
                    errorMessage = null,
                    pairingInput = "",
                ),
                listOf(ConnectionUiEffect.Notify(intent.message, isError = false)),
            )
            is ConnectionUiIntent.OperationFailed -> Reduction(
                state.copy(
                    isBusy = false,
                    pendingPairingConfirmation = null,
                    errorMessage = intent.message,
                ),
                listOf(ConnectionUiEffect.Notify(intent.message, isError = true)),
            )
        }

    private fun startRegistering(
        state: ConnectionUiState,
        payload: PairingPayload,
    ): Reduction<ConnectionUiState, ConnectionUiEffect> = Reduction(
        state.copy(
            pendingPairingConfirmation = null,
            pairingStep = PairingStep.REGISTERING,
            pairingFailure = null,
            inFlightPayload = payload,
            isBusy = true,
            errorMessage = null,
            statusMessage = null,
        ),
        listOf(ConnectionUiEffect.ExecutePairing(payload)),
    )

    private fun retry(state: ConnectionUiState, nowMs: Long): Reduction<ConnectionUiState, ConnectionUiEffect> {
        val failure = state.pairingFailure
        val payload = failure?.retryPayload
        if (state.pairingStep != PairingStep.FAILED || payload == null) return Reduction(state)
        if (payload.isExpiredAt(nowMs)) {
            return Reduction(
                state.copy(
                    pairingFailure = PairingFailure(PairingFailureReason.TICKET_EXPIRED, "QR 유효 시간이 지났습니다"),
                ),
            )
        }
        return startRegistering(state, payload)
    }
}

data class GlobalHaltUiState(
    val estop: EstopState = EstopState(active = false),
    val releaseStepOneConfirmed: Boolean = false,
    val isSubmitting: Boolean = false,
    val errorMessage: String? = null,
)

sealed interface GlobalHaltUiIntent {
    data class SyncState(val estop: EstopState) : GlobalHaltUiIntent
    data object ConfirmReleaseStepOne : GlobalHaltUiIntent
    data object ResetReleaseFlow : GlobalHaltUiIntent
    data object SubmitStarted : GlobalHaltUiIntent
    data class SubmitFailed(val message: String) : GlobalHaltUiIntent
}

sealed interface GlobalHaltUiEffect {
    data object RequestBiometricRelease : GlobalHaltUiEffect
}

object GlobalHaltReducer : MviReducer<GlobalHaltUiState, GlobalHaltUiIntent, GlobalHaltUiEffect> {
    override fun reduce(
        state: GlobalHaltUiState,
        intent: GlobalHaltUiIntent,
    ): Reduction<GlobalHaltUiState, GlobalHaltUiEffect> =
        when (intent) {
            is GlobalHaltUiIntent.SyncState -> Reduction(
                state.copy(
                    estop = intent.estop,
                    releaseStepOneConfirmed = false,
                    isSubmitting = false,
                    errorMessage = null,
                ),
            )
            GlobalHaltUiIntent.ConfirmReleaseStepOne -> Reduction(
                state.copy(releaseStepOneConfirmed = true, errorMessage = null),
            )
            GlobalHaltUiIntent.ResetReleaseFlow -> Reduction(
                state.copy(releaseStepOneConfirmed = false, errorMessage = null),
            )
            GlobalHaltUiIntent.SubmitStarted -> Reduction(
                state.copy(isSubmitting = true, errorMessage = null),
            )
            is GlobalHaltUiIntent.SubmitFailed -> Reduction(
                state.copy(isSubmitting = false, errorMessage = intent.message),
            )
        }
}
