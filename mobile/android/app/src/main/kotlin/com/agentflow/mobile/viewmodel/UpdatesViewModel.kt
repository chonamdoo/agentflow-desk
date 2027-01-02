package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.BuildConfig
import com.agentflow.mobile.core.model.AndroidAppUpdateInfo
import com.agentflow.mobile.core.model.CapabilityAvailability
import com.agentflow.mobile.core.model.CapabilityDecision
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.CliUpdateOutcome
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostUpdatesOverview
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProviderCliToolStatus
import com.agentflow.mobile.core.model.RemoteUpdateAccess
import com.agentflow.mobile.core.model.ServerDeskUpdateStatus
import com.agentflow.mobile.core.model.ServerUpdatePhase
import com.agentflow.mobile.core.model.UpdateAccessPolicy
import com.agentflow.mobile.core.model.UpdateActionException
import com.agentflow.mobile.core.model.UpdateActionFailureKind
import com.agentflow.mobile.core.model.UpdateRemoteBlockReason
import com.agentflow.mobile.core.model.UpdatesUiState
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.UpdatesRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@HiltViewModel
class UpdatesViewModel internal constructor(
    private val updatesRepository: UpdatesRepository,
    private val hostRepository: HostConnectionRepository,
    private val sessionExpiry: SessionExpiry,
    private val androidAppInfo: AndroidAppUpdateInfo,
) : ViewModel() {

    @Inject
    constructor(
        updatesRepository: UpdatesRepository,
        hostRepository: HostConnectionRepository,
        sessionExpiry: SessionExpiry,
    ) : this(
        updatesRepository = updatesRepository,
        hostRepository = hostRepository,
        sessionExpiry = sessionExpiry,
        androidAppInfo = AndroidAppUpdateInfo(
            installedVersion = BuildConfig.VERSION_NAME,
            versionCode = BuildConfig.VERSION_CODE,
        ),
    )

    private data class ConnectionKey(
        val id: String?,
        val baseUrl: String?,
        val scope: String?,
        val pairedAtEpochMs: Long?,
    )

    private fun connectionKeyOf(host: HostProfile?): ConnectionKey = ConnectionKey(
        id = host?.id,
        baseUrl = host?.baseUrl,
        scope = host?.scope,
        pairedAtEpochMs = host?.pairedAtEpochMs,
    )

    private val mutableState = MutableStateFlow(
        UpdatesUiState(
            androidApp = androidAppInfo,
            activeScope = hostRepository.activeProfile.value?.scope ?: MobileScope.MOBILE_READONLY.wire,
        ),
    )
    val state: StateFlow<UpdatesUiState> = mutableState.asStateFlow()

    private var loadJob: Job? = null
    private var actionJob: Job? = null
    private var loadGeneration = 0L
    private var connectionEpoch = 0L
    private var observedConnectionKey: ConnectionKey = connectionKeyOf(hostRepository.activeProfile.value)

    init {
        viewModelScope.launch {
            hostRepository.activeProfile.collect { host ->
                val nextKey = connectionKeyOf(host)
                if (nextKey != observedConnectionKey) {
                    observedConnectionKey = nextKey
                    resetForConnectionChange()
                }
            }
        }
    }

    fun syncConnectionAndLoad(host: HostProfile?) {
        val nextKey = connectionKeyOf(host)
        if (nextKey != observedConnectionKey) {
            observedConnectionKey = nextKey
            resetForConnectionChange()
        }
        if (host != null) {
            load(refresh = false)
        } else {
            resetForConnectionChange()
        }
    }

    fun resetForConnectionChange() {
        loadJob?.cancel()
        actionJob?.cancel()
        loadGeneration += 1
        connectionEpoch += 1
        mutableState.value = UpdatesUiState(
            androidApp = androidAppInfo,
            activeScope = hostRepository.activeProfile.value?.scope ?: MobileScope.MOBILE_READONLY.wire,
        )
    }

    fun load(refresh: Boolean = false) {
        val host = hostRepository.activeProfile.value
        if (host == null) {
            mutableState.update {
                it.copy(
                    isLoading = false,
                    isRefreshing = false,
                    activeScope = MobileScope.MOBILE_READONLY.wire,
                    lastActionMessage = null,
                    lastBlockedReason = UpdateRemoteBlockReason.OFFLINE,
                    lastActionError = UpdateRemoteBlockReason.OFFLINE.detailKo,
                )
            }
            return
        }
        if (sessionExpiry.isExpired(host)) {
            mutableState.update {
                it.copy(
                    isLoading = false,
                    isRefreshing = false,
                    authExpired = true,
                    lastActionMessage = null,
                    lastActionError = UnauthorizedSessionException().message,
                )
            }
            return
        }
        loadJob?.cancel()
        val generation = ++loadGeneration
        val epoch = connectionEpoch
        mutableState.update {
            it.copy(
                isLoading = !refresh && it.overview.serverUpdate == null && it.overview.serverHealthyCache == null && it.overview.providerCliTools.isEmpty(),
                isRefreshing = refresh,
                activeScope = host.scope,
                authExpired = false,
                lastActionMessage = if (refresh) null else it.lastActionMessage,
                lastActionError = if (refresh) null else it.lastActionError,
            )
        }
        loadJob = viewModelScope.launch {
            val result = updatesRepository.loadOverview(refresh = refresh)
            if (generation != loadGeneration || epoch != connectionEpoch) return@launch
            result.onSuccess { loaded ->
                mutableState.update { current ->
                    val merged = mergeOverview(current.overview, loaded, host.scope)
                    val partialError = summarizePartialError(merged)
                    val resolvedBlock = merged.serverRuntimeBlockReason
                        ?: UpdateAccessPolicy.resolveServerRemoteInstallBlock(
                            scope = host.scope,
                            capability = merged.appSelfUpdateCapability,
                            hostMode = merged.hostMode,
                            estopActive = merged.estopActive,
                        )
                    current.copy(
                        overview = merged,
                        isLoading = false,
                        isRefreshing = false,
                        activeScope = host.scope,
                        lastActionMessage = if (refresh && partialError == null) {
                            "서버와 CLI 업데이트 상태를 다시 확인했습니다"
                        } else {
                            null
                        },
                        lastActionError = partialError,
                        lastBlockedReason = resolvedBlock,
                    )
                }
            }.onFailure { error ->
                if (error is UnauthorizedSessionException) {
                    sessionExpiry.expire(host)
                    mutableState.update {
                        it.copy(
                            isLoading = false,
                            isRefreshing = false,
                            authExpired = true,
                            lastActionMessage = null,
                            lastActionError = error.message,
                        )
                    }
                    return@onFailure
                }
                val blockReason = mapBlockReason(error)
                val errMsg = error.message ?: "업데이트 상태를 불러오지 못했습니다"
                mutableState.update { current ->
                    val preservedServerCache = current.overview.serverHealthyCache
                        ?: current.overview.serverUpdate?.toHealthyCacheIfValid()
                    val preservedRuntimeBlock = reconcilePreviousServerBlock(
                        prevBlock = current.overview.serverRuntimeBlockReason
                            ?: current.overview.serverUpdate?.remoteInstallBlockedReason,
                        snapshotVerified = false,
                        freshAppCap = CapabilityDecision(CapabilityAvailability.UNKNOWN),
                        hostMode = null,
                        estopActive = null,
                        serverLoadSucceeded = false,
                    )
                    val prevByProvider = current.overview.providerCliTools.associateBy { it.provider }
                    val knownProviders = (current.overview.providers.entries.map { it.id } + prevByProvider.keys).distinct()
                    val offlineTools = knownProviders.map { provider ->
                        val prev = prevByProvider[provider]
                        val providerName = prev?.providerName ?: current.overview.providers.nameOf(provider)
                        val healthyCache = prev?.lastHealthyCache ?: prev?.toHealthyCacheIfReady()
                        val (resolvedAccess, policyMsg) = UpdateAccessPolicy.resolveProviderCliRemoteAccess(
                            scope = host.scope,
                            capability = CapabilityDecision(CapabilityAvailability.UNKNOWN),
                            probeAccess = RemoteUpdateAccess.OFFLINE_OR_ERROR,
                        )
                        ProviderCliToolStatus(
                            provider = provider,
                            providerName = providerName,
                            label = prev?.label ?: "$providerName CLI",
                            installState = CliInstallState.UNKNOWN,
                            installed = false,
                            currentVersion = null,
                            lastHealthyCache = healthyCache,
                            remoteUpdateAccess = resolvedAccess,
                            remoteBlockMessage = policyMsg ?: errMsg,
                            probeError = errMsg,
                        )
                    }.toImmutableList()
                    val failedOverview = HostUpdatesOverview(
                        serverUpdate = null,
                        serverHealthyCache = preservedServerCache,
                        serverUpdateError = errMsg,
                        serverUpdateErrorStatus = (error as? UpdateActionException)?.httpStatus,
                        serverRuntimeBlockReason = preservedRuntimeBlock,
                        setupCheckedAt = current.overview.setupCheckedAt,
                        setupReady = null,
                        providerCliTools = offlineTools,
                        providers = current.overview.providers,
                        systemCliTools = persistentListOf(),
                        setupWarnings = persistentListOf(),
                        setupError = errMsg,
                        appSelfUpdateCapability = CapabilityDecision(CapabilityAvailability.UNKNOWN),
                        providersCliUpdateCapability = CapabilityDecision(CapabilityAvailability.UNKNOWN),
                        capabilitiesError = errMsg,
                        hostMode = null,
                        estopActive = null,
                    )
                    current.copy(
                        overview = failedOverview,
                        isLoading = false,
                        isRefreshing = false,
                        lastActionMessage = null,
                        lastActionError = errMsg,
                        lastBlockedReason = blockReason ?: preservedRuntimeBlock ?: current.lastBlockedReason,
                    )
                }
            }
        }
    }

    fun refreshCheck() = load(refresh = true)

    fun requestServerInstall(version: String? = null, restart: Boolean? = null) {
        if (mutableState.value.isMutating) return
        val host = hostRepository.activeProfile.value
        if (host == null) {
            recordOfflineBlock()
            return
        }
        if (sessionExpiry.isExpired(host)) {
            recordExpiredSession()
            return
        }
        val overview = mutableState.value.overview
        val block = resolveEffectiveServerBlock(host.scope, overview)
        if (block != null) {
            latchServerBlock(block, block.detailKo)
            return
        }
        if (!UpdateAccessPolicy.canRequestServerInstall(host.scope, overview)) {
            val msg = overview.serverUpdateError
                ?: overview.serverUpdate?.checkError
                ?: "최신 서버 업데이트 상태를 확인하지 못해 원격 설치를 허용하지 않습니다."
            mutableState.update {
                it.copy(
                    lastActionMessage = null,
                    lastActionError = msg,
                )
            }
            return
        }
        launchServerMutation(host) {
            updatesRepository.installServerUpdate(version = version, restart = restart)
        }
    }

    fun requestServerRestart() {
        if (mutableState.value.isMutating) return
        val host = hostRepository.activeProfile.value
        if (host == null) {
            recordOfflineBlock()
            return
        }
        if (sessionExpiry.isExpired(host)) {
            recordExpiredSession()
            return
        }
        val overview = mutableState.value.overview
        val block = resolveEffectiveServerBlock(host.scope, overview)
        if (block != null) {
            latchServerBlock(block, block.detailKo)
            return
        }
        if (!UpdateAccessPolicy.canRequestServerRestart(host.scope, overview)) {
            mutableState.update {
                it.copy(
                    lastActionMessage = null,
                    lastActionError = overview.serverUpdateError ?: "현재 서버 재시작을 실행할 수 없습니다.",
                )
            }
            return
        }
        launchServerMutation(host) {
            updatesRepository.restartServerUpdate()
        }
    }

    fun requestServerRollback() {
        if (mutableState.value.isMutating) return
        val host = hostRepository.activeProfile.value
        if (host == null) {
            recordOfflineBlock()
            return
        }
        if (sessionExpiry.isExpired(host)) {
            recordExpiredSession()
            return
        }
        val overview = mutableState.value.overview
        val block = resolveEffectiveServerBlock(host.scope, overview)
        if (block != null) {
            latchServerBlock(block, block.detailKo)
            return
        }
        if (!UpdateAccessPolicy.canRequestServerRollback(host.scope, overview)) {
            mutableState.update {
                it.copy(
                    lastActionMessage = null,
                    lastActionError = overview.serverUpdateError ?: "현재 이전 버전 복원을 실행할 수 없습니다.",
                )
            }
            return
        }
        launchServerMutation(host) {
            updatesRepository.rollbackServerUpdate()
        }
    }

    fun requestProviderCliUpdate(provider: ProviderId) {
        if (mutableState.value.isMutating) return
        val host = hostRepository.activeProfile.value
        if (host == null) {
            recordOfflineBlock()
            return
        }
        if (sessionExpiry.isExpired(host)) {
            recordExpiredSession()
            return
        }
        val overview = mutableState.value.overview
        val existingTool = overview.providerCliTools.firstOrNull { it.provider == provider }
        val cliCap = overview.providersCliUpdateCapability
        val (resolvedAccess, policyMsg) = UpdateAccessPolicy.resolveProviderCliRemoteAccess(
            scope = host.scope,
            capability = cliCap,
            probeAccess = existingTool?.remoteUpdateAccess ?: RemoteUpdateAccess.CAPABILITY_UNKNOWN,
        )
        if (resolvedAccess != RemoteUpdateAccess.AVAILABLE) {
            val blockReason = accessToBlockReason(resolvedAccess)
            val msg = policyMsg ?: existingTool?.remoteBlockMessage ?: blockReason?.detailKo ?: "원격 CLI 업데이트가 차단되었습니다."
            if (blockReason != null) {
                latchProviderBlock(provider, resolvedAccess, blockReason, msg)
            } else {
                mutableState.update {
                    it.copy(
                        lastActionMessage = null,
                        lastActionError = msg,
                    )
                }
            }
            return
        }
        if (existingTool == null || !existingTool.isCurrentlyRunnable) {
            val msg = if (existingTool?.isConfirmedUnrunnable == true) {
                "설치되지 않았거나 깨진 CLI는 원격으로 설치하지 않습니다. 데스크톱에서 직접 설치하세요."
            } else {
                "CLI 설치 상태를 확인하지 못해 원격 업데이트를 허용하지 않습니다."
            }
            mutableState.update {
                it.copy(
                    lastActionMessage = null,
                    lastActionError = msg,
                )
            }
            return
        }
        if (!UpdateAccessPolicy.canRequestProviderCliUpdate(host.scope, cliCap, existingTool)) {
            mutableState.update {
                it.copy(
                    lastActionMessage = null,
                    lastActionError = existingTool.remoteBlockMessage ?: "원격 CLI 업데이트가 차단되었습니다.",
                )
            }
            return
        }

        val toolName = "${existingTool.providerName} CLI"
        val epoch = connectionEpoch
        actionJob?.cancel()
        mutableState.update { it.copy(isMutating = true, lastActionError = null, lastActionMessage = null) }
        actionJob = viewModelScope.launch {
            val result = updatesRepository.triggerProviderCliUpdate(provider)
            if (epoch != connectionEpoch) return@launch
            result.onSuccess { updatedTool ->
                mutableState.update { current ->
                    val mergedTools = mergeProviderTool(current.overview.providerCliTools, updatedTool)
                    val mergedTarget = mergedTools.firstOrNull { it.provider == provider } ?: updatedTool
                    val failedDetail = if (mergedTarget.lastUpdate?.outcome == CliUpdateOutcome.FAILED) {
                        val preserved = mergedTarget.preservedVersionAfterFailure
                        when {
                            !preserved.isNullOrBlank() ->
                                "${toolName} 업데이트에 실패해 기존 버전($preserved)을 유지합니다."
                            mergedTarget.isConfirmedUnrunnable ->
                                "${toolName} 업데이트에 실패했고 현재 실행 불가 상태입니다."
                            mergedTarget.isUnknownState ->
                                "${toolName} 업데이트에 실패했고 현재 설치 상태를 확인하지 못했습니다."
                            else ->
                                "${toolName} 업데이트에 실패했습니다."
                        }
                    } else {
                        null
                    }
                    current.copy(
                        overview = current.overview.copy(providerCliTools = mergedTools),
                        isMutating = false,
                        lastActionMessage = if (failedDetail == null) "${toolName} 업데이트를 요청했습니다" else null,
                        lastActionError = failedDetail,
                    )
                }
            }.onFailure { error ->
                if (error is UnauthorizedSessionException) {
                    sessionExpiry.expire(host)
                    mutableState.update {
                        it.copy(
                            isMutating = false,
                            authExpired = true,
                            lastActionMessage = null,
                            lastActionError = error.message,
                        )
                    }
                    return@onFailure
                }
                val blockReason = mapBlockReason(error)
                val access = blockReasonToAccess(blockReason)
                val message = error.message ?: "${toolName} 업데이트를 시작하지 못했습니다"
                val httpStatus = (error as? UpdateActionException)?.httpStatus
                if (access != null && blockReason != null) {
                    latchProviderBlock(provider, access, blockReason, message, httpStatus)
                } else {
                    mutableState.update {
                        it.copy(
                            isMutating = false,
                            lastActionMessage = null,
                            lastActionError = message,
                            lastBlockedReason = blockReason ?: it.lastBlockedReason,
                        )
                    }
                }
            }
        }
    }

    private fun resolveEffectiveServerBlock(
        scope: String?,
        overview: HostUpdatesOverview,
    ): UpdateRemoteBlockReason? = UpdateAccessPolicy.resolveServerRemoteInstallBlock(
        scope = scope,
        capability = overview.appSelfUpdateCapability,
        hostMode = overview.hostMode,
        estopActive = overview.estopActive,
        runtimeBlock = overview.serverRuntimeBlockReason ?: overview.serverUpdate?.remoteInstallBlockedReason,
    )

    private fun launchServerMutation(
        host: HostProfile,
        call: suspend () -> Result<ServerDeskUpdateStatus>,
    ) {
        val epoch = connectionEpoch
        actionJob?.cancel()
        mutableState.update { it.copy(isMutating = true, lastActionError = null, lastActionMessage = null) }
        actionJob = viewModelScope.launch {
            val result = call()
            if (epoch != connectionEpoch) return@launch
            result.onSuccess { updated ->
                mutableState.update { current ->
                    val nextHealthyCache = updated.toHealthyCacheIfValid()
                        ?: current.overview.serverHealthyCache
                        ?: current.overview.serverUpdate?.toHealthyCacheIfValid()
                    val failedMsg = if (updated.phase == ServerUpdatePhase.FAILED || !updated.installError.isNullOrBlank()) {
                        val ver = updated.preservedVersionAfterFailure
                        val err = updated.installError ?: "서버 업데이트에 실패했습니다."
                        if (ver != null) "$err (기존 버전 $ver 유지)" else "$err (기존 버전 유지 미확인)"
                    } else {
                        null
                    }
                    current.copy(
                        overview = current.overview.copy(
                            serverUpdate = updated,
                            serverHealthyCache = nextHealthyCache,
                            serverUpdateError = null,
                            serverUpdateErrorStatus = null,
                        ),
                        isMutating = false,
                        lastActionMessage = if (failedMsg == null) "서버 업데이트 요청을 전달했습니다" else null,
                        lastActionError = failedMsg,
                    )
                }
            }.onFailure { error ->
                if (error is UnauthorizedSessionException) {
                    sessionExpiry.expire(host)
                    mutableState.update {
                        it.copy(
                            isMutating = false,
                            authExpired = true,
                            lastActionMessage = null,
                            lastActionError = error.message,
                        )
                    }
                    return@onFailure
                }
                val blockReason = mapBlockReason(error)
                val message = error.message ?: "서버 원격 업데이트 요청을 실행하지 못했습니다"
                if (blockReason != null) {
                    val capabilityReason = (error as? UpdateActionException)?.reason
                    latchServerBlock(blockReason, message, capabilityReason)
                } else {
                    mutableState.update {
                        it.copy(
                            isMutating = false,
                            lastActionMessage = null,
                            lastActionError = message,
                        )
                    }
                }
            }
        }
    }

    private fun recordOfflineBlock() {
        mutableState.update {
            it.copy(
                isMutating = false,
                lastActionMessage = null,
                lastActionError = UpdateRemoteBlockReason.OFFLINE.detailKo,
                lastBlockedReason = UpdateRemoteBlockReason.OFFLINE,
            )
        }
    }

    private fun recordExpiredSession() {
        mutableState.update {
            it.copy(
                isMutating = false,
                authExpired = true,
                lastActionMessage = null,
                lastActionError = UnauthorizedSessionException().message,
            )
        }
    }

    private fun latchServerBlock(
        reason: UpdateRemoteBlockReason,
        message: String,
        capabilityReason: String? = null,
    ) {
        mutableState.update { current ->
            val updatedServer = current.overview.serverUpdate?.copy(remoteInstallBlockedReason = reason)
            val updatedAppCap = if (reason == UpdateRemoteBlockReason.CAPABILITY_DISABLED) {
                CapabilityDecision(CapabilityAvailability.UNAVAILABLE, capabilityReason)
            } else {
                current.overview.appSelfUpdateCapability
            }
            current.copy(
                overview = current.overview.copy(
                    serverUpdate = updatedServer,
                    serverRuntimeBlockReason = reason,
                    appSelfUpdateCapability = updatedAppCap,
                ),
                isMutating = false,
                lastActionMessage = null,
                lastActionError = message,
                lastBlockedReason = reason,
            )
        }
    }

    private fun latchProviderBlock(
        provider: ProviderId,
        access: RemoteUpdateAccess,
        reason: UpdateRemoteBlockReason,
        message: String,
        httpStatus: Int? = null,
    ) {
        mutableState.update { current ->
            val updatedTools = current.overview.providerCliTools.map { tool ->
                if (tool.provider == provider) {
                    tool.copy(
                        remoteUpdateAccess = access,
                        remoteBlockMessage = message,
                        probeHttpStatus = httpStatus ?: tool.probeHttpStatus,
                        probeError = if (access == RemoteUpdateAccess.CONFLICT_409 || access == RemoteUpdateAccess.OFFLINE_OR_ERROR) {
                            message
                        } else {
                            tool.probeError
                        },
                    )
                } else {
                    tool
                }
            }.toImmutableList()
            val updatedCliCap = if (reason == UpdateRemoteBlockReason.CAPABILITY_DISABLED) {
                CapabilityDecision(CapabilityAvailability.UNAVAILABLE)
            } else {
                current.overview.providersCliUpdateCapability
            }
            current.copy(
                overview = current.overview.copy(
                    providerCliTools = updatedTools,
                    providersCliUpdateCapability = updatedCliCap,
                ),
                isMutating = false,
                lastActionMessage = null,
                lastActionError = message,
                lastBlockedReason = reason,
            )
        }
    }

    private fun mergeOverview(
        previous: HostUpdatesOverview,
        incoming: HostUpdatesOverview,
        scope: String?,
    ): HostUpdatesOverview {
        val snapshotVerified = incoming.capabilitiesError == null
        val effectiveAppCap = if (snapshotVerified) {
            incoming.appSelfUpdateCapability
        } else {
            CapabilityDecision(CapabilityAvailability.UNKNOWN)
        }
        val effectiveCliCap = if (snapshotVerified) {
            incoming.providersCliUpdateCapability
        } else {
            CapabilityDecision(CapabilityAvailability.UNKNOWN)
        }
        val prevBlock = previous.serverRuntimeBlockReason ?: previous.serverUpdate?.remoteInstallBlockedReason
        val retainedRuntimeBlock = reconcilePreviousServerBlock(
            prevBlock = prevBlock,
            snapshotVerified = snapshotVerified,
            freshAppCap = effectiveAppCap,
            hostMode = incoming.hostMode,
            estopActive = incoming.estopActive,
            serverLoadSucceeded = incoming.serverUpdate != null && incoming.serverUpdateError == null,
        )
        val resolvedServerBlock = UpdateAccessPolicy.resolveServerRemoteInstallBlock(
            scope = scope,
            capability = effectiveAppCap,
            hostMode = incoming.hostMode,
            estopActive = incoming.estopActive,
            runtimeBlock = retainedRuntimeBlock,
        )
        val nextServerHealthyCache = incoming.serverUpdate?.toHealthyCacheIfValid()
            ?: previous.serverHealthyCache
            ?: previous.serverUpdate?.toHealthyCacheIfValid()
        val nextServerUpdate = incoming.serverUpdate?.copy(
            remoteInstallBlockedReason = resolvedServerBlock,
        )

        val prevByProvider = previous.providerCliTools.associateBy { it.provider }
        val keepPrevious = incoming.providers.entries.isEmpty()
        val incomingIds = incoming.providerCliTools.mapTo(mutableSetOf()) { it.provider }
        val unreported = previous.providerCliTools.filter { keepPrevious && it.provider !in incomingIds }.map { tool ->
            ProviderCliToolStatus(
                provider = tool.provider,
                providerName = tool.providerName,
                label = tool.label,
                remoteUpdateAccess = tool.remoteUpdateAccess,
            )
        }
        val mergedProviders = (incoming.providerCliTools + unreported).map { latestTool ->
            val prev = prevByProvider[latestTool.provider]
            val nextHealthyCache = latestTool.toHealthyCacheIfReady(incoming.setupCheckedAt)
                ?: prev?.lastHealthyCache
                ?: prev?.toHealthyCacheIfReady()
            val (resolvedAccess, policyMsg) = UpdateAccessPolicy.resolveProviderCliRemoteAccess(
                scope = scope,
                capability = effectiveCliCap,
                probeAccess = latestTool.remoteUpdateAccess,
            )
            latestTool.copy(
                lastHealthyCache = nextHealthyCache,
                remoteUpdateAccess = resolvedAccess,
                remoteBlockMessage = policyMsg ?: latestTool.remoteBlockMessage,
            )
        }.toImmutableList()

        val mergedSystemTools = if (incoming.setupError != null) {
            persistentListOf()
        } else {
            incoming.systemCliTools
        }

        return incoming.copy(
            serverUpdate = nextServerUpdate,
            serverHealthyCache = nextServerHealthyCache,
            serverRuntimeBlockReason = resolvedServerBlock,
            setupCompleted = incoming.setupCompleted ?: previous.setupCompleted,
            providerCliTools = mergedProviders,
            providers = if (keepPrevious) previous.providers else incoming.providers,
            systemCliTools = mergedSystemTools,
            appSelfUpdateCapability = effectiveAppCap,
            providersCliUpdateCapability = effectiveCliCap,
        )
    }

    private fun reconcilePreviousServerBlock(
        prevBlock: UpdateRemoteBlockReason?,
        snapshotVerified: Boolean,
        freshAppCap: CapabilityDecision,
        hostMode: String?,
        estopActive: Boolean?,
        serverLoadSucceeded: Boolean,
    ): UpdateRemoteBlockReason? = when (prevBlock) {
        null -> null
        UpdateRemoteBlockReason.OFFLINE ->
            if (snapshotVerified) null else prevBlock
        UpdateRemoteBlockReason.HOST_BOOT_HOLD ->
            if (snapshotVerified && hostMode != null && HostMode.fromWire(hostMode) == HostMode.NORMAL) null else prevBlock
        UpdateRemoteBlockReason.CONFLICT_409 ->
            if (snapshotVerified && serverLoadSucceeded) null else prevBlock
        UpdateRemoteBlockReason.ESTOP_ACTIVE ->
            if (estopActive == false) null else prevBlock
        UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN -> prevBlock
        UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED -> prevBlock
        UpdateRemoteBlockReason.READ_ONLY_SCOPE -> prevBlock
        UpdateRemoteBlockReason.CAPABILITY_DISABLED ->
            if (snapshotVerified && freshAppCap.availability == CapabilityAvailability.AVAILABLE) null else prevBlock
        UpdateRemoteBlockReason.CAPABILITY_UNKNOWN ->
            if (snapshotVerified && freshAppCap.availability == CapabilityAvailability.AVAILABLE) null else prevBlock
    }

    private fun mergeProviderTool(
        existing: List<ProviderCliToolStatus>,
        updated: ProviderCliToolStatus,
    ) = if (existing.any { it.provider == updated.provider }) {
        existing.map { item ->
            if (item.provider == updated.provider) {
                val prevHealthyCache = item.lastHealthyCache ?: item.toHealthyCacheIfReady()
                val nextInstallState = when {
                    !updated.installed -> if (item.brokenExecutables.isNotEmpty()) CliInstallState.BROKEN else CliInstallState.MISSING
                    updated.installState != CliInstallState.UNKNOWN -> updated.installState
                    item.installState == CliInstallState.BROKEN -> CliInstallState.BROKEN
                    else -> CliInstallState.READY
                }
                val runnable = updated.installed &&
                    nextInstallState != CliInstallState.BROKEN &&
                    nextInstallState != CliInstallState.MISSING &&
                    nextInstallState != CliInstallState.UNKNOWN
                val liveVersion = if (runnable) {
                    updated.currentVersion?.trim()?.takeIf { it.isNotEmpty() }
                } else {
                    null
                }
                val merged = item.copy(
                    installed = runnable,
                    installState = nextInstallState,
                    currentVersion = liveVersion,
                    lastHealthyCache = prevHealthyCache,
                    latestVersion = updated.latestVersion,
                    newVersionAvailable = if (runnable) updated.newVersionAvailable else false,
                    updatePhase = updated.updatePhase,
                    lastUpdate = updated.lastUpdate ?: item.lastUpdate,
                    afReinstallNeeded = updated.afReinstallNeeded,
                    afReinstallRoots = updated.afReinstallRoots,
                    remoteUpdateAccess = updated.remoteUpdateAccess,
                    remoteBlockMessage = updated.remoteBlockMessage,
                    probeHttpStatus = updated.probeHttpStatus,
                    probeError = updated.probeError,
                )
                val updatedHealthyCache = if (merged.lastUpdate?.outcome != CliUpdateOutcome.FAILED) {
                    merged.toHealthyCacheIfReady() ?: prevHealthyCache
                } else {
                    prevHealthyCache
                }
                merged.copy(lastHealthyCache = updatedHealthyCache)
            } else {
                item
            }
        }.toImmutableList()
    } else {
        (existing + updated).toImmutableList()
    }

    private fun summarizePartialError(overview: HostUpdatesOverview): String? {
        val parts = buildList {
            overview.serverUpdateError?.takeIf { it.isNotBlank() }?.let(::add)
            overview.setupError?.takeIf { it.isNotBlank() }?.let(::add)
            overview.capabilitiesError?.takeIf { it.isNotBlank() }?.let(::add)
            overview.providerCliTools.forEach { tool ->
                tool.probeError?.takeIf { it.isNotBlank() }?.let(::add)
                    ?: if (tool.remoteUpdateAccess == RemoteUpdateAccess.OFFLINE_OR_ERROR ||
                        tool.remoteUpdateAccess == RemoteUpdateAccess.CONFLICT_409
                    ) {
                        tool.remoteBlockMessage?.takeIf { it.isNotBlank() }?.let(::add)
                    } else {
                        null
                    }
            }
        }
        return parts.distinct().joinToString(" · ").takeIf { it.isNotBlank() }
    }

    private fun mapBlockReason(error: Throwable): UpdateRemoteBlockReason? = when (error) {
        is HostNotConnectedException -> UpdateRemoteBlockReason.OFFLINE
        is UpdateActionException -> when (error.kind) {
            UpdateActionFailureKind.FORBIDDEN_MOBILE_SCOPE -> UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN
            UpdateActionFailureKind.READ_ONLY_SCOPE -> UpdateRemoteBlockReason.READ_ONLY_SCOPE
            UpdateActionFailureKind.CAPABILITY_UNAVAILABLE -> UpdateRemoteBlockReason.CAPABILITY_DISABLED
            UpdateActionFailureKind.ESTOP_ACTIVE -> UpdateRemoteBlockReason.ESTOP_ACTIVE
            UpdateActionFailureKind.HOST_BOOT_HOLD -> UpdateRemoteBlockReason.HOST_BOOT_HOLD
            UpdateActionFailureKind.CONFLICT_409,
            UpdateActionFailureKind.PROVIDER_DISABLED,
            UpdateActionFailureKind.PROVIDER_NOT_INSTALLED,
            UpdateActionFailureKind.UPDATE_IN_PROGRESS,
            UpdateActionFailureKind.UPDATE_DEFERRED,
            -> UpdateRemoteBlockReason.CONFLICT_409
            UpdateActionFailureKind.OFFLINE -> UpdateRemoteBlockReason.OFFLINE
            UpdateActionFailureKind.SERVER_ERROR -> null
        }
        else -> null
    }

    private fun accessToBlockReason(access: RemoteUpdateAccess): UpdateRemoteBlockReason? = when (access) {
        RemoteUpdateAccess.SERVER_FORBIDDEN_403 -> UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN
        RemoteUpdateAccess.CONFLICT_409 -> UpdateRemoteBlockReason.CONFLICT_409
        RemoteUpdateAccess.MOBILE_POLICY_BLOCKED -> UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED
        RemoteUpdateAccess.CAPABILITY_UNAVAILABLE -> UpdateRemoteBlockReason.CAPABILITY_DISABLED
        RemoteUpdateAccess.CAPABILITY_UNKNOWN -> UpdateRemoteBlockReason.CAPABILITY_UNKNOWN
        RemoteUpdateAccess.READ_ONLY_BLOCKED -> UpdateRemoteBlockReason.READ_ONLY_SCOPE
        RemoteUpdateAccess.OFFLINE_OR_ERROR -> UpdateRemoteBlockReason.OFFLINE
        RemoteUpdateAccess.AVAILABLE -> null
    }

    private fun blockReasonToAccess(reason: UpdateRemoteBlockReason?): RemoteUpdateAccess? = when (reason) {
        UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN,
        UpdateRemoteBlockReason.ESTOP_ACTIVE,
        -> RemoteUpdateAccess.SERVER_FORBIDDEN_403
        UpdateRemoteBlockReason.CONFLICT_409,
        UpdateRemoteBlockReason.HOST_BOOT_HOLD,
        -> RemoteUpdateAccess.CONFLICT_409
        UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED -> RemoteUpdateAccess.MOBILE_POLICY_BLOCKED
        UpdateRemoteBlockReason.CAPABILITY_DISABLED -> RemoteUpdateAccess.CAPABILITY_UNAVAILABLE
        UpdateRemoteBlockReason.CAPABILITY_UNKNOWN -> RemoteUpdateAccess.CAPABILITY_UNKNOWN
        UpdateRemoteBlockReason.READ_ONLY_SCOPE -> RemoteUpdateAccess.READ_ONLY_BLOCKED
        UpdateRemoteBlockReason.OFFLINE -> RemoteUpdateAccess.OFFLINE_OR_ERROR
        null -> null
    }
}
