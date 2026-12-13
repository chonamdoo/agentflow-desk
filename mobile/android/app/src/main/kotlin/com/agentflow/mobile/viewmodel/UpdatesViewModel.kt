package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.BuildConfig
import com.agentflow.mobile.core.model.AndroidAppUpdateInfo
import com.agentflow.mobile.core.model.CapabilityAvailability
import com.agentflow.mobile.core.model.CapabilityDecision
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.CliProviderId
import com.agentflow.mobile.core.model.CliUpdateOutcome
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
                isLoading = !refresh && it.overview.serverUpdate == null && it.overview.providerCliTools.isEmpty(),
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
                    val resolvedBlock = merged.serverUpdate?.remoteInstallBlockedReason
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
                    val hasPriorSetup = current.overview.providerCliTools.any {
                        it.installState != CliInstallState.UNKNOWN
                    }
                    val cachedOverview = current.overview.copy(
                        serverUpdateError = errMsg,
                        serverUpdateCached = current.overview.serverUpdate != null,
                        setupError = errMsg,
                        setupCached = hasPriorSetup,
                        appSelfUpdateCapability = CapabilityDecision(CapabilityAvailability.UNKNOWN),
                        providersCliUpdateCapability = CapabilityDecision(CapabilityAvailability.UNKNOWN),
                        capabilitiesError = errMsg,
                    )
                    current.copy(
                        overview = cachedOverview,
                        isLoading = false,
                        isRefreshing = false,
                        lastActionMessage = null,
                        lastActionError = errMsg,
                        lastBlockedReason = blockReason ?: current.lastBlockedReason,
                    )
                }
            }
        }
    }

    fun refreshCheck() = load(refresh = true)

    fun requestServerInstall(version: String? = null, restart: Boolean? = null) {
        val host = hostRepository.activeProfile.value
        if (host == null) {
            recordOfflineBlock()
            return
        }
        if (sessionExpiry.isExpired(host)) {
            recordExpiredSession()
            return
        }
        val block = resolveEffectiveServerBlock(host.scope, mutableState.value.overview)
        if (block != null) {
            latchServerBlock(block, block.detailKo)
            return
        }
        launchServerMutation(host) {
            updatesRepository.installServerUpdate(version = version, restart = restart)
        }
    }

    fun requestServerRestart() {
        val host = hostRepository.activeProfile.value
        if (host == null) {
            recordOfflineBlock()
            return
        }
        if (sessionExpiry.isExpired(host)) {
            recordExpiredSession()
            return
        }
        val block = resolveEffectiveServerBlock(host.scope, mutableState.value.overview)
        if (block != null) {
            latchServerBlock(block, block.detailKo)
            return
        }
        launchServerMutation(host) {
            updatesRepository.restartServerUpdate()
        }
    }

    fun requestServerRollback() {
        val host = hostRepository.activeProfile.value
        if (host == null) {
            recordOfflineBlock()
            return
        }
        if (sessionExpiry.isExpired(host)) {
            recordExpiredSession()
            return
        }
        val block = resolveEffectiveServerBlock(host.scope, mutableState.value.overview)
        if (block != null) {
            latchServerBlock(block, block.detailKo)
            return
        }
        launchServerMutation(host) {
            updatesRepository.rollbackServerUpdate()
        }
    }

    fun requestProviderCliUpdate(provider: CliProviderId) {
        val host = hostRepository.activeProfile.value
        if (host == null) {
            recordOfflineBlock()
            return
        }
        if (sessionExpiry.isExpired(host)) {
            recordExpiredSession()
            return
        }
        if (UpdateAccessPolicy.isReadOnlyScope(host.scope)) {
            latchProviderBlock(
                provider = provider,
                access = RemoteUpdateAccess.READ_ONLY_BLOCKED,
                reason = UpdateRemoteBlockReason.READ_ONLY_SCOPE,
                message = UpdateRemoteBlockReason.READ_ONLY_SCOPE.detailKo,
            )
            return
        }
        if (UpdateAccessPolicy.isMobileScope(host.scope)) {
            val existingTool = mutableState.value.overview.providerCliTools.firstOrNull { it.provider == provider }
            val (access, reason) = if (existingTool?.remoteUpdateAccess == RemoteUpdateAccess.SERVER_FORBIDDEN_403) {
                RemoteUpdateAccess.SERVER_FORBIDDEN_403 to UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN
            } else {
                RemoteUpdateAccess.MOBILE_POLICY_BLOCKED to UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED
            }
            latchProviderBlock(provider, access, reason, reason.detailKo)
            return
        }
        val cliCap = mutableState.value.overview.providersCliUpdateCapability
        if (!cliCap.isAvailable) {
            val (access, reason) = if (cliCap.availability == CapabilityAvailability.UNAVAILABLE) {
                RemoteUpdateAccess.CAPABILITY_UNAVAILABLE to UpdateRemoteBlockReason.CAPABILITY_DISABLED
            } else {
                RemoteUpdateAccess.CAPABILITY_UNKNOWN to UpdateRemoteBlockReason.CAPABILITY_UNKNOWN
            }
            latchProviderBlock(provider, access, reason, reason.detailKo)
            return
        }
        val existingTool = mutableState.value.overview.providerCliTools.firstOrNull { it.provider == provider }
        if (existingTool != null && existingTool.remoteUpdateAccess != RemoteUpdateAccess.AVAILABLE) {
            val reason = when (existingTool.remoteUpdateAccess) {
                RemoteUpdateAccess.SERVER_FORBIDDEN_403 -> UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN
                RemoteUpdateAccess.MOBILE_POLICY_BLOCKED -> UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED
                RemoteUpdateAccess.CAPABILITY_UNAVAILABLE -> UpdateRemoteBlockReason.CAPABILITY_DISABLED
                RemoteUpdateAccess.CAPABILITY_UNKNOWN -> UpdateRemoteBlockReason.CAPABILITY_UNKNOWN
                RemoteUpdateAccess.READ_ONLY_BLOCKED -> UpdateRemoteBlockReason.READ_ONLY_SCOPE
                RemoteUpdateAccess.OFFLINE_OR_ERROR -> UpdateRemoteBlockReason.OFFLINE
                RemoteUpdateAccess.AVAILABLE -> null
            }
            val msg = existingTool.remoteBlockMessage ?: reason?.detailKo ?: "원격 CLI 업데이트가 차단되었습니다."
            mutableState.update {
                it.copy(
                    lastActionMessage = null,
                    lastActionError = msg,
                    lastBlockedReason = reason,
                )
            }
            return
        }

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
                                "${provider.displayName} 업데이트에 실패해 기존 버전($preserved)을 유지합니다."
                            !mergedTarget.isCurrentlyRunnable ->
                                "${provider.displayName} 업데이트에 실패했고 현재 실행 가능한 설치를 확인하지 못했습니다."
                            else ->
                                "${provider.displayName} 업데이트에 실패했습니다."
                        }
                    } else {
                        null
                    }
                    current.copy(
                        overview = current.overview.copy(providerCliTools = mergedTools),
                        isMutating = false,
                        lastActionMessage = if (failedDetail == null) "${provider.displayName} 업데이트를 요청했습니다" else null,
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
                val access = when (blockReason) {
                    UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN -> RemoteUpdateAccess.SERVER_FORBIDDEN_403
                    UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED -> RemoteUpdateAccess.MOBILE_POLICY_BLOCKED
                    UpdateRemoteBlockReason.CAPABILITY_DISABLED -> RemoteUpdateAccess.CAPABILITY_UNAVAILABLE
                    UpdateRemoteBlockReason.CAPABILITY_UNKNOWN -> RemoteUpdateAccess.CAPABILITY_UNKNOWN
                    UpdateRemoteBlockReason.READ_ONLY_SCOPE -> RemoteUpdateAccess.READ_ONLY_BLOCKED
                    else -> null
                }
                val message = error.message ?: "${provider.displayName} 업데이트를 시작하지 못했습니다"
                if (access != null && blockReason != null) {
                    latchProviderBlock(provider, access, blockReason, message)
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
        runtimeBlock = overview.serverUpdate?.remoteInstallBlockedReason,
    )

    private fun launchServerMutation(
        host: com.agentflow.mobile.core.model.HostProfile,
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
                    val prevObserved = current.overview.serverUpdate?.currentVersion?.takeIf { it.isNotBlank() }
                        ?: current.overview.serverUpdate?.previousObservedVersion
                    val nextStatus = if (updated.currentVersion.isNotBlank()) {
                        updated.copy(previousObservedVersion = prevObserved)
                    } else {
                        updated.copy(
                            currentVersion = "",
                            previousObservedVersion = prevObserved,
                        )
                    }
                    val failedMsg = if (nextStatus.phase == ServerUpdatePhase.FAILED || !nextStatus.installError.isNullOrBlank()) {
                        val ver = nextStatus.preservedVersionAfterFailure
                        val err = nextStatus.installError ?: "서버 업데이트에 실패했습니다."
                        if (ver != null) "$err (기존 버전 $ver 유지)" else "$err (기존 버전 유지 미확인)"
                    } else {
                        null
                    }
                    current.copy(
                        overview = current.overview.copy(serverUpdate = nextStatus, serverUpdateCached = false),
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
        provider: CliProviderId,
        access: RemoteUpdateAccess,
        reason: UpdateRemoteBlockReason,
        message: String,
    ) {
        mutableState.update { current ->
            val updatedTools = current.overview.providerCliTools.map { tool ->
                if (tool.provider == provider) {
                    tool.copy(
                        remoteUpdateAccess = access,
                        remoteBlockMessage = message,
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
        val prevBlock = previous.serverUpdate?.remoteInstallBlockedReason
        val retainedRuntimeBlock = reconcilePreviousServerBlock(
            prevBlock = prevBlock,
            snapshotVerified = snapshotVerified,
            freshAppCap = effectiveAppCap,
            hostMode = incoming.hostMode,
            estopActive = incoming.estopActive,
        )
        val incomingServer = incoming.serverUpdate
        val previousServer = previous.serverUpdate
        val (mergedServer, serverCached) = if (incomingServer != null) {
            val prevObserved = previousServer?.currentVersion?.takeIf { it.isNotBlank() }
                ?: previousServer?.previousObservedVersion
            val resolvedBlock = UpdateAccessPolicy.resolveServerRemoteInstallBlock(
                scope = scope,
                capability = effectiveAppCap,
                hostMode = incoming.hostMode,
                estopActive = incoming.estopActive,
                runtimeBlock = retainedRuntimeBlock,
            )
            incomingServer.copy(
                previousObservedVersion = prevObserved,
                remoteInstallBlockedReason = resolvedBlock,
            ) to false
        } else if (previousServer != null) {
            val resolvedBlock = UpdateAccessPolicy.resolveServerRemoteInstallBlock(
                scope = scope,
                capability = effectiveAppCap,
                hostMode = incoming.hostMode,
                estopActive = incoming.estopActive,
                runtimeBlock = retainedRuntimeBlock,
            )
            previousServer.copy(remoteInstallBlockedReason = resolvedBlock) to true
        } else {
            null to false
        }

        val prevByProvider = previous.providerCliTools.associateBy { it.provider }
        val hasPriorGoodSetup = previous.providerCliTools.any { it.installState != CliInstallState.UNKNOWN }
        val (mergedProviders, setupCached) = if (incoming.setupError != null && hasPriorGoodSetup) {
            previous.providerCliTools.map { prev ->
                val incomingProbe = incoming.providerCliTools.firstOrNull { it.provider == prev.provider }
                val (resolvedAccess, policyMsg) = UpdateAccessPolicy.resolveProviderCliRemoteAccess(
                    scope = scope,
                    capability = effectiveCliCap,
                    probeAccess = incomingProbe?.remoteUpdateAccess ?: prev.remoteUpdateAccess,
                )
                prev.copy(
                    remoteUpdateAccess = resolvedAccess,
                    remoteBlockMessage = policyMsg ?: incomingProbe?.remoteBlockMessage ?: prev.remoteBlockMessage,
                    probeError = incomingProbe?.probeError,
                )
            }.toImmutableList() to true
        } else {
            incoming.providerCliTools.map { tool ->
                val prev = prevByProvider[tool.provider]
                val prevObserved = tool.previousObservedVersion?.takeIf { it.isNotBlank() }
                    ?: prev?.currentVersion?.takeIf { it.isNotBlank() }
                    ?: prev?.previousObservedVersion?.takeIf { it.isNotBlank() }
                val (resolvedAccess, policyMsg) = UpdateAccessPolicy.resolveProviderCliRemoteAccess(
                    scope = scope,
                    capability = effectiveCliCap,
                    probeAccess = tool.remoteUpdateAccess,
                )
                if (!tool.isCurrentlyRunnable && prevObserved != null) {
                    tool.copy(
                        currentVersion = null,
                        previousObservedVersion = prevObserved,
                        remoteUpdateAccess = resolvedAccess,
                        remoteBlockMessage = policyMsg ?: tool.remoteBlockMessage,
                    )
                } else {
                    tool.copy(
                        previousObservedVersion = prevObserved,
                        remoteUpdateAccess = resolvedAccess,
                        remoteBlockMessage = policyMsg ?: tool.remoteBlockMessage,
                    )
                }
            }.toImmutableList() to false
        }

        val mergedSystemTools = if (incoming.setupError != null && previous.systemCliTools.isNotEmpty()) {
            previous.systemCliTools
        } else {
            incoming.systemCliTools
        }

        return incoming.copy(
            serverUpdate = mergedServer,
            serverUpdateCached = serverCached,
            providerCliTools = mergedProviders,
            systemCliTools = mergedSystemTools,
            setupCached = setupCached,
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
    ): UpdateRemoteBlockReason? = when (prevBlock) {
        null -> null
        UpdateRemoteBlockReason.OFFLINE ->
            if (snapshotVerified) null else prevBlock
        UpdateRemoteBlockReason.HOST_BOOT_HOLD ->
            if (snapshotVerified && hostMode != null && !hostMode.equals("boot_hold", ignoreCase = true)) null else prevBlock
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
                val prevObserved = item.currentVersion?.takeIf { it.isNotBlank() } ?: item.previousObservedVersion
                val runnable = updated.isCurrentlyRunnable
                val nextInstallState = when {
                    updated.installState != CliInstallState.UNKNOWN -> updated.installState
                    updated.installed -> item.installState
                    else -> if (item.brokenExecutables.isNotEmpty()) CliInstallState.BROKEN else CliInstallState.MISSING
                }
                val liveVersion = if (runnable) {
                    updated.currentVersion?.takeIf { it.isNotBlank() }
                } else {
                    null
                }
                item.copy(
                    installed = updated.installed,
                    installState = nextInstallState,
                    currentVersion = liveVersion,
                    previousObservedVersion = prevObserved,
                    latestVersion = updated.latestVersion,
                    newVersionAvailable = updated.newVersionAvailable,
                    updatePhase = updated.updatePhase,
                    lastUpdate = updated.lastUpdate ?: item.lastUpdate,
                    afReinstallNeeded = updated.afReinstallNeeded,
                    afReinstallRoots = updated.afReinstallRoots,
                    remoteUpdateAccess = updated.remoteUpdateAccess,
                    remoteBlockMessage = updated.remoteBlockMessage,
                    probeError = updated.probeError,
                )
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
                    ?: if (tool.remoteUpdateAccess == RemoteUpdateAccess.OFFLINE_OR_ERROR) {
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
            UpdateActionFailureKind.OFFLINE -> UpdateRemoteBlockReason.OFFLINE
            else -> null
        }
        else -> null
    }
}
