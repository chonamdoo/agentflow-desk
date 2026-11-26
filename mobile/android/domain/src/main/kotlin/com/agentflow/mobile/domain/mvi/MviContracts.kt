package com.agentflow.mobile.domain.mvi

import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.agui.AgUiStreamState
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.McpInstallSummary
import com.agentflow.mobile.core.model.PairingParseResult
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.PairingUriParser
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.repository.PairingFailureReason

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
)

sealed interface HomeUiIntent {
    data object Refresh : HomeUiIntent
    data class SnapshotLoaded(val snapshot: DeskSnapshot) : HomeUiIntent
    data class LoadFailed(val message: String, val authExpired: Boolean = false) : HomeUiIntent
    data class HostChanged(val host: HostProfile?, val vpn: VpnTransportState) : HomeUiIntent
    data class OpenBotLive(val botId: String) : HomeUiIntent
    data class SelectFilter(val filter: BoardFilter) : HomeUiIntent
    data object OpenGlobalHalt : HomeUiIntent
}

sealed interface HomeUiEffect {
    data class NavigateToBotLive(val botId: String) : HomeUiEffect
    data object ShowGlobalHaltSheet : HomeUiEffect
}

object HomeReducer : MviReducer<HomeUiState, HomeUiIntent, HomeUiEffect> {
    override fun reduce(state: HomeUiState, intent: HomeUiIntent): Reduction<HomeUiState, HomeUiEffect> =
        when (intent) {
            HomeUiIntent.Refresh -> Reduction(state.copy(isLoading = true, errorMessage = null))
            is HomeUiIntent.SnapshotLoaded -> Reduction(
                state.copy(isLoading = false, snapshot = intent.snapshot, errorMessage = null, authExpired = false),
            )
            is HomeUiIntent.LoadFailed -> Reduction(
                state.copy(isLoading = false, errorMessage = intent.message, authExpired = intent.authExpired),
            )
            is HomeUiIntent.HostChanged -> Reduction(
                state.copy(
                    activeHost = intent.host,
                    vpnState = intent.vpn,
                    authExpired = if (intent.host != state.activeHost) false else state.authExpired,
                ),
            )
            is HomeUiIntent.OpenBotLive -> Reduction(state, listOf(HomeUiEffect.NavigateToBotLive(intent.botId)))
            is HomeUiIntent.SelectFilter -> Reduction(state.copy(filter = intent.filter))
            HomeUiIntent.OpenGlobalHalt -> Reduction(state, listOf(HomeUiEffect.ShowGlobalHaltSheet))
        }
}

data class InboxUiState(
    val isLoading: Boolean = false,
    val approvals: List<BotApprovalItem> = emptyList(),
    val pendingApprovalIds: Set<String> = emptySet(),
    val awaitingSnapshotIds: Set<String> = emptySet(),
    val lastOutcome: ApprovalOutcome? = null,
    val rejectDraftById: Map<String, String> = emptyMap(),
    val errorMessage: String? = null,
)

sealed interface InboxUiIntent {
    data object Refresh : InboxUiIntent
    data class Loaded(val items: List<BotApprovalItem>) : InboxUiIntent
    data class LoadFailed(val message: String) : InboxUiIntent
    data class UpdateRejectDraft(val approvalId: String, val reason: String) : InboxUiIntent
    data class RequestDecision(val item: BotApprovalItem, val scope: ApprovalScopeChoice) : InboxUiIntent
    data class DecisionCompleted(val outcome: ApprovalOutcome) : InboxUiIntent
    /** The request never got an answer (network error): release the pending lock so the buttons recover. */
    data class DecisionFailed(val approvalId: String, val message: String) : InboxUiIntent
}

sealed interface InboxUiEffect {
    /** The repository runs the biometric prompt itself, only for decisions the host wants signed. */
    data class ExecuteDecision(
        val item: BotApprovalItem,
        val scope: ApprovalScopeChoice,
        val rejectionReason: String?,
    ) : InboxUiEffect
    data class ShowMessage(
        val message: String,
        val isRefusal: Boolean,
        val isError: Boolean = isRefusal,
    ) : InboxUiEffect
}

object InboxReducer : MviReducer<InboxUiState, InboxUiIntent, InboxUiEffect> {
    override fun reduce(state: InboxUiState, intent: InboxUiIntent): Reduction<InboxUiState, InboxUiEffect> =
        when (intent) {
            InboxUiIntent.Refresh -> Reduction(state.copy(isLoading = true, errorMessage = null))
            is InboxUiIntent.Loaded -> Reduction(
                state.copy(
                    isLoading = false,
                    approvals = intent.items,
                    awaitingSnapshotIds = state.awaitingSnapshotIds.intersect(intent.items.map { it.approvalId }.toSet()),
                    errorMessage = null,
                ),
            )
            is InboxUiIntent.LoadFailed -> Reduction(state.copy(isLoading = false, errorMessage = intent.message))
            is InboxUiIntent.UpdateRejectDraft -> Reduction(
                state.copy(rejectDraftById = state.rejectDraftById + (intent.approvalId to intent.reason)),
            )
            is InboxUiIntent.RequestDecision -> {
                val actionClass = intent.item.descriptor.actionClass
                if (intent.scope == ApprovalScopeChoice.ALWAYS && !actionClass.allowsAlwaysPromotion) {
                    Reduction(
                        state,
                        listOf(InboxUiEffect.ShowMessage("이 작업 종류는 자동 실행 불가 (매번 확인 필수)", isRefusal = true)),
                    )
                } else {
                    Reduction(
                        state.copy(pendingApprovalIds = state.pendingApprovalIds + intent.item.approvalId),
                        listOf(
                            InboxUiEffect.ExecuteDecision(
                                item = intent.item,
                                scope = intent.scope,
                                rejectionReason = state.rejectDraftById[intent.item.approvalId],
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
                Reduction(
                    state.copy(
                        pendingApprovalIds = state.pendingApprovalIds - intent.outcome.approvalId,
                        awaitingSnapshotIds = nextAwaiting,
                        lastOutcome = intent.outcome,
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
    val isSending: Boolean = false,
    val errorMessage: String? = null,
)

object BotChatComposerReducer {
    fun edit(state: BotChatComposerState, text: String): BotChatComposerState =
        state.copy(input = text, errorMessage = null)

    fun sending(state: BotChatComposerState): BotChatComposerState =
        state.copy(isSending = true, errorMessage = null)

    fun sent(): BotChatComposerState = BotChatComposerState()

    fun failed(state: BotChatComposerState, message: String): BotChatComposerState =
        state.copy(isSending = false, errorMessage = message)
}

@Immutable
data class BotLiveUiState(
    val bot: BotSummary? = null,
    val streamState: AgUiStreamState = AgUiStreamState(),
    val genUiBlocks: ImmutableList<GenUiGateResult> = persistentListOf(),
    val isLiveAttached: Boolean = false,
    val conversationId: String? = null,
    val chatMessages: ImmutableList<BotChatMessage> = persistentListOf(),
    val isLoadingHistory: Boolean = false,
    val historyError: String? = null,
    val mcpInstalls: ImmutableList<McpInstallSummary> = persistentListOf(),
    val mcpBusyInstallIds: Set<String> = emptySet(),
    val mcpError: String? = null,
)

sealed interface BotLiveUiIntent {
    data class BotLoaded(val bot: BotSummary) : BotLiveUiIntent
    data class StreamUpdated(val stream: AgUiStreamState) : BotLiveUiIntent
    data class GenUiEvaluated(val results: List<GenUiGateResult>) : BotLiveUiIntent
    data object HistoryLoading : BotLiveUiIntent
    data class HistoryLoaded(val conversationId: String?, val messages: List<BotChatMessage>) : BotLiveUiIntent
    data class HistoryFailed(val message: String) : BotLiveUiIntent
    data class ChatMessagesAppended(
        val conversationId: String?,
        val appended: List<BotChatMessage>,
    ) : BotLiveUiIntent
    data class McpInstallsLoaded(val installs: List<McpInstallSummary>) : BotLiveUiIntent
    data class McpToggleStarted(val installId: String) : BotLiveUiIntent
    data class McpToggled(val install: McpInstallSummary) : BotLiveUiIntent
    data class McpFailed(val message: String) : BotLiveUiIntent
}

sealed interface BotLiveUiEffect {
    data class OpenApprovalInbox(val approvalId: String) : BotLiveUiEffect
}

object BotLiveReducer : MviReducer<BotLiveUiState, BotLiveUiIntent, BotLiveUiEffect> {
    override fun reduce(state: BotLiveUiState, intent: BotLiveUiIntent): Reduction<BotLiveUiState, BotLiveUiEffect> =
        when (intent) {
            is BotLiveUiIntent.BotLoaded -> Reduction(state.copy(bot = intent.bot))
            is BotLiveUiIntent.StreamUpdated -> Reduction(
                state.copy(streamState = intent.stream, isLiveAttached = true),
            )
            is BotLiveUiIntent.GenUiEvaluated -> Reduction(
                state.copy(genUiBlocks = intent.results.toImmutableList()),
            )
            BotLiveUiIntent.HistoryLoading -> Reduction(state.copy(isLoadingHistory = true, historyError = null))
            is BotLiveUiIntent.HistoryLoaded -> Reduction(
                state.copy(
                    conversationId = intent.conversationId ?: state.conversationId,
                    chatMessages = mergeChatMessages(state.chatMessages, intent.messages),
                    isLoadingHistory = false,
                    historyError = null,
                ),
            )
            is BotLiveUiIntent.HistoryFailed -> Reduction(
                state.copy(isLoadingHistory = false, historyError = intent.message),
            )
            is BotLiveUiIntent.ChatMessagesAppended -> Reduction(
                state.copy(
                    conversationId = intent.conversationId ?: state.conversationId,
                    chatMessages = mergeChatMessages(state.chatMessages, intent.appended),
                    historyError = null,
                ),
            )
            is BotLiveUiIntent.McpInstallsLoaded -> Reduction(
                state.copy(
                    mcpInstalls = intent.installs.toImmutableList(),
                    mcpError = null,
                ),
            )
            is BotLiveUiIntent.McpToggleStarted -> Reduction(
                state.copy(
                    mcpBusyInstallIds = state.mcpBusyInstallIds + intent.installId,
                    mcpError = null,
                ),
            )
            is BotLiveUiIntent.McpToggled -> Reduction(
                state.copy(
                    mcpBusyInstallIds = state.mcpBusyInstallIds - intent.install.installId,
                    mcpInstalls = state.mcpInstalls
                        .map { if (it.installId == intent.install.installId) intent.install else it }
                        .toImmutableList(),
                    mcpError = null,
                ),
            )
            is BotLiveUiIntent.McpFailed -> Reduction(
                state.copy(
                    mcpBusyInstallIds = emptySet(),
                    mcpError = intent.message,
                ),
            )
        }

    private fun mergeChatMessages(
        existing: List<BotChatMessage>,
        incoming: List<BotChatMessage>,
    ): ImmutableList<BotChatMessage> {
        val byId = LinkedHashMap<String, BotChatMessage>()
        existing.forEach { byId[it.messageId] = it }
        incoming.forEach { byId[it.messageId] = it }
        return byId.values
            .sortedWith(compareBy<BotChatMessage> { it.seq }.thenBy { it.createdAtEpochMs })
            .toImmutableList()
    }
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

    /** First six characters of the exchange code the desktop shows next to its QR, grouped as `7K2 — 9QD`. */
    val comparisonCode: String?
        get() = if (payload.isExchangeCode) PairingCodeFormat.comparison(payload.pairingCodeOrToken) else null
}

object PairingCodeFormat {
    fun comparison(code: String): String? {
        val compact = code.filter { it.isLetterOrDigit() }.uppercase()
        if (compact.length < 6) return null
        return "${compact.substring(0, 3)} — ${compact.substring(3, 6)}"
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

data class PairingFailure(val reason: PairingFailureReason, val detail: String)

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
    val lastProbe: HostProbeResult? = null,
    val lastProbeHostUrl: String? = null,
    val isBusy: Boolean = false,
    val statusMessage: String? = null,
    val errorMessage: String? = null,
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

sealed interface ConnectionUiIntent {
    data class ProfilesUpdated(
        val profiles: List<HostProfile>,
        val active: HostProfile?,
        val vpn: VpnTransportState,
    ) : ConnectionUiIntent
    data class UpdateManualHost(val value: String) : ConnectionUiIntent
    data class UpdateManualName(val value: String) : ConnectionUiIntent
    data class UpdateManualToken(val value: String) : ConnectionUiIntent
    data class UpdatePairingInput(val value: String) : ConnectionUiIntent
    data class IncomingPairingDeepLink(val rawPayload: String) : ConnectionUiIntent
    data object ConfirmQrSummary : ConnectionUiIntent
    data class HostPreviewLoaded(val preview: HostPreview) : ConnectionUiIntent
    data object CodesMatch : ConnectionUiIntent
    data object CodesDiffer : ConnectionUiIntent
    data object ConfirmPendingPairing : ConnectionUiIntent
    data object DismissPendingPairing : ConnectionUiIntent
    data class PairingFailed(val failure: PairingFailure) : ConnectionUiIntent
    data object PairingSucceeded : ConnectionUiIntent
    data object FinishPairing : ConnectionUiIntent
    data object RestartPairing : ConnectionUiIntent
    data object BeginWork : ConnectionUiIntent
    data class ProbeCompleted(val result: HostProbeResult, val hostUrl: String? = null) : ConnectionUiIntent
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
                ),
            )
            is ConnectionUiIntent.UpdateManualHost -> Reduction(state.copy(manualHostInput = intent.value, errorMessage = null))
            is ConnectionUiIntent.UpdateManualName -> Reduction(state.copy(manualNameInput = intent.value))
            is ConnectionUiIntent.UpdateManualToken -> Reduction(state.copy(manualTokenInput = intent.value))
            is ConnectionUiIntent.UpdatePairingInput -> Reduction(state.copy(pairingInput = intent.value, errorMessage = null))
            is ConnectionUiIntent.IncomingPairingDeepLink -> {
                when (val parsed = PairingUriParser.parse(intent.rawPayload)) {
                    is PairingParseResult.Failure -> Reduction(
                        state.copy(
                            pendingPairingConfirmation = null,
                            errorMessage = parsed.reason,
                            statusMessage = null,
                        ),
                        listOf(ConnectionUiEffect.Notify(parsed.reason, isError = true)),
                    )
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
                    Reduction(
                        state.copy(
                            pendingPairingConfirmation = null,
                            pairingStep = PairingStep.REGISTERING,
                            isBusy = true,
                            errorMessage = null,
                            statusMessage = null,
                        ),
                        listOf(ConnectionUiEffect.ExecutePairing(pending.payload)),
                    )
                }
            }
            ConnectionUiIntent.DismissPendingPairing -> Reduction(
                state.copy(pendingPairingConfirmation = null, pairingStep = PairingStep.ENTRY),
            )
            is ConnectionUiIntent.PairingFailed -> Reduction(
                state.copy(
                    isBusy = false,
                    pendingPairingConfirmation = null,
                    pairingStep = PairingStep.FAILED,
                    pairingFailure = intent.failure,
                ),
            )
            ConnectionUiIntent.PairingSucceeded -> Reduction(
                state.copy(isBusy = false, pairingStep = PairingStep.PERMISSIONS, pairingFailure = null, pairingInput = ""),
            )
            ConnectionUiIntent.FinishPairing -> Reduction(state.copy(pairingStep = PairingStep.DONE))
            ConnectionUiIntent.RestartPairing -> Reduction(
                state.copy(
                    pendingPairingConfirmation = null,
                    pairingStep = PairingStep.ENTRY,
                    hostPreview = null,
                    pairingFailure = null,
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
