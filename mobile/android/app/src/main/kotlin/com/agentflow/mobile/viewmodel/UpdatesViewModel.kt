package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.BuildConfig
import com.agentflow.mobile.core.model.AndroidAppUpdateInfo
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
                lastActionError = if (refresh) null else it.lastActionError,
            )
        }
        loadJob = viewModelScope.launch {
            val result = updatesRepository.loadOverview(refresh = refresh)
            if (generation != loadGeneration || epoch != connectionEpoch) return@launch
            result.onSuccess { loaded ->
                mutableState.update { current ->
                    val mergedOverview = mergeOverviewPreservingVersions(current.overview, loaded)
                    current.copy(
                        overview = mergedOverview,
                        isLoading = false,
                        isRefreshing = false,
                        activeScope = host.scope,
                        lastActionMessage = if (refresh) "서버와 CLI 업데이트 상태를 다시 확인했습니다" else current.lastActionMessage,
                        lastActionError = null,
                        lastBlockedReason = null,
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
                            lastActionError = error.message,
                        )
                    }
                    return@onFailure
                }
                val blockReason = mapBlockReason(error)
                mutableState.update {
                    it.copy(
                        isLoading = false,
                        isRefreshing = false,
                        lastActionError = error.message ?: "업데이트 상태를 불러오지 못했습니다",
                        lastBlockedReason = blockReason ?: it.lastBlockedReason,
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
        if (UpdateAccessPolicy.isReadOnlyScope(host.scope)) {
            latchServerBlock(UpdateRemoteBlockReason.READ_ONLY_SCOPE, UpdateRemoteBlockReason.READ_ONLY_SCOPE.detailKo)
            return
        }
        val existingBlock = mutableState.value.overview.serverUpdate?.remoteInstallBlockedReason
        if (existingBlock != null) {
            latchServerBlock(existingBlock, existingBlock.detailKo)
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
        if (UpdateAccessPolicy.isReadOnlyScope(host.scope)) {
            latchServerBlock(UpdateRemoteBlockReason.READ_ONLY_SCOPE, UpdateRemoteBlockReason.READ_ONLY_SCOPE.detailKo)
            return
        }
        val existingBlock = mutableState.value.overview.serverUpdate?.remoteInstallBlockedReason
        if (existingBlock != null) {
            latchServerBlock(existingBlock, existingBlock.detailKo)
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
        if (UpdateAccessPolicy.isReadOnlyScope(host.scope)) {
            latchServerBlock(UpdateRemoteBlockReason.READ_ONLY_SCOPE, UpdateRemoteBlockReason.READ_ONLY_SCOPE.detailKo)
            return
        }
        val existingBlock = mutableState.value.overview.serverUpdate?.remoteInstallBlockedReason
        if (existingBlock != null) {
            latchServerBlock(existingBlock, existingBlock.detailKo)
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
        val existingTool = mutableState.value.overview.providerCliTools.firstOrNull { it.provider == provider }
        if (existingTool != null && existingTool.remoteUpdateAccess != RemoteUpdateAccess.AVAILABLE) {
            val reason = when (existingTool.remoteUpdateAccess) {
                RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED -> UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN
                RemoteUpdateAccess.CAPABILITY_UNAVAILABLE -> UpdateRemoteBlockReason.CAPABILITY_DISABLED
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
                    val mergedTools = mergeProviderToolPreservingVersion(current.overview.providerCliTools, updatedTool)
                    val failedDetail = if (updatedTool.lastUpdate?.outcome == CliUpdateOutcome.FAILED) {
                        val preserved = updatedTool.preservedVersionAfterFailure
                            ?: current.overview.providerCliTools.firstOrNull { it.provider == provider }?.currentVersion
                        if (!preserved.isNullOrBlank()) {
                            "${provider.displayName} 업데이트에 실패해 기존 버전($preserved)을 유지합니다."
                        } else {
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
                            lastActionError = error.message,
                        )
                    }
                    return@onFailure
                }
                val blockReason = mapBlockReason(error)
                val access = when (blockReason) {
                    UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN -> RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED
                    UpdateRemoteBlockReason.CAPABILITY_DISABLED -> RemoteUpdateAccess.CAPABILITY_UNAVAILABLE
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
                    val previousCurrent = current.overview.serverUpdate?.currentVersion.orEmpty()
                    val preserved = if (updated.currentVersion.isNotBlank()) updated else updated.copy(currentVersion = previousCurrent)
                    val failedMsg = if (preserved.phase == ServerUpdatePhase.FAILED || !preserved.installError.isNullOrBlank()) {
                        val ver = preserved.currentVersion.takeIf { it.isNotBlank() }
                        val err = preserved.installError ?: "서버 업데이트에 실패했습니다."
                        if (ver != null) "$err (기존 버전 $ver 유지)" else err
                    } else {
                        null
                    }
                    current.copy(
                        overview = current.overview.copy(serverUpdate = preserved),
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
                            lastActionError = error.message,
                        )
                    }
                    return@onFailure
                }
                val blockReason = mapBlockReason(error)
                val message = error.message ?: "서버 원격 업데이트 요청을 실행하지 못했습니다"
                if (blockReason != null) {
                    latchServerBlock(blockReason, message)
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

    private fun latchServerBlock(reason: UpdateRemoteBlockReason, message: String) {
        mutableState.update { current ->
            val updatedServer = current.overview.serverUpdate?.copy(remoteInstallBlockedReason = reason)
            current.copy(
                overview = current.overview.copy(serverUpdate = updatedServer),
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
            current.copy(
                overview = current.overview.copy(providerCliTools = updatedTools),
                isMutating = false,
                lastActionMessage = null,
                lastActionError = message,
                lastBlockedReason = reason,
            )
        }
    }

    private fun mergeOverviewPreservingVersions(
        previous: HostUpdatesOverview,
        incoming: HostUpdatesOverview,
    ): HostUpdatesOverview {
        val incomingServer = incoming.serverUpdate
        val mergedServer = when {
            incomingServer != null -> {
                val prevBlock = previous.serverUpdate?.remoteInstallBlockedReason
                val currentVer = incomingServer.currentVersion.ifBlank {
                    previous.serverUpdate?.currentVersion.orEmpty()
                }
                incomingServer.copy(
                    currentVersion = currentVer,
                    remoteInstallBlockedReason = incomingServer.remoteInstallBlockedReason ?: prevBlock,
                )
            }
            else -> previous.serverUpdate
        }
        val prevByProvider = previous.providerCliTools.associateBy { it.provider }
        val mergedProviders = if (incoming.providerCliTools.isEmpty()) {
            previous.providerCliTools
        } else {
            incoming.providerCliTools.map { tool ->
                val prev = prevByProvider[tool.provider]
                if (tool.currentVersion.isNullOrBlank() && prev?.currentVersion != null) {
                    tool.copy(currentVersion = prev.currentVersion)
                } else {
                    tool
                }
            }.toImmutableList()
        }
        return incoming.copy(
            serverUpdate = mergedServer,
            providerCliTools = mergedProviders,
        )
    }

    private fun mergeProviderToolPreservingVersion(
        existing: List<ProviderCliToolStatus>,
        updated: ProviderCliToolStatus,
    ) = if (existing.any { it.provider == updated.provider }) {
        existing.map { item ->
            if (item.provider == updated.provider) {
                item.copy(
                    installed = updated.installed || item.installed,
                    currentVersion = updated.currentVersion?.takeIf { it.isNotBlank() } ?: item.currentVersion,
                    latestVersion = updated.latestVersion,
                    newVersionAvailable = updated.newVersionAvailable,
                    updatePhase = updated.updatePhase,
                    lastUpdate = updated.lastUpdate ?: item.lastUpdate,
                    afReinstallNeeded = updated.afReinstallNeeded,
                    afReinstallRoots = updated.afReinstallRoots,
                    remoteUpdateAccess = updated.remoteUpdateAccess,
                    remoteBlockMessage = updated.remoteBlockMessage,
                )
            } else {
                item
            }
        }.toImmutableList()
    } else {
        (existing + updated).toImmutableList()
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
