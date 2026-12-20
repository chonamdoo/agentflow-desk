package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BrokenCliExecutable
import com.agentflow.mobile.core.model.CapabilityAvailability
import com.agentflow.mobile.core.model.CapabilityDecision
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.CliPostUpdateCheckStatus
import com.agentflow.mobile.core.model.CliProviderId
import com.agentflow.mobile.core.model.CliUpdateCheckStatus
import com.agentflow.mobile.core.model.CliUpdateOutcome
import com.agentflow.mobile.core.model.CliUpdatePhase
import com.agentflow.mobile.core.model.HostUpdatesOverview
import com.agentflow.mobile.core.model.ProviderCliAutoUpdateReadOnly
import com.agentflow.mobile.core.model.ProviderCliLastUpdate
import com.agentflow.mobile.core.model.ProviderCliPostUpdateCheckSummary
import com.agentflow.mobile.core.model.ProviderCliToolStatus
import com.agentflow.mobile.core.model.RemoteUpdateAccess
import com.agentflow.mobile.core.model.ServerDeskUpdateStatus
import com.agentflow.mobile.core.model.ServerInstallSource
import com.agentflow.mobile.core.model.ServerInstalledVersion
import com.agentflow.mobile.core.model.ServerUpdateMode
import com.agentflow.mobile.core.model.ServerUpdatePhase
import com.agentflow.mobile.core.model.SystemCliToolStatus
import com.agentflow.mobile.core.model.UpdateAccessPolicy
import com.agentflow.mobile.core.model.UpdateActionException
import com.agentflow.mobile.core.model.UpdateActionFailureKind
import com.agentflow.mobile.core.model.UpdateRemoteBlockReason
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.ApiErrorDetailDto
import com.agentflow.mobile.core.network.dto.BrokenExecutableDto
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.MobileCliUpdateSummaryItemDto
import com.agentflow.mobile.core.network.dto.ProviderCliUpdateRecordDto
import com.agentflow.mobile.core.network.dto.ProviderCliUpdateStatusDto
import com.agentflow.mobile.core.network.dto.ServerUpdateInstallRequestDto
import com.agentflow.mobile.core.network.dto.ServerUpdateStatusDto
import com.agentflow.mobile.core.network.dto.SetupCheckDto
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.UpdatesRepository
import java.io.IOException
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.SerializationException
import retrofit2.Response

internal object UpdatesMapper {
    const val CAPABILITY_APP_SELF_UPDATE = "app.self_update"
    const val CAPABILITY_PROVIDERS_CLI_UPDATE = "providers.cli_update"

    fun parseCapability(
        capabilities: CapabilitiesSnapshotDto?,
        capabilityId: String,
    ): CapabilityDecision {
        if (capabilities == null || capabilities.schema != 1) {
            return CapabilityDecision(CapabilityAvailability.UNKNOWN)
        }
        val entry = capabilities.items[capabilityId]
            ?: return CapabilityDecision(CapabilityAvailability.UNAVAILABLE, "absent")
        return when (entry.state.trim().lowercase()) {
            "available" -> CapabilityDecision(CapabilityAvailability.AVAILABLE)
            "unavailable" -> CapabilityDecision(
                availability = CapabilityAvailability.UNAVAILABLE,
                reason = entry.reason?.trim()?.takeIf { it.isNotEmpty() },
            )
            else -> CapabilityDecision(CapabilityAvailability.UNKNOWN)
        }
    }

    fun mapServerUpdateStatus(
        dto: ServerUpdateStatusDto,
        scope: String?,
        appSelfUpdateCapability: CapabilityDecision = CapabilityDecision(),
        hostMode: String? = null,
        estopActive: Boolean? = null,
        runtimeBlockedReason: UpdateRemoteBlockReason? = null,
    ): ServerDeskUpdateStatus {
        val effectiveCurrent = dto.current.trim().ifEmpty { dto.currentVersion?.trim().orEmpty() }
        val checkError = dto.error?.trim()?.takeIf { it.isNotEmpty() }
        val installError = dto.installError?.trim()?.takeIf { it.isNotEmpty() }
        val resolvedBlock = UpdateAccessPolicy.resolveServerRemoteInstallBlock(
            scope = scope,
            capability = appSelfUpdateCapability,
            hostMode = hostMode,
            estopActive = estopActive,
            runtimeBlock = runtimeBlockedReason,
        )
        return ServerDeskUpdateStatus(
            currentVersion = effectiveCurrent,
            latestVersion = dto.latest?.trim()?.takeIf { it.isNotEmpty() },
            updateAvailable = (dto.updateAvailable || dto.available) && dto.enabled && checkError == null,
            checkEnabled = dto.enabled,
            mode = ServerUpdateMode.fromWire(dto.mode),
            source = ServerInstallSource.fromWire(dto.source),
            phase = ServerUpdatePhase.fromWire(dto.state),
            targetVersion = dto.target?.trim()?.takeIf { it.isNotEmpty() },
            progressMessage = dto.progress?.trim()?.takeIf { it.isNotEmpty() },
            checkError = checkError,
            installError = installError,
            checkedAt = dto.checkedAt?.trim()?.takeIf { it.isNotEmpty() },
            manualUpdateCommand = dto.command.trim(),
            canRestart = dto.canRestart,
            restartCommand = dto.restartCommand.trim(),
            installedVersions = dto.installed.map { item ->
                ServerInstalledVersion(
                    version = item.version.trim(),
                    isCurrent = item.current,
                    isValid = item.valid,
                )
            }.toImmutableList(),
            rollbackTo = dto.rollbackTo?.trim()?.takeIf { it.isNotEmpty() },
            canRollback = dto.canRollback,
            warning = dto.warning?.trim()?.takeIf { it.isNotEmpty() },
            remoteInstallBlockedReason = resolvedBlock,
        )
    }

    fun mapBrokenExecutables(items: List<BrokenExecutableDto>): List<BrokenCliExecutable> =
        items.map { item ->
            BrokenCliExecutable(
                path = item.path.trim(),
                code = item.code?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: "unknown",
                reason = item.reason.trim().ifEmpty { "실행 파일 검증 실패" },
                target = item.target?.trim()?.takeIf { it.isNotEmpty() },
            )
        }

    fun mapInstallState(check: SetupCheckDto?): CliInstallState {
        if (check == null) return CliInstallState.UNKNOWN
        if (!check.installed && check.broken.isNotEmpty()) return CliInstallState.BROKEN
        if (!check.installed) return CliInstallState.MISSING
        if (check.state.equals("error", ignoreCase = true)) return CliInstallState.BROKEN
        if (check.loggedIn == false ||
            check.state.equals("missing", ignoreCase = true) ||
            check.state.equals("warn", ignoreCase = true) ||
            check.state.equals("warning", ignoreCase = true)
        ) {
            return CliInstallState.WARNING
        }
        return CliInstallState.READY
    }

    fun mapLastUpdate(dto: ProviderCliUpdateRecordDto?): ProviderCliLastUpdate? {
        if (dto == null) return null
        return ProviderCliLastUpdate(
            startedAt = dto.startedAt.trim(),
            finishedAt = dto.finishedAt.trim(),
            outcome = CliUpdateOutcome.fromWire(dto.outcome),
            beforeVersion = dto.beforeVersion?.trim()?.takeIf { it.isNotEmpty() },
            afterVersion = dto.afterVersion?.trim()?.takeIf { it.isNotEmpty() },
            exitCode = dto.exitCode,
            detail = dto.detail?.trim().orEmpty(),
            trigger = dto.trigger?.trim()?.takeIf { it.isNotEmpty() },
            targetVersion = dto.targetVersion?.trim()?.takeIf { it.isNotEmpty() },
            outcomeDetail = dto.outcomeDetail?.trim()?.takeIf { it.isNotEmpty() },
            failureClass = dto.failureClass?.trim()?.takeIf { it.isNotEmpty() },
        )
    }

    fun mapProviderCliTool(
        provider: CliProviderId,
        scope: String?,
        cliUpdateCapability: CapabilityDecision,
        setupCheck: SetupCheckDto?,
        updateDto: ProviderCliUpdateStatusDto?,
        probeAccess: RemoteUpdateAccess,
        probeMessage: String?,
        probeHttpStatus: Int? = null,
        probeError: String? = null,
        setupFailed: Boolean = false,
        setupCheckedAt: String? = null,
    ): ProviderCliToolStatus {
        val broken = mapBrokenExecutables(setupCheck?.broken.orEmpty()).toImmutableList()
        val lastUpdate = mapLastUpdate(updateDto?.lastUpdate)
        val explicitNotInstalled = (setupCheck != null && !setupCheck.installed) ||
            (updateDto != null && !updateDto.installed)
        val hasSetupVsProbeConflict = setupCheck != null && updateDto != null && setupCheck.installed && !updateDto.installed
        val installState = when {
            broken.isNotEmpty() && explicitNotInstalled -> CliInstallState.BROKEN
            setupCheck != null && setupCheck.state.equals("error", ignoreCase = true) -> CliInstallState.BROKEN
            explicitNotInstalled -> CliInstallState.MISSING
            setupCheck != null -> mapInstallState(setupCheck)
            setupFailed -> CliInstallState.UNKNOWN
            updateDto == null -> CliInstallState.UNKNOWN
            updateDto.installed -> CliInstallState.READY
            else -> CliInstallState.MISSING
        }
        val installed = when {
            explicitNotInstalled -> false
            installState == CliInstallState.BROKEN ||
                installState == CliInstallState.MISSING ||
                installState == CliInstallState.UNKNOWN -> false
            setupCheck != null && updateDto != null -> setupCheck.installed && updateDto.installed
            setupCheck != null -> setupCheck.installed
            updateDto != null -> updateDto.installed
            else -> false
        }
        val runnable = installed &&
            installState != CliInstallState.BROKEN &&
            installState != CliInstallState.MISSING &&
            installState != CliInstallState.UNKNOWN
        val setupVersion = setupCheck?.version?.trim()?.takeIf { it.isNotEmpty() }
        val updateVersion = updateDto?.currentVersion?.trim()?.takeIf { it.isNotEmpty() }
        val resolvedCurrentVersion = when {
            !runnable -> null
            updateDto != null -> updateVersion
            else -> setupVersion
        }
        val unconfirmedObservedVersion = when {
            hasSetupVsProbeConflict -> setupVersion
            setupFailed && updateDto != null && updateDto.installed -> updateVersion
            runnable && updateDto != null && updateVersion == null -> setupVersion
            else -> null
        }
        val (resolvedAccess, policyMsg) = UpdateAccessPolicy.resolveProviderCliRemoteAccess(
            scope = scope,
            capability = cliUpdateCapability,
            probeAccess = probeAccess,
        )
        val baseStatus = ProviderCliToolStatus(
            provider = provider,
            label = setupCheck?.label?.trim()?.takeIf { it.isNotEmpty() } ?: provider.displayName,
            installState = installState,
            installed = installed,
            currentVersion = resolvedCurrentVersion,
            unconfirmedObservedVersion = unconfirmedObservedVersion,
            executablePath = if (runnable) setupCheck?.executablePath?.trim()?.takeIf { it.isNotEmpty() } else null,
            loggedIn = if (runnable) setupCheck?.loggedIn else null,
            setupMessage = setupCheck?.message?.trim().orEmpty(),
            setupDetail = setupCheck?.detail?.trim()?.takeIf { it.isNotEmpty() },
            brokenExecutables = broken,
            latestVersion = updateDto?.latestVersion?.trim()?.takeIf { it.isNotEmpty() },
            newVersionAvailable = if (runnable) updateDto?.newVersionAvailable else false,
            checkStatus = CliUpdateCheckStatus.fromWire(
                raw = updateDto?.checkStatus,
                newVersionAvailable = if (runnable) updateDto?.newVersionAvailable else false,
                latestVersion = updateDto?.latestVersion,
            ),
            latestPublishedAt = updateDto?.latestPublishedAt?.trim()?.takeIf { it.isNotEmpty() },
            checkedAt = updateDto?.checkedAt?.trim()?.takeIf { it.isNotEmpty() },
            installMethod = updateDto?.installMethod?.trim()?.takeIf { it.isNotEmpty() },
            autoUpdate = updateDto?.autoUpdate?.let { auto ->
                ProviderCliAutoUpdateReadOnly(
                    enabled = auto.enabled,
                    effectiveEnabled = auto.effectiveEnabled,
                    eligible = auto.eligible,
                    deferReason = auto.deferReason?.trim()?.takeIf { it.isNotEmpty() },
                    nextEligibleAt = auto.nextEligibleAt?.trim()?.takeIf { it.isNotEmpty() },
                    retryCount = auto.retryCount,
                    maxRetries = auto.maxRetries,
                    autoPausedReason = auto.autoPausedReason?.trim()?.takeIf { it.isNotEmpty() },
                )
            },
            postUpdateCheck = updateDto?.postUpdateCheck?.let { check ->
                ProviderCliPostUpdateCheckSummary(
                    status = CliPostUpdateCheckStatus.fromWire(check.status),
                    issues = check.issues.map(String::trim).filter(String::isNotEmpty).toImmutableList(),
                )
            },
            updatePhase = CliUpdatePhase.fromWire(updateDto?.state),
            lastUpdate = lastUpdate,
            afReinstallNeeded = updateDto?.afReinstallNeeded ?: false,
            afReinstallRoots = updateDto?.afReinstallRoots?.toImmutableList(),
            remoteUpdateAccess = resolvedAccess,
            remoteBlockMessage = policyMsg ?: probeMessage,
            probeHttpStatus = probeHttpStatus,
            probeError = probeError,
        )
        val healthyCache = baseStatus.toHealthyCacheIfReady(checkedAt = setupCheckedAt)
        return baseStatus.copy(lastHealthyCache = healthyCache)
    }

    fun mapSystemCliTool(check: SetupCheckDto): SystemCliToolStatus =
        SystemCliToolStatus(
            id = check.id.trim(),
            label = check.label.trim().ifEmpty { check.id.trim() },
            installState = mapInstallState(check),
            installed = check.installed,
            version = if (check.installed) check.version?.trim()?.takeIf { it.isNotEmpty() } else null,
            executablePath = if (check.installed) check.executablePath?.trim()?.takeIf { it.isNotEmpty() } else null,
            loggedIn = if (check.installed) check.loggedIn else null,
            message = check.message.trim(),
            brokenExecutables = mapBrokenExecutables(check.broken).toImmutableList(),
        )

    fun translateHttpError(
        httpStatus: Int,
        detail: ApiErrorDetailDto?,
        fallbackMessage: String,
    ): UpdateActionException {
        val code = detail?.code?.trim()?.lowercase()
        val serverMessage = detail?.message?.trim()?.takeIf { it.isNotEmpty() }
        val capability = detail?.capability?.trim()?.takeIf { it.isNotEmpty() }
        val reason = detail?.reason?.trim()?.takeIf { it.isNotEmpty() }
        val deferReason = detail?.deferReason?.trim()?.takeIf { it.isNotEmpty() }

        return when {
            code == "estop_active" -> UpdateActionException(
                kind = UpdateActionFailureKind.ESTOP_ACTIVE,
                code = code,
                httpStatus = httpStatus,
                message = "전체 정지가 켜져 있어 업데이트를 시작할 수 없습니다 (HTTP $httpStatus).",
            )
            code == "capability_unavailable" -> UpdateActionException(
                kind = UpdateActionFailureKind.CAPABILITY_UNAVAILABLE,
                code = code,
                httpStatus = httpStatus,
                capability = capability,
                reason = reason,
                message = if (capability != null) {
                    "서버에서 원격 업데이트 기능($capability)이 비활성화되어 있습니다 (HTTP $httpStatus)."
                } else {
                    UpdateRemoteBlockReason.CAPABILITY_DISABLED.detailKo
                },
            )
            code == "host_boot_hold" -> UpdateActionException(
                kind = UpdateActionFailureKind.HOST_BOOT_HOLD,
                code = code,
                httpStatus = httpStatus,
                message = "호스트가 보류 상태여서 업데이트를 시작할 수 없습니다 (HTTP $httpStatus).",
            )
            code == "provider_disabled" -> UpdateActionException(
                kind = UpdateActionFailureKind.PROVIDER_DISABLED,
                code = code,
                httpStatus = httpStatus,
                message = "이 프로바이더가 꺼져 있어 업데이트할 수 없습니다 (HTTP $httpStatus).",
            )
            code == "provider_not_installed" -> UpdateActionException(
                kind = UpdateActionFailureKind.PROVIDER_NOT_INSTALLED,
                code = code,
                httpStatus = httpStatus,
                message = "프로바이더 CLI가 설치되어 있지 않거나 깨져 있어 업데이트할 수 없습니다 (HTTP $httpStatus).",
            )
            code == "provider_update_in_progress" -> UpdateActionException(
                kind = UpdateActionFailureKind.UPDATE_IN_PROGRESS,
                code = code,
                httpStatus = httpStatus,
                message = "이미 이 프로바이더의 CLI 업데이트가 진행 중입니다 (HTTP $httpStatus).",
            )
            code == "provider_update_deferred" -> {
                val msg = when (deferReason) {
                    "af_run_active" -> "진행 중인 af 작업이 있어 업데이트를 미뤘습니다 (af_run_active, HTTP $httpStatus)."
                    "provider_turn_running" -> "이 프로바이더의 실행 중인 턴이 있어 업데이트를 미뤘습니다 (provider_turn_running, HTTP $httpStatus)."
                    else -> serverMessage ?: "현재 작업이 진행 중이어서 업데이트를 미뤘습니다 (HTTP $httpStatus)."
                }
                UpdateActionException(
                    kind = UpdateActionFailureKind.UPDATE_DEFERRED,
                    code = code,
                    httpStatus = httpStatus,
                    deferReason = deferReason,
                    message = msg,
                )
            }
            httpStatus == 409 -> UpdateActionException(
                kind = UpdateActionFailureKind.CONFLICT_409,
                code = code ?: "conflict",
                httpStatus = httpStatus,
                message = serverMessage ?: "요청이 현재 서버 상태와 충돌해 보류되었습니다 (HTTP 409).",
            )
            httpStatus == 403 || code == "forbidden" -> UpdateActionException(
                kind = UpdateActionFailureKind.FORBIDDEN_MOBILE_SCOPE,
                code = code ?: "forbidden",
                httpStatus = httpStatus,
                message = UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN.detailKo,
            )
            else -> UpdateActionException(
                kind = UpdateActionFailureKind.SERVER_ERROR,
                code = code,
                httpStatus = httpStatus,
                message = serverMessage ?: "$fallbackMessage (HTTP $httpStatus)",
            )
        }
    }
}

@Singleton
class UpdatesRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : UpdatesRepository {

    override suspend fun loadOverview(refresh: Boolean): Result<HostUpdatesOverview> = executeGuarded { host ->
        val scope = host.scope
        val updatesRefreshParam = if (refresh && !UpdateAccessPolicy.isReadOnlyScope(scope)) 1 else null
        val setupRefreshParam = if (refresh) 1 else null

        var appSelfUpdateCap = CapabilityDecision()
        var providersCliUpdateCap = CapabilityDecision()
        var capabilitiesError: String? = null
        var hostMode: String? = null
        var estopActive: Boolean? = null
        var snapshotSucceeded = false
        var sawIoError = false

        try {
            val snapRes = api.getSnapshot()
            if (snapRes.code() == 401) throw UnauthorizedSessionException()
            val body = snapRes.body()
            if (snapRes.isSuccessful && body != null) {
                snapshotSucceeded = true
                hostMode = body.hostMode?.trim()?.takeIf { it.isNotEmpty() }
                appSelfUpdateCap = UpdatesMapper.parseCapability(
                    body.capabilities,
                    UpdatesMapper.CAPABILITY_APP_SELF_UPDATE,
                )
                providersCliUpdateCap = UpdatesMapper.parseCapability(
                    body.capabilities,
                    UpdatesMapper.CAPABILITY_PROVIDERS_CLI_UPDATE,
                )
            } else {
                val err = parseApiError(snapRes.errorBody()?.string())
                if (err?.code.equals("unauthorized", ignoreCase = true)) {
                    throw UnauthorizedSessionException()
                }
                capabilitiesError = UpdatesMapper.translateHttpError(
                    httpStatus = snapRes.code(),
                    detail = err,
                    fallbackMessage = "서버 기능 표지를 불러오지 못했습니다",
                ).message
            }
        } catch (ce: CancellationException) {
            throw ce
        } catch (unauth: UnauthorizedSessionException) {
            throw unauth
        } catch (_: IOException) {
            sawIoError = true
            capabilitiesError = "호스트에 연결하지 못해 기능 표지를 확인하지 못했습니다."
        } catch (_: SerializationException) {
            capabilitiesError = "서버 기능 표지 응답 형식이 올바르지 않습니다."
        }

        try {
            val botsStatusRes = api.getBotsStatus()
            if (botsStatusRes.code() == 401) throw UnauthorizedSessionException()
            if (botsStatusRes.isSuccessful) {
                estopActive = botsStatusRes.body()?.estop
            }
        } catch (ce: CancellationException) {
            throw ce
        } catch (unauth: UnauthorizedSessionException) {
            throw unauth
        } catch (_: IOException) {
            sawIoError = true
        } catch (_: SerializationException) {
        }

        var serverUpdate: ServerDeskUpdateStatus? = null
        var serverCliSummary: List<MobileCliUpdateSummaryItemDto>? = null
        var serverUpdateError: String? = null
        var serverUpdateErrorStatus: Int? = null
        var updatesSucceeded = false
        try {
            val updatesResponse = api.getServerUpdates(refresh = updatesRefreshParam)
            if (updatesResponse.code() == 401) throw UnauthorizedSessionException()
            val body = updatesResponse.body()
            if (updatesResponse.isSuccessful && body != null) {
                updatesSucceeded = true
                serverCliSummary = body.cliUpdateSummary
                serverUpdate = UpdatesMapper.mapServerUpdateStatus(
                    dto = body,
                    scope = scope,
                    appSelfUpdateCapability = appSelfUpdateCap,
                    hostMode = hostMode,
                    estopActive = estopActive,
                )
            } else {
                val err = parseApiError(updatesResponse.errorBody()?.string())
                if (err?.code.equals("unauthorized", ignoreCase = true)) {
                    throw UnauthorizedSessionException()
                }
                serverUpdateErrorStatus = updatesResponse.code()
                serverUpdateError = UpdatesMapper.translateHttpError(
                    httpStatus = updatesResponse.code(),
                    detail = err,
                    fallbackMessage = "서버 업데이트 상태를 불러오지 못했습니다",
                ).message
            }
        } catch (ce: CancellationException) {
            throw ce
        } catch (unauth: UnauthorizedSessionException) {
            throw unauth
        } catch (_: IOException) {
            sawIoError = true
            serverUpdateError = "호스트에 연결하지 못했습니다. 네트워크 상태를 확인한 뒤 다시 시도해 주세요."
        } catch (_: SerializationException) {
            serverUpdateError = "서버 업데이트 응답 형식이 올바르지 않습니다."
        }

        var setupCheckedAt: String? = null
        var setupReady: Boolean? = null
        var setupError: String? = null
        var setupSucceeded = false
        val setupByProvider = mutableMapOf<CliProviderId, SetupCheckDto>()
        val systemTools = mutableListOf<SystemCliToolStatus>()
        val setupWarnings = mutableListOf<String>()

        try {
            val setupResponse = api.getSetupStatus(refresh = setupRefreshParam)
            if (setupResponse.code() == 401) throw UnauthorizedSessionException()
            val body = setupResponse.body()
            if (setupResponse.isSuccessful && body != null) {
                setupSucceeded = true
                setupCheckedAt = body.checkedAt.trim().takeIf { it.isNotEmpty() }
                setupReady = body.ready
                body.checks.forEach { check ->
                    val provider = CliProviderId.fromWire(check.id)
                    if (provider != null) {
                        setupByProvider[provider] = check
                    } else if (check.id.isNotBlank()) {
                        systemTools += UpdatesMapper.mapSystemCliTool(check)
                    }
                }
                body.warnings.forEach { warning ->
                    val text = warning.message.trim()
                    if (text.isNotEmpty()) setupWarnings += text
                }
            } else {
                val err = parseApiError(setupResponse.errorBody()?.string())
                if (err?.code.equals("unauthorized", ignoreCase = true)) {
                    throw UnauthorizedSessionException()
                }
                setupError = UpdatesMapper.translateHttpError(
                    httpStatus = setupResponse.code(),
                    detail = err,
                    fallbackMessage = "CLI 설치 진단을 불러오지 못했습니다",
                ).message
            }
        } catch (ce: CancellationException) {
            throw ce
        } catch (unauth: UnauthorizedSessionException) {
            throw unauth
        } catch (_: IOException) {
            sawIoError = true
            setupError = "CLI 설치 진단 응답을 받지 못했습니다. 연결 상태를 확인하세요."
        } catch (_: SerializationException) {
            setupError = "CLI 설치 진단 응답 형식이 올바르지 않습니다."
        }

        if (!updatesSucceeded && !setupSucceeded && !snapshotSucceeded) {
            throw UpdateActionException(
                kind = if (sawIoError) UpdateActionFailureKind.OFFLINE else UpdateActionFailureKind.SERVER_ERROR,
                code = if (sawIoError) "network_error" else "load_failed",
                message = serverUpdateError
                    ?: setupError
                    ?: capabilitiesError
                    ?: "호스트에 연결하지 못했습니다. 네트워크 상태를 확인한 뒤 다시 시도해 주세요.",
            )
        }

        val summaryByProvider = serverCliSummary
            ?.mapNotNull { item ->
                val provider = CliProviderId.fromWire(item.provider) ?: return@mapNotNull null
                provider to item
            }
            ?.toMap()
            .orEmpty()

        val isMobile = UpdateAccessPolicy.isMobileScope(scope)
        val providerTools = CliProviderId.entries.map { provider ->
            val summaryItem = summaryByProvider[provider]
            if (summaryItem != null) {
                val cleanCurrent = summaryItem.currentVersion?.trim()?.takeIf { it.isNotEmpty() }
                val cleanLatest = summaryItem.latestVersion?.trim()?.takeIf { it.isNotEmpty() }
                val rawState = summaryItem.displayState?.trim()?.lowercase()
                val isUpdating = rawState == "updating"
                val checkStatus = CliUpdateCheckStatus.fromMobileSummaryDisplayState(
                    raw = rawState,
                    currentVersion = cleanCurrent,
                    latestVersion = cleanLatest,
                )
                val (resolvedAccess, policyMsg) = UpdateAccessPolicy.resolveProviderCliRemoteAccess(
                    scope = scope,
                    capability = providersCliUpdateCap,
                    probeAccess = if (UpdateAccessPolicy.isReadOnlyScope(scope)) {
                        RemoteUpdateAccess.READ_ONLY_BLOCKED
                    } else {
                        RemoteUpdateAccess.MOBILE_POLICY_BLOCKED
                    },
                )
                ProviderCliToolStatus(
                    provider = provider,
                    label = setupByProvider[provider]?.label?.trim()?.takeIf { it.isNotEmpty() }
                        ?: provider.displayName,
                    installState = if (cleanCurrent != null) CliInstallState.READY else CliInstallState.UNKNOWN,
                    installed = cleanCurrent != null,
                    currentVersion = cleanCurrent,
                    latestVersion = cleanLatest,
                    newVersionAvailable = when (checkStatus) {
                        CliUpdateCheckStatus.UPDATE_AVAILABLE -> true
                        CliUpdateCheckStatus.UP_TO_DATE -> false
                        else -> null
                    },
                    checkStatus = checkStatus,
                    checkedAt = summaryItem.checkedAt?.trim()?.takeIf { it.isNotEmpty() },
                    updatePhase = if (isUpdating) CliUpdatePhase.UPDATING else CliUpdatePhase.IDLE,
                    remoteUpdateAccess = resolvedAccess,
                    remoteBlockMessage = policyMsg,
                )
            } else if (isMobile) {
                val base = UpdatesMapper.mapProviderCliTool(
                    provider = provider,
                    scope = scope,
                    cliUpdateCapability = providersCliUpdateCap,
                    setupCheck = setupByProvider[provider],
                    updateDto = null,
                    probeAccess = if (UpdateAccessPolicy.isReadOnlyScope(scope)) {
                        RemoteUpdateAccess.READ_ONLY_BLOCKED
                    } else {
                        RemoteUpdateAccess.MOBILE_POLICY_BLOCKED
                    },
                    probeMessage = null,
                    probeHttpStatus = null,
                    probeError = null,
                    setupFailed = setupError != null,
                    setupCheckedAt = setupCheckedAt,
                )
                base.copy(
                    executablePath = null,
                    checkStatus = CliUpdateCheckStatus.CHECK_ON_HOST,
                )
            } else {
                fetchProviderToolStatus(
                    provider = provider,
                    scope = scope,
                    cliUpdateCapability = providersCliUpdateCap,
                    setupCheck = setupByProvider[provider],
                    setupFailed = setupError != null,
                    setupCheckedAt = setupCheckedAt,
                )
            }
        }.toImmutableList()

        HostUpdatesOverview(
            serverUpdate = serverUpdate,
            serverHealthyCache = serverUpdate?.toHealthyCacheIfValid(),
            serverUpdateError = serverUpdateError,
            serverUpdateErrorStatus = serverUpdateErrorStatus,
            serverRuntimeBlockReason = serverUpdate?.remoteInstallBlockedReason,
            setupCheckedAt = setupCheckedAt,
            setupReady = setupReady,
            providerCliTools = providerTools,
            systemCliTools = systemTools.toImmutableList(),
            setupWarnings = setupWarnings.toImmutableList(),
            setupError = setupError,
            appSelfUpdateCapability = appSelfUpdateCap,
            providersCliUpdateCapability = providersCliUpdateCap,
            capabilitiesError = capabilitiesError,
            hostMode = hostMode,
            estopActive = estopActive,
        )
    }

    override suspend fun installServerUpdate(
        version: String?,
        restart: Boolean?,
    ): Result<ServerDeskUpdateStatus> = executeGuarded { host ->
        guardWritableScope(host.scope)
        val response = api.installServerUpdate(
            ServerUpdateInstallRequestDto(version = version, restart = restart),
        )
        val body = requireSuccessBody(response, "서버 원격 설치를 실행하지 못했습니다")
        UpdatesMapper.mapServerUpdateStatus(
            dto = body,
            scope = host.scope,
            appSelfUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
        )
    }

    override suspend fun restartServerUpdate(): Result<ServerDeskUpdateStatus> = executeGuarded { host ->
        guardWritableScope(host.scope)
        val response = api.restartServerUpdate()
        val body = requireSuccessBody(response, "서버 원격 재시작을 실행하지 못했습니다")
        UpdatesMapper.mapServerUpdateStatus(
            dto = body,
            scope = host.scope,
            appSelfUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
        )
    }

    override suspend fun rollbackServerUpdate(): Result<ServerDeskUpdateStatus> = executeGuarded { host ->
        guardWritableScope(host.scope)
        val response = api.rollbackServerUpdate()
        val body = requireSuccessBody(response, "서버 이전 버전 복원을 실행하지 못했습니다")
        UpdatesMapper.mapServerUpdateStatus(
            dto = body,
            scope = host.scope,
            appSelfUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
        )
    }

    override suspend fun triggerProviderCliUpdate(
        provider: CliProviderId,
    ): Result<ProviderCliToolStatus> = executeGuarded { host ->
        guardWritableScope(host.scope)
        if (UpdateAccessPolicy.isMobileScope(host.scope)) {
            throw UpdateActionException(
                kind = UpdateActionFailureKind.FORBIDDEN_MOBILE_SCOPE,
                code = "forbidden",
                httpStatus = 403,
                message = "모바일에서는 제공자 CLI 업데이트를 실행할 수 없습니다. 데스크톱에서 진행하세요.",
            )
        }
        val response = api.triggerProviderCliUpdate(provider.wire)
        val body = requireSuccessBody(response, "${provider.displayName} 원격 업데이트를 시작하지 못했습니다")
        UpdatesMapper.mapProviderCliTool(
            provider = provider,
            scope = host.scope,
            cliUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            setupCheck = null,
            updateDto = body,
            probeAccess = RemoteUpdateAccess.AVAILABLE,
            probeMessage = null,
            probeHttpStatus = response.code(),
        )
    }

    private suspend fun fetchProviderToolStatus(
        provider: CliProviderId,
        scope: String?,
        cliUpdateCapability: CapabilityDecision,
        setupCheck: SetupCheckDto?,
        setupFailed: Boolean,
        setupCheckedAt: String?,
    ): ProviderCliToolStatus {
        return try {
            val response = api.getProviderCliUpdate(provider.wire)
            if (response.code() == 401) throw UnauthorizedSessionException()
            val body = response.body()
            if (response.isSuccessful && body != null) {
                UpdatesMapper.mapProviderCliTool(
                    provider = provider,
                    scope = scope,
                    cliUpdateCapability = cliUpdateCapability,
                    setupCheck = setupCheck,
                    updateDto = body,
                    probeAccess = RemoteUpdateAccess.AVAILABLE,
                    probeMessage = null,
                    probeHttpStatus = response.code(),
                    probeError = null,
                    setupFailed = setupFailed,
                    setupCheckedAt = setupCheckedAt,
                )
            } else {
                val detail = parseApiError(response.errorBody()?.string())
                if (detail?.code.equals("unauthorized", ignoreCase = true)) {
                    throw UnauthorizedSessionException()
                }
                val translated = UpdatesMapper.translateHttpError(
                    httpStatus = response.code(),
                    detail = detail,
                    fallbackMessage = "CLI 업데이트 상태를 불러오지 못했습니다",
                )
                val (probeAccess, probeMsg, probeErr) = when (translated.kind) {
                    UpdateActionFailureKind.CAPABILITY_UNAVAILABLE -> Triple(
                        RemoteUpdateAccess.CAPABILITY_UNAVAILABLE,
                        translated.message,
                        null,
                    )
                    UpdateActionFailureKind.FORBIDDEN_MOBILE_SCOPE,
                    UpdateActionFailureKind.ESTOP_ACTIVE,
                    -> Triple(
                        RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                        translated.message,
                        null,
                    )
                    UpdateActionFailureKind.HOST_BOOT_HOLD,
                    UpdateActionFailureKind.CONFLICT_409,
                    UpdateActionFailureKind.PROVIDER_DISABLED,
                    UpdateActionFailureKind.PROVIDER_NOT_INSTALLED,
                    UpdateActionFailureKind.UPDATE_IN_PROGRESS,
                    UpdateActionFailureKind.UPDATE_DEFERRED,
                    -> Triple(
                        RemoteUpdateAccess.CONFLICT_409,
                        translated.message,
                        translated.message,
                    )
                    else -> Triple(
                        RemoteUpdateAccess.OFFLINE_OR_ERROR,
                        translated.message,
                        translated.message,
                    )
                }
                UpdatesMapper.mapProviderCliTool(
                    provider = provider,
                    scope = scope,
                    cliUpdateCapability = cliUpdateCapability,
                    setupCheck = setupCheck,
                    updateDto = null,
                    probeAccess = probeAccess,
                    probeMessage = probeMsg,
                    probeHttpStatus = response.code(),
                    probeError = probeErr,
                    setupFailed = setupFailed,
                    setupCheckedAt = setupCheckedAt,
                )
            }
        } catch (ce: CancellationException) {
            throw ce
        } catch (unauth: UnauthorizedSessionException) {
            throw unauth
        } catch (_: IOException) {
            val err = "CLI 업데이트 상태 연결에 실패했습니다."
            UpdatesMapper.mapProviderCliTool(
                provider = provider,
                scope = scope,
                cliUpdateCapability = cliUpdateCapability,
                setupCheck = setupCheck,
                updateDto = null,
                probeAccess = RemoteUpdateAccess.OFFLINE_OR_ERROR,
                probeMessage = err,
                probeHttpStatus = null,
                probeError = err,
                setupFailed = setupFailed,
                setupCheckedAt = setupCheckedAt,
            )
        } catch (_: SerializationException) {
            val err = "CLI 업데이트 상태 응답 형식이 올바르지 않습니다."
            UpdatesMapper.mapProviderCliTool(
                provider = provider,
                scope = scope,
                cliUpdateCapability = cliUpdateCapability,
                setupCheck = setupCheck,
                updateDto = null,
                probeAccess = RemoteUpdateAccess.OFFLINE_OR_ERROR,
                probeMessage = err,
                probeHttpStatus = null,
                probeError = err,
                setupFailed = setupFailed,
                setupCheckedAt = setupCheckedAt,
            )
        }
    }

    private fun guardWritableScope(scope: String?) {
        if (UpdateAccessPolicy.isReadOnlyScope(scope)) {
            throw UpdateActionException(
                kind = UpdateActionFailureKind.READ_ONLY_SCOPE,
                code = "read_only_scope",
                httpStatus = 403,
                message = UpdateRemoteBlockReason.READ_ONLY_SCOPE.detailKo,
            )
        }
    }

    private fun <T> requireSuccessBody(response: Response<T>, fallbackMessage: String): T {
        if (response.code() == 401) {
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val parsed = parseApiError(response.errorBody()?.string())
            if (parsed?.code.equals("unauthorized", ignoreCase = true)) {
                throw UnauthorizedSessionException()
            }
            throw UpdatesMapper.translateHttpError(response.code(), parsed, fallbackMessage)
        }
        return body
    }

    private suspend fun <T> executeGuarded(
        block: suspend (com.agentflow.mobile.core.model.HostProfile) -> T,
    ): Result<T> = try {
        val host = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        Result.success(block(host))
    } catch (ce: CancellationException) {
        throw ce
    } catch (known: UpdateActionException) {
        Result.failure(known)
    } catch (notConnected: HostNotConnectedException) {
        Result.failure(notConnected)
    } catch (unauth: UnauthorizedSessionException) {
        Result.failure(unauth)
    } catch (_: IOException) {
        Result.failure(
            UpdateActionException(
                kind = UpdateActionFailureKind.OFFLINE,
                code = "network_error",
                message = "호스트에 연결하지 못했습니다. 네트워크 상태를 확인한 뒤 다시 시도해 주세요.",
            ),
        )
    } catch (_: SerializationException) {
        Result.failure(
            UpdateActionException(
                kind = UpdateActionFailureKind.SERVER_ERROR,
                code = "invalid_response",
                message = "서버 응답 형식이 올바르지 않습니다.",
            ),
        )
    }
}
