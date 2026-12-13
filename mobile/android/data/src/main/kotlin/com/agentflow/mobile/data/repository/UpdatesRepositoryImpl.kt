package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BrokenCliExecutable
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.CliProviderId
import com.agentflow.mobile.core.model.CliUpdateOutcome
import com.agentflow.mobile.core.model.CliUpdatePhase
import com.agentflow.mobile.core.model.HostUpdatesOverview
import com.agentflow.mobile.core.model.ProviderCliLastUpdate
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
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.SerializationException
import retrofit2.Response

internal object UpdatesMapper {
    fun mapServerUpdateStatus(
        dto: ServerUpdateStatusDto,
        scope: String?,
        blockedReason: UpdateRemoteBlockReason? = null,
    ): ServerDeskUpdateStatus {
        val effectiveCurrent = dto.current.trim().ifEmpty { dto.currentVersion?.trim().orEmpty() }
        val effectiveBlocked = blockedReason ?: if (UpdateAccessPolicy.isReadOnlyScope(scope)) {
            UpdateRemoteBlockReason.READ_ONLY_SCOPE
        } else {
            null
        }
        return ServerDeskUpdateStatus(
            currentVersion = effectiveCurrent,
            latestVersion = dto.latest?.trim()?.takeIf { it.isNotEmpty() },
            updateAvailable = dto.updateAvailable || dto.available,
            checkEnabled = dto.enabled,
            mode = ServerUpdateMode.fromWire(dto.mode),
            source = ServerInstallSource.fromWire(dto.source),
            phase = ServerUpdatePhase.fromWire(dto.state),
            targetVersion = dto.target?.trim()?.takeIf { it.isNotEmpty() },
            progressMessage = dto.progress?.trim()?.takeIf { it.isNotEmpty() },
            checkError = dto.error?.trim()?.takeIf { it.isNotEmpty() },
            installError = dto.installError?.trim()?.takeIf { it.isNotEmpty() },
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
            remoteInstallBlockedReason = effectiveBlocked,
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
        if (!check.installed || check.state.equals("missing", ignoreCase = true)) return CliInstallState.MISSING
        if (check.state.equals("error", ignoreCase = true)) return CliInstallState.BROKEN
        if (check.state.equals("warn", ignoreCase = true) || check.state.equals("warning", ignoreCase = true)) {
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
            detail = dto.detail.trim(),
        )
    }

    fun mapProviderCliTool(
        provider: CliProviderId,
        setupCheck: SetupCheckDto?,
        updateDto: ProviderCliUpdateStatusDto?,
        remoteUpdateAccess: RemoteUpdateAccess,
        remoteBlockMessage: String?,
    ): ProviderCliToolStatus {
        val broken = mapBrokenExecutables(setupCheck?.broken.orEmpty()).toImmutableList()
        val lastUpdate = mapLastUpdate(updateDto?.lastUpdate)
        val installed = setupCheck?.installed ?: updateDto?.installed ?: false
        val installState = when {
            setupCheck != null -> mapInstallState(setupCheck)
            updateDto == null -> CliInstallState.UNKNOWN
            updateDto.installed -> CliInstallState.READY
            else -> CliInstallState.MISSING
        }
        val resolvedCurrentVersion = updateDto?.currentVersion?.trim()?.takeIf { it.isNotEmpty() }
            ?: setupCheck?.version?.trim()?.takeIf { it.isNotEmpty() }
            ?: lastUpdate?.beforeVersion?.takeIf { it.isNotEmpty() }
        return ProviderCliToolStatus(
            provider = provider,
            label = setupCheck?.label?.trim()?.takeIf { it.isNotEmpty() } ?: provider.displayName,
            installState = installState,
            installed = installed,
            currentVersion = resolvedCurrentVersion,
            executablePath = setupCheck?.executablePath?.trim()?.takeIf { it.isNotEmpty() },
            loggedIn = setupCheck?.loggedIn,
            setupMessage = setupCheck?.message?.trim().orEmpty(),
            setupDetail = setupCheck?.detail?.trim()?.takeIf { it.isNotEmpty() },
            brokenExecutables = broken,
            latestVersion = updateDto?.latestVersion?.trim()?.takeIf { it.isNotEmpty() },
            newVersionAvailable = updateDto?.newVersionAvailable,
            updatePhase = CliUpdatePhase.fromWire(updateDto?.state),
            lastUpdate = lastUpdate,
            afReinstallNeeded = updateDto?.afReinstallNeeded ?: false,
            afReinstallRoots = updateDto?.afReinstallRoots?.toImmutableList(),
            remoteUpdateAccess = remoteUpdateAccess,
            remoteBlockMessage = remoteBlockMessage,
        )
    }

    fun mapSystemCliTool(check: SetupCheckDto): SystemCliToolStatus =
        SystemCliToolStatus(
            id = check.id.trim(),
            label = check.label.trim().ifEmpty { check.id.trim() },
            installState = mapInstallState(check),
            installed = check.installed,
            version = check.version?.trim()?.takeIf { it.isNotEmpty() },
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
        val deferReason = detail?.deferReason?.trim()?.takeIf { it.isNotEmpty() }

        return when {
            code == "estop_active" -> UpdateActionException(
                kind = UpdateActionFailureKind.ESTOP_ACTIVE,
                code = code,
                httpStatus = httpStatus,
                message = "전체 정지가 켜져 있어 업데이트를 시작할 수 없습니다.",
            )
            httpStatus == 403 || code == "forbidden" -> UpdateActionException(
                kind = UpdateActionFailureKind.FORBIDDEN_MOBILE_SCOPE,
                code = code ?: "forbidden",
                httpStatus = httpStatus,
                message = UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN.detailKo,
            )
            httpStatus == 503 || code == "capability_unavailable" -> UpdateActionException(
                kind = UpdateActionFailureKind.CAPABILITY_UNAVAILABLE,
                code = code ?: "capability_unavailable",
                httpStatus = httpStatus,
                capability = capability,
                message = if (capability != null) {
                    "서버에서 원격 업데이트 기능($capability)이 비활성화되어 있습니다 (HTTP 503)."
                } else {
                    UpdateRemoteBlockReason.CAPABILITY_DISABLED.detailKo
                },
            )
            code == "host_boot_hold" -> UpdateActionException(
                kind = UpdateActionFailureKind.HOST_BOOT_HOLD,
                code = code,
                httpStatus = httpStatus,
                message = "호스트가 보류 상태여서 업데이트를 시작할 수 없습니다.",
            )
            code == "provider_disabled" -> UpdateActionException(
                kind = UpdateActionFailureKind.PROVIDER_DISABLED,
                code = code,
                httpStatus = httpStatus,
                message = "이 프로바이더가 꺼져 있어 업데이트할 수 없습니다.",
            )
            code == "provider_not_installed" -> UpdateActionException(
                kind = UpdateActionFailureKind.PROVIDER_NOT_INSTALLED,
                code = code,
                httpStatus = httpStatus,
                message = "프로바이더 CLI가 설치되어 있지 않거나 깨져 있어 업데이트할 수 없습니다.",
            )
            code == "provider_update_in_progress" -> UpdateActionException(
                kind = UpdateActionFailureKind.UPDATE_IN_PROGRESS,
                code = code,
                httpStatus = httpStatus,
                message = "이미 이 프로바이더의 CLI 업데이트가 진행 중입니다.",
            )
            code == "provider_update_deferred" -> {
                val msg = when (deferReason) {
                    "af_run_active" -> "진행 중인 af 작업이 있어 업데이트를 미뤘습니다 (af_run_active)."
                    "provider_turn_running" -> "이 프로바이더의 실행 중인 턴이 있어 업데이트를 미뤘습니다 (provider_turn_running)."
                    else -> serverMessage ?: "현재 작업이 진행 중이어서 업데이트를 미뤘습니다."
                }
                UpdateActionException(
                    kind = UpdateActionFailureKind.UPDATE_DEFERRED,
                    code = code,
                    httpStatus = httpStatus,
                    deferReason = deferReason,
                    message = msg,
                )
            }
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
        val refreshParam = if (refresh) 1 else null
        val scope = host.scope

        var serverUpdate: ServerDeskUpdateStatus? = null
        var serverUpdateError: String? = null
        try {
            val updatesResponse = api.getServerUpdates(refresh = refreshParam)
            if (updatesResponse.code() == 401) throw UnauthorizedSessionException()
            val body = updatesResponse.body()
            if (updatesResponse.isSuccessful && body != null) {
                serverUpdate = UpdatesMapper.mapServerUpdateStatus(body, scope)
            } else {
                val err = parseApiError(updatesResponse.errorBody()?.string())
                if (err?.code.equals("unauthorized", ignoreCase = true)) {
                    throw UnauthorizedSessionException()
                }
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
            serverUpdateError = "호스트에 연결하지 못했습니다. 네트워크 상태를 확인한 뒤 다시 시도해 주세요."
        } catch (_: SerializationException) {
            serverUpdateError = "서버 업데이트 응답 형식이 올바르지 않습니다."
        }

        var setupCheckedAt: String? = null
        var setupReady: Boolean? = null
        var setupError: String? = null
        val setupByProvider = mutableMapOf<CliProviderId, SetupCheckDto>()
        val systemTools = mutableListOf<SystemCliToolStatus>()
        val setupWarnings = mutableListOf<String>()

        try {
            val setupResponse = api.getSetupStatus(refresh = refreshParam)
            if (setupResponse.code() == 401) throw UnauthorizedSessionException()
            val body = setupResponse.body()
            if (setupResponse.isSuccessful && body != null) {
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
            setupError = "CLI 설치 진단 응답을 받지 못했습니다. 연결 상태를 확인하세요."
        } catch (_: SerializationException) {
            setupError = "CLI 설치 진단 응답 형식이 올바르지 않습니다."
        }

        val providerTools = CliProviderId.entries.map { provider ->
            fetchProviderToolStatus(
                provider = provider,
                scope = scope,
                setupCheck = setupByProvider[provider],
            )
        }.toImmutableList()

        HostUpdatesOverview(
            serverUpdate = serverUpdate,
            serverUpdateError = serverUpdateError,
            setupCheckedAt = setupCheckedAt,
            setupReady = setupReady,
            providerCliTools = providerTools,
            systemCliTools = systemTools.toImmutableList(),
            setupWarnings = setupWarnings.toImmutableList(),
            setupError = setupError,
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
        UpdatesMapper.mapServerUpdateStatus(body, host.scope)
    }

    override suspend fun restartServerUpdate(): Result<ServerDeskUpdateStatus> = executeGuarded { host ->
        guardWritableScope(host.scope)
        val response = api.restartServerUpdate()
        val body = requireSuccessBody(response, "서버 원격 재시작을 실행하지 못했습니다")
        UpdatesMapper.mapServerUpdateStatus(body, host.scope)
    }

    override suspend fun rollbackServerUpdate(): Result<ServerDeskUpdateStatus> = executeGuarded { host ->
        guardWritableScope(host.scope)
        val response = api.rollbackServerUpdate()
        val body = requireSuccessBody(response, "서버 이전 버전 복원을 실행하지 못했습니다")
        UpdatesMapper.mapServerUpdateStatus(body, host.scope)
    }

    override suspend fun triggerProviderCliUpdate(
        provider: CliProviderId,
    ): Result<ProviderCliToolStatus> = executeGuarded { host ->
        guardWritableScope(host.scope)
        val response = api.triggerProviderCliUpdate(provider.wire)
        val body = requireSuccessBody(response, "${provider.displayName} 원격 업데이트를 시작하지 못했습니다")
        UpdatesMapper.mapProviderCliTool(
            provider = provider,
            setupCheck = null,
            updateDto = body,
            remoteUpdateAccess = RemoteUpdateAccess.AVAILABLE,
            remoteBlockMessage = null,
        )
    }

    private suspend fun fetchProviderToolStatus(
        provider: CliProviderId,
        scope: String?,
        setupCheck: SetupCheckDto?,
    ): ProviderCliToolStatus {
        return try {
            val response = api.getProviderCliUpdate(provider.wire)
            if (response.code() == 401) throw UnauthorizedSessionException()
            val body = response.body()
            if (response.isSuccessful && body != null) {
                val readOnly = UpdateAccessPolicy.isReadOnlyScope(scope)
                UpdatesMapper.mapProviderCliTool(
                    provider = provider,
                    setupCheck = setupCheck,
                    updateDto = body,
                    remoteUpdateAccess = if (readOnly) RemoteUpdateAccess.READ_ONLY_BLOCKED else RemoteUpdateAccess.AVAILABLE,
                    remoteBlockMessage = if (readOnly) UpdateRemoteBlockReason.READ_ONLY_SCOPE.detailKo else null,
                )
            } else {
                val detail = parseApiError(response.errorBody()?.string())
                if (detail?.code.equals("unauthorized", ignoreCase = true)) {
                    throw UnauthorizedSessionException()
                }
                val (access, blockMsg) = when {
                    response.code() == 403 -> {
                        val readOnly = UpdateAccessPolicy.isReadOnlyScope(scope)
                        val kind = if (readOnly) RemoteUpdateAccess.READ_ONLY_BLOCKED else RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED
                        val msg = if (readOnly) {
                            UpdateRemoteBlockReason.READ_ONLY_SCOPE.detailKo
                        } else {
                            UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN.detailKo
                        }
                        kind to msg
                    }
                    response.code() == 503 || detail?.code.equals("capability_unavailable", ignoreCase = true) -> {
                        RemoteUpdateAccess.CAPABILITY_UNAVAILABLE to UpdateRemoteBlockReason.CAPABILITY_DISABLED.detailKo
                    }
                    else -> {
                        val translated = UpdatesMapper.translateHttpError(
                            httpStatus = response.code(),
                            detail = detail,
                            fallbackMessage = "CLI 업데이트 상태를 불러오지 못했습니다",
                        )
                        RemoteUpdateAccess.OFFLINE_OR_ERROR to translated.message
                    }
                }
                UpdatesMapper.mapProviderCliTool(
                    provider = provider,
                    setupCheck = setupCheck,
                    updateDto = null,
                    remoteUpdateAccess = access,
                    remoteBlockMessage = blockMsg,
                )
            }
        } catch (ce: CancellationException) {
            throw ce
        } catch (unauth: UnauthorizedSessionException) {
            throw unauth
        } catch (_: IOException) {
            UpdatesMapper.mapProviderCliTool(
                provider = provider,
                setupCheck = setupCheck,
                updateDto = null,
                remoteUpdateAccess = RemoteUpdateAccess.OFFLINE_OR_ERROR,
                remoteBlockMessage = "CLI 업데이트 상태 연결에 실패했습니다.",
            )
        } catch (_: SerializationException) {
            UpdatesMapper.mapProviderCliTool(
                provider = provider,
                setupCheck = setupCheck,
                updateDto = null,
                remoteUpdateAccess = RemoteUpdateAccess.OFFLINE_OR_ERROR,
                remoteBlockMessage = "CLI 업데이트 상태 응답 형식이 올바르지 않습니다.",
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
