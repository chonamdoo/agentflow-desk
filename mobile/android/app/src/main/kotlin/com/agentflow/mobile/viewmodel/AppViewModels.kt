package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.GenUiFormField
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiPolicyGate
import com.agentflow.mobile.core.model.GenUiProgressItem
import com.agentflow.mobile.core.model.GenUiRequest
import com.agentflow.mobile.domain.mvi.BotLiveReducer
import com.agentflow.mobile.domain.mvi.BotLiveUiIntent
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.ConnectionReducer
import com.agentflow.mobile.domain.mvi.ConnectionUiEffect
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.GlobalHaltReducer
import com.agentflow.mobile.domain.mvi.GlobalHaltUiIntent
import com.agentflow.mobile.domain.mvi.GlobalHaltUiState
import com.agentflow.mobile.domain.mvi.HomeReducer
import com.agentflow.mobile.domain.mvi.HomeUiEffect
import com.agentflow.mobile.domain.mvi.HomeUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxReducer
import com.agentflow.mobile.domain.mvi.InboxUiEffect
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.usecase.ConnectRemoteHostUseCase
import com.agentflow.mobile.domain.usecase.LoadHomeDashboardUseCase
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import com.agentflow.mobile.domain.usecase.ToggleGlobalHaltUseCase
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch

@HiltViewModel
class HomeViewModel @Inject constructor(
    private val loadHomeDashboard: LoadHomeDashboardUseCase,
    private val hostRepository: HostConnectionRepository,
) : ViewModel() {

    private val mutableState = MutableStateFlow(HomeUiState())
    val state: StateFlow<HomeUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<HomeUiEffect>(Channel.BUFFERED)
    val effects: Flow<HomeUiEffect> = effectChannel.receiveAsFlow()

    init {
        viewModelScope.launch {
            combine(hostRepository.activeProfile, hostRepository.vpnState) { host, vpn ->
                host to vpn
            }.collect { (host, vpn) ->
                dispatch(HomeUiIntent.HostChanged(host, vpn))
                refresh()
            }
        }
    }

    fun dispatch(intent: HomeUiIntent) {
        val reduction = HomeReducer.reduce(mutableState.value, intent)
        mutableState.value = reduction.state
        reduction.effects.forEach { effectChannel.trySend(it) }
        if (intent == HomeUiIntent.Refresh) {
            refresh()
        }
    }

    fun refresh() {
        viewModelScope.launch {
            mutableState.value = HomeReducer.reduce(mutableState.value, HomeUiIntent.Refresh).state
            loadHomeDashboard()
                .onSuccess { snapshot ->
                    mutableState.value = HomeReducer.reduce(
                        mutableState.value,
                        HomeUiIntent.SnapshotLoaded(snapshot),
                    ).state
                }
                .onFailure { error ->
                    mutableState.value = HomeReducer.reduce(
                        mutableState.value,
                        HomeUiIntent.LoadFailed(error.message ?: "대시보드를 불러오지 못했습니다"),
                    ).state
                }
        }
    }
}

@HiltViewModel
class InboxViewModel @Inject constructor(
    private val loadHomeDashboard: LoadHomeDashboardUseCase,
    private val resolveApproval: ResolveApprovalUseCase,
) : ViewModel() {

    private val mutableState = MutableStateFlow(InboxUiState())
    val state: StateFlow<InboxUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<InboxUiEffect>(Channel.BUFFERED)
    val effects: Flow<InboxUiEffect> = effectChannel.receiveAsFlow()

    init {
        refresh()
    }

    fun dispatch(intent: InboxUiIntent) {
        val reduction = InboxReducer.reduce(mutableState.value, intent)
        mutableState.value = reduction.state
        reduction.effects.forEach { effect ->
            when (effect) {
                is InboxUiEffect.ExecuteDecision -> submitDecision(
                    item = effect.item,
                    scope = effect.scope,
                    rejectionReason = effect.rejectionReason,
                    biometricVerified = effect.biometricVerified,
                )
                else -> effectChannel.trySend(effect)
            }
        }
        if (intent == InboxUiIntent.Refresh) {
            refresh()
        }
    }

    fun onBiometricCompleted(item: BotApprovalItem, scope: ApprovalScopeChoice, verified: Boolean) {
        if (!verified) {
            effectChannel.trySend(InboxUiEffect.ShowMessage("생체 인증이 취소되어 승인을 전송하지 않았습니다", isRefusal = true))
            return
        }
        dispatch(InboxUiIntent.DecisionSubmitted(item.approvalId))
        submitDecision(
            item = item,
            scope = scope,
            rejectionReason = mutableState.value.rejectDraftById[item.approvalId],
            biometricVerified = true,
        )
    }

    private fun submitDecision(
        item: BotApprovalItem,
        scope: ApprovalScopeChoice,
        rejectionReason: String?,
        biometricVerified: Boolean,
    ) {
        viewModelScope.launch {
            resolveApproval(
                item = item,
                decision = ApprovalDecision(
                    approvalId = item.approvalId,
                    scope = scope,
                    rejectionReason = rejectionReason,
                    biometricVerified = biometricVerified,
                    cardId = item.cardId.ifBlank { "apr:${item.approvalId}" },
                    payloadSha256 = item.descriptor.payloadSha256,
                    policyEpoch = item.descriptor.policyEpoch,
                ),
            ).onSuccess { outcome ->
                dispatch(InboxUiIntent.DecisionCompleted(outcome))
            }.onFailure { error ->
                effectChannel.trySend(
                    InboxUiEffect.ShowMessage(error.message ?: "승인 요청 전송 실패", isRefusal = false),
                )
            }
        }
    }

    fun refresh() {
        viewModelScope.launch {
            mutableState.value = InboxReducer.reduce(mutableState.value, InboxUiIntent.Refresh).state
            loadHomeDashboard()
                .onSuccess { snapshot ->
                    dispatch(InboxUiIntent.Loaded(snapshot.approvals))
                }
                .onFailure { error ->
                    dispatch(InboxUiIntent.LoadFailed(error.message ?: "대기함을 불러오지 못했습니다"))
                }
        }
    }
}

@HiltViewModel
class BotLiveViewModel @Inject constructor(
    private val observeBotLiveRun: ObserveBotLiveRunUseCase,
) : ViewModel() {

    private val mutableState = MutableStateFlow(BotLiveUiState())
    val state: StateFlow<BotLiveUiState> = mutableState.asStateFlow()

    private var streamJob: Job? = null

    fun attach(bot: BotSummary) {
        mutableState.value = BotLiveReducer.reduce(mutableState.value, BotLiveUiIntent.BotLoaded(bot)).state
        val sampleGenUi = listOf(
            GenUiRequest(
                id = "gen-progress",
                botDisplayName = bot.displayName,
                componentType = "progress_group",
                title = "실행 단계 진행률",
                payload = GenUiPayload(
                    progressItems = listOf(
                        GenUiProgressItem("원장 상태 동기화", "완료", 1f),
                        GenUiProgressItem("AG-UI 델타 수신", "실시간", 0.72f),
                    ),
                ),
            ),
            GenUiRequest(
                id = "gen-form",
                botDisplayName = bot.displayName,
                componentType = "form",
                title = "추가 지시 입력",
                payload = GenUiPayload(
                    fields = listOf(
                        GenUiFormField("note", "지시 내용", placeholder = "검토 기준 또는 대상 경로"),
                    ),
                ),
            ),
            GenUiRequest(
                id = "gen-forbidden-check",
                botDisplayName = bot.displayName,
                componentType = "approval_button",
                title = "승인 버튼 위조 시도",
                payload = GenUiPayload(fallbackText = "에이전트가 보낸 승인 버튼 요청은 평문으로 강등됩니다."),
            ),
        ).map(GenUiPolicyGate::evaluate)
        mutableState.value = BotLiveReducer.reduce(mutableState.value, BotLiveUiIntent.GenUiEvaluated(sampleGenUi)).state

        streamJob?.cancel()
        streamJob = viewModelScope.launch {
            observeBotLiveRun(bot.botId, bot.activeRunId).collect { streamState ->
                mutableState.value = BotLiveReducer.reduce(
                    mutableState.value,
                    BotLiveUiIntent.StreamUpdated(streamState),
                ).state
            }
        }
    }

    override fun onCleared() {
        streamJob?.cancel()
        super.onCleared()
    }
}

@HiltViewModel
class ConnectionViewModel @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val connectRemoteHost: ConnectRemoteHostUseCase,
) : ViewModel() {

    private val mutableState = MutableStateFlow(ConnectionUiState())
    val state: StateFlow<ConnectionUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<ConnectionUiEffect>(Channel.BUFFERED)
    val effects: Flow<ConnectionUiEffect> = effectChannel.receiveAsFlow()

    init {
        viewModelScope.launch {
            combine(
                hostRepository.profiles,
                hostRepository.activeProfile,
                hostRepository.vpnState,
            ) { profiles, active, vpn ->
                Triple(profiles, active, vpn)
            }.collect { (profiles, active, vpn) ->
                dispatch(ConnectionUiIntent.ProfilesUpdated(profiles, active, vpn))
            }
        }
    }

    fun dispatch(intent: ConnectionUiIntent) {
        val reduction = ConnectionReducer.reduce(mutableState.value, intent)
        mutableState.value = reduction.state
        reduction.effects.forEach { effectChannel.trySend(it) }
    }

    fun connectManual() {
        val current = mutableState.value
        dispatch(ConnectionUiIntent.BeginWork)
        viewModelScope.launch {
            connectRemoteHost.connectManual(
                displayName = current.manualNameInput,
                rawEndpoint = current.manualHostInput,
                bearerToken = current.manualTokenInput,
            ).onSuccess { profile ->
                dispatch(ConnectionUiIntent.OperationSucceeded("${profile.displayName} (${profile.transportKind.labelKo}) 연결 저장됨"))
                probeActiveHost()
            }.onFailure { error ->
                dispatch(ConnectionUiIntent.OperationFailed(error.message ?: "호스트 저장 실패"))
            }
        }
    }

    fun handleIncomingDeepLink(rawPayload: String) {
        dispatch(ConnectionUiIntent.IncomingPairingDeepLink(rawPayload))
    }

    fun stagePairingPayload(rawPayload: String) {
        dispatch(ConnectionUiIntent.IncomingPairingDeepLink(rawPayload))
    }

    fun dismissPendingPairing() {
        dispatch(ConnectionUiIntent.DismissPendingPairing)
    }

    fun confirmPendingPairing(deviceLabel: String = "Android") {
        val reduction = ConnectionReducer.reduce(mutableState.value, ConnectionUiIntent.ConfirmPendingPairing)
        mutableState.value = reduction.state
        reduction.effects.forEach { effect ->
            when (effect) {
                is ConnectionUiEffect.ExecutePairing -> {
                    viewModelScope.launch {
                        connectRemoteHost.connectParsedPairingPayload(effect.payload, deviceLabel)
                            .onSuccess { profile ->
                                dispatch(ConnectionUiIntent.OperationSucceeded("${profile.displayName} 페어링 완료"))
                                probeActiveHost()
                            }
                            .onFailure { error ->
                                dispatch(ConnectionUiIntent.OperationFailed(error.message ?: "페어링 실패"))
                            }
                    }
                }
                is ConnectionUiEffect.Notify -> effectChannel.trySend(effect)
            }
        }
    }

    fun switchHost(profileId: String) {
        dispatch(ConnectionUiIntent.BeginWork)
        viewModelScope.launch {
            val switched = hostRepository.switchActiveHost(profileId)
            if (switched != null) {
                dispatch(ConnectionUiIntent.OperationSucceeded("${switched.displayName} 전환 완료"))
                probeActiveHost()
            } else {
                dispatch(ConnectionUiIntent.OperationFailed("선택한 호스트를 찾을 수 없습니다"))
            }
        }
    }

    fun removeHost(profileId: String) {
        viewModelScope.launch {
            hostRepository.removeProfile(profileId)
            dispatch(ConnectionUiIntent.OperationSucceeded("호스트 프로필 삭제됨"))
        }
    }

    fun probeActiveHost() {
        val active = mutableState.value.activeProfile ?: return
        dispatch(ConnectionUiIntent.BeginWork)
        viewModelScope.launch {
            val token = hostRepository.activeBearerToken()
            val result = hostRepository.probeHost(active.baseUrl, token)
            dispatch(ConnectionUiIntent.ProbeCompleted(result))
        }
    }
}

@HiltViewModel
class GlobalHaltViewModel @Inject constructor(
    private val toggleGlobalHalt: ToggleGlobalHaltUseCase,
) : ViewModel() {

    private val mutableState = MutableStateFlow(GlobalHaltUiState())
    val state: StateFlow<GlobalHaltUiState> = mutableState.asStateFlow()

    fun syncFromSnapshot(estop: EstopState) {
        mutableState.value = GlobalHaltReducer.reduce(
            mutableState.value,
            GlobalHaltUiIntent.SyncState(estop),
        ).state
    }

    fun confirmReleaseStepOne() {
        mutableState.value = GlobalHaltReducer.reduce(
            mutableState.value,
            GlobalHaltUiIntent.ConfirmReleaseStepOne,
        ).state
    }

    fun engageGlobalHalt() {
        mutableState.value = GlobalHaltReducer.reduce(mutableState.value, GlobalHaltUiIntent.SubmitStarted).state
        viewModelScope.launch {
            toggleGlobalHalt(
                currentlyActive = false,
                releaseStepOneConfirmed = false,
                biometricVerified = false,
                reason = "mobile_global_estop",
            ).onSuccess { next ->
                syncFromSnapshot(next)
            }.onFailure { error ->
                mutableState.value = GlobalHaltReducer.reduce(
                    mutableState.value,
                    GlobalHaltUiIntent.SubmitFailed(error.message ?: "전역 정지 요청 실패"),
                ).state
            }
        }
    }

    fun completeBiometricRelease(verified: Boolean) {
        if (!verified) {
            mutableState.value = GlobalHaltReducer.reduce(
                mutableState.value,
                GlobalHaltUiIntent.SubmitFailed("생체 인증이 완료되지 않아 전역 정지를 유지합니다"),
            ).state
            return
        }
        val current = mutableState.value
        mutableState.value = GlobalHaltReducer.reduce(current, GlobalHaltUiIntent.SubmitStarted).state
        viewModelScope.launch {
            toggleGlobalHalt(
                currentlyActive = true,
                releaseStepOneConfirmed = current.releaseStepOneConfirmed,
                biometricVerified = true,
                reason = "mobile_estop_release",
            ).onSuccess { next ->
                syncFromSnapshot(next)
            }.onFailure { error ->
                mutableState.value = GlobalHaltReducer.reduce(
                    mutableState.value,
                    GlobalHaltUiIntent.SubmitFailed(error.message ?: "전역 정지 해제 거부"),
                ).state
            }
        }
    }
}
