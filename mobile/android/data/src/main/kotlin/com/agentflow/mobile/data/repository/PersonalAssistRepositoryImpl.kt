package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BusyInterval
import com.agentflow.mobile.core.model.DevicePresenceState
import com.agentflow.mobile.core.model.DeviceRespondOutcome
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PendingDeviceQueryRequest
import com.agentflow.mobile.core.model.PersonalAccessPolicy
import com.agentflow.mobile.core.model.PersonalActionKind
import com.agentflow.mobile.core.model.PersonalActionState
import com.agentflow.mobile.core.model.PersonalActionSummaryModel
import com.agentflow.mobile.core.model.PersonalAssistCapabilities
import com.agentflow.mobile.core.model.PersonalAssistOverview
import com.agentflow.mobile.core.model.PersonalConnectionAccessStatus
import com.agentflow.mobile.core.model.PersonalContactField
import com.agentflow.mobile.core.model.PersonalDeviceScope
import com.agentflow.mobile.core.model.PersonalQueryKind
import com.agentflow.mobile.core.model.PersonalWebHandoffState
import com.agentflow.mobile.core.model.PersonalWebHandoffStatusModel
import com.agentflow.mobile.core.model.SelectedContactShare
import com.agentflow.mobile.core.network.api.PersonalAssistApi
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.DevicePresenceRequestDto
import com.agentflow.mobile.core.network.dto.DeviceRespondRequestDto
import com.agentflow.mobile.core.network.dto.ExternalConnectorStatusDto
import com.agentflow.mobile.core.network.dto.PendingDeviceQueryDto
import com.agentflow.mobile.core.network.dto.PersonalActionBoundDecisionRequestDto
import com.agentflow.mobile.core.network.dto.PersonalActionExecuteResponseDto
import com.agentflow.mobile.core.network.dto.PersonalActionReconcileRequestDto
import com.agentflow.mobile.core.network.dto.PersonalActionRejectRequestDto
import com.agentflow.mobile.core.network.dto.PersonalActionSummaryDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.PersonalAssistRepository
import com.agentflow.mobile.domain.repository.PersonalAssistResult
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.io.IOException
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import retrofit2.Response

class PersonalAssistRepositoryImpl @Inject constructor(
    private val profiles: HostConnectionRepository,
    private val registry: ActiveHostRegistry,
    private val expiry: SessionExpiry,
    private val api: PersonalAssistApi,
) : PersonalAssistRepository {

    override fun onHostInvalidated(listener: () -> Unit): () -> Unit =
        registry.addInvalidationListener(listener)

    private val outcomeJson = Json { ignoreUnknownKeys = true }

    private data class BoundHost(
        val profile: HostProfile,
        val binding: HostBinding,
    )

    private fun resolveBoundHost(): BoundHost? {
        val profile = profiles.activeProfile.value ?: return null
        val endpoint = registry.snapshot() ?: return null
        if (endpoint.isRevoked || endpoint.baseUrl != profile.baseUrl || expiry.isExpired(profile)) {
            return null
        }
        return BoundHost(profile, endpoint.binding)
    }

    private suspend fun isStillBound(bound: BoundHost): Boolean {
        currentCoroutineContext().ensureActive()
        val current = registry.snapshot() ?: return false
        return !current.isRevoked &&
            current.binding === bound.binding &&
            current.baseUrl == bound.profile.baseUrl &&
            profiles.activeProfile.value == bound.profile &&
            !expiry.isExpired(bound.profile)
    }

    private fun requireOwnerScope(bound: BoundHost): PersonalAssistResult.Forbidden? {
        val scope = bound.profile.scope
        if (MobileScope.isMobileOwner(scope)) return null
        val code = if (MobileScope.fromWire(scope) == MobileScope.MOBILE_READONLY) {
            "readonly_device_forbidden"
        } else {
            "scope_unverified"
        }
        val message = if (code == "readonly_device_forbidden") {
            "보기 전용 기기에서는 승인 및 기기 자료 공유를 실행할 수 없습니다."
        } else {
            "기기 권한 범위가 확인되지 않아 실행이 차단되었습니다."
        }
        return PersonalAssistResult.Forbidden(code, message)
    }

    override suspend fun fetchOverview(): PersonalAssistResult<PersonalAssistOverview> {
        val bound = resolveBoundHost() ?: return PersonalAssistResult.Offline("연결된 호스트가 없습니다.")
        return try {
            val snapshotResp = api.getSnapshot(bound.binding)
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (snapshotResp.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (!snapshotResp.isSuccessful) {
                return mapErrorResponse(snapshotResp)
            }
            val snapBody = snapshotResp.body()
                ?: return PersonalAssistResult.Failure("호스트 상태 응답이 비어 있습니다.")
            val capabilities = mapCapabilities(snapBody.capabilities)
            val hostMode = HostMode.fromWire(snapBody.hostMode)

            val estopActive = runCatching {
                val statusResp = api.getBotsStatus(bound.binding)
                if (statusResp.isSuccessful) statusResp.body()?.estop == true else false
            }.getOrDefault(false)
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")

            val connectors = runCatching {
                val connResp = api.getConnectors(bound.binding)
                if (connResp.isSuccessful) connResp.body()?.connectors.orEmpty() else emptyList()
            }.getOrDefault(emptyList())
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")

            val scope = bound.profile.scope
            val mappedConnections = connectors.map { dto ->
                mapConnectionStatus(
                    dto = dto,
                    scope = scope,
                    capabilities = capabilities,
                    estopActive = estopActive,
                    hostMode = hostMode,
                )
            }
            PersonalAssistResult.Success(
                PersonalAssistOverview(
                    capabilities = capabilities,
                    connections = mappedConnections,
                    activeScope = scope,
                    estopActive = estopActive,
                    hostMode = hostMode,
                    webHandoffStatus = PersonalAccessPolicy.defaultMobileHandoffStatus(capabilities),
                ),
            )
        } catch (_: IOException) {
            PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        } catch (_: SerializationException) {
            PersonalAssistResult.Failure("서버 응답 형식을 해석할 수 없습니다.")
        }
    }

    override suspend fun updateDevicePresence(
        online: Boolean,
        supportedKinds: List<PersonalQueryKind>,
        ttlSecs: Long,
    ): PersonalAssistResult<DevicePresenceState> {
        val bound = resolveBoundHost() ?: return PersonalAssistResult.Offline("연결된 호스트가 없습니다.")
        requireOwnerScope(bound)?.let { return it }
        return try {
            val response = api.putDevicePresence(
                request = DevicePresenceRequestDto(
                    online = online,
                    supportedKinds = supportedKinds.map { it.wire },
                    ttlSecs = ttlSecs.coerceIn(5L, 300L),
                ),
                binding = bound.binding,
            )
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (response.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (!response.isSuccessful) return mapErrorResponse(response)
            val body = response.body()
                ?: return PersonalAssistResult.Failure("기기 상태 응답이 비어 있습니다.")
            PersonalAssistResult.Success(
                DevicePresenceState(
                    deviceId = body.deviceId,
                    online = body.online,
                    supportedKinds = body.supportedKinds.mapNotNull(PersonalQueryKind::fromWire),
                ),
            )
        } catch (_: IOException) {
            PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        } catch (_: SerializationException) {
            PersonalAssistResult.Failure("서버 응답 형식을 해석할 수 없습니다.")
        }
    }

    override suspend fun fetchPendingDeviceQueries(): PersonalAssistResult<List<PendingDeviceQueryRequest>> {
        val bound = resolveBoundHost() ?: return PersonalAssistResult.Offline("연결된 호스트가 없습니다.")
        requireOwnerScope(bound)?.let { return it }
        return try {
            val response = api.getPendingDeviceQueries(bound.binding)
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (response.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (!response.isSuccessful) return mapErrorResponse(response)
            val body = response.body()
                ?: return PersonalAssistResult.Failure("대기 조회 응답이 비어 있습니다.")
            PersonalAssistResult.Success(body.requests.mapNotNull(::mapPendingQuery))
        } catch (_: IOException) {
            PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        } catch (_: SerializationException) {
            PersonalAssistResult.Failure("서버 응답 형식을 해석할 수 없습니다.")
        }
    }

    override suspend fun respondToDeviceQuery(
        request: PendingDeviceQueryRequest,
        accepted: Boolean,
        busyIntervals: List<BusyInterval>?,
        selectedContact: SelectedContactShare?,
    ): PersonalAssistResult<DeviceRespondOutcome> {
        val bound = resolveBoundHost() ?: return PersonalAssistResult.Offline("연결된 호스트가 없습니다.")
        requireOwnerScope(bound)?.let { return it }
        val payloadJson: JsonObject? = if (!accepted) {
            null
        } else {
            when (val scope = request.scope) {
                is PersonalDeviceScope.CalendarBusy -> {
                    val intervals = busyIntervals.orEmpty().take(PersonalAccessPolicy.MAX_BUSY_INTERVALS)
                    buildJsonObject {
                        put(
                            "busy",
                            buildJsonArray {
                                intervals.forEach { interval ->
                                    add(
                                        buildJsonObject {
                                            put("start", interval.start)
                                            put("end", interval.end)
                                        },
                                    )
                                }
                            },
                        )
                    }
                }
                is PersonalDeviceScope.ContactSelected -> {
                    val filtered = PersonalAccessPolicy.filterSelectedContactFields(
                        rawFields = selectedContact?.fields.orEmpty(),
                        allowedFields = scope.allowedFields,
                    )
                    if (filtered.isEmpty) {
                        return PersonalAssistResult.InvalidPayload("공유할 수 있는 선택 연락처 항목이 없습니다.")
                    }
                    buildJsonObject {
                        put(
                            "contact",
                            buildJsonObject {
                                filtered.fields.forEach { (field, value) ->
                                    put(field.wire, value)
                                }
                            },
                        )
                    }
                }
            }
        }
        return try {
            val response = api.respondDeviceQuery(
                request = DeviceRespondRequestDto(
                    requestId = request.requestId,
                    deviceId = request.deviceId,
                    permissionVersion = request.permissionVersion,
                    decision = if (accepted) "accepted" else "denied",
                    payload = payloadJson,
                ),
                binding = bound.binding,
            )
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (response.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (!response.isSuccessful) return mapErrorResponse(response)
            val body = response.body()
                ?: return PersonalAssistResult.Failure("기기 응답 처리 결과가 비어 있습니다.")
            PersonalAssistResult.Success(
                DeviceRespondOutcome(
                    recorded = body.recorded,
                    requestId = body.requestId,
                    status = body.status,
                ),
            )
        } catch (_: IOException) {
            PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        } catch (_: SerializationException) {
            PersonalAssistResult.Failure("서버 응답 형식을 해석할 수 없습니다.")
        }
    }

    override suspend fun listPersonalActions(): PersonalAssistResult<List<PersonalActionSummaryModel>> {
        val bound = resolveBoundHost() ?: return PersonalAssistResult.Offline("연결된 호스트가 없습니다.")
        requireOwnerScope(bound)?.let { return it }
        return try {
            val response = api.listPersonalActions(bound.binding)
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (response.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (!response.isSuccessful) return mapErrorResponse(response)
            val body = response.body()
                ?: return PersonalAssistResult.Failure("승인 목록 응답이 비어 있습니다.")
            PersonalAssistResult.Success(body.actions.map(::mapAction))
        } catch (_: IOException) {
            PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        } catch (_: SerializationException) {
            PersonalAssistResult.Failure("서버 응답 형식을 해석할 수 없습니다.")
        }
    }

    override suspend fun getPersonalAction(actionId: String): PersonalAssistResult<PersonalActionSummaryModel> {
        val bound = resolveBoundHost() ?: return PersonalAssistResult.Offline("연결된 호스트가 없습니다.")
        requireOwnerScope(bound)?.let { return it }
        return try {
            val response = api.getPersonalAction(actionId, bound.binding)
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (response.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (!response.isSuccessful) return mapErrorResponse(response)
            val body = response.body()
                ?: return PersonalAssistResult.Failure("승인 상세 응답이 비어 있습니다.")
            PersonalAssistResult.Success(mapAction(body.action))
        } catch (_: IOException) {
            PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        } catch (_: SerializationException) {
            PersonalAssistResult.Failure("서버 응답 형식을 해석할 수 없습니다.")
        }
    }

    override suspend fun approvePersonalAction(
        action: PersonalActionSummaryModel,
    ): PersonalAssistResult<PersonalActionSummaryModel> {
        val bound = resolveBoundHost() ?: return PersonalAssistResult.Offline("연결된 호스트가 없습니다.")
        requireOwnerScope(bound)?.let { return it }
        val expectedApprovalId = action.approvalId?.takeIf { it.isNotBlank() }
            ?: return PersonalAssistResult.AlreadyDecided("승인 식별자가 없어 승인할 수 없습니다.")
        return try {
            val overviewResp = api.getSnapshot(bound.binding)
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (overviewResp.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (!overviewResp.isSuccessful) return mapErrorResponse(overviewResp)
            val snapBody = overviewResp.body()
                ?: return PersonalAssistResult.Failure("승인 전 계정 상태를 확인하지 못했습니다.")
            val caps = mapCapabilities(snapBody.capabilities)
            val hostMode = HostMode.fromWire(snapBody.hostMode)
            if (!caps.verified || !caps.action) {
                return PersonalAssistResult.CapabilityUnavailable(
                    PersonalAssistCapabilities.CAP_ACTION,
                    "외부 작업 승인 기능이 비활성화되어 있습니다.",
                )
            }
            if (hostMode != HostMode.NORMAL) {
                return PersonalAssistResult.Forbidden(
                    "host_mode_blocked",
                    "현재 호스트 상태(${hostMode.labelKo})에서는 승인할 수 없습니다.",
                )
            }
            val statusResp = api.getBotsStatus(bound.binding)
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (statusResp.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (!statusResp.isSuccessful) return mapErrorResponse(statusResp)
            val estopActive = statusResp.body()?.estop == true
            if (estopActive) {
                return PersonalAssistResult.Forbidden("estop_active", "전체 봇 멈춤이 켜져 있어 승인할 수 없습니다.")
            }

            val freshResp = api.getPersonalAction(action.actionId, bound.binding)
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (freshResp.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (!freshResp.isSuccessful) return mapErrorResponse(freshResp)
            val fresh = freshResp.body()?.action?.let(::mapAction)
                ?: return PersonalAssistResult.Failure("최신 승인 상태를 확인하지 못했습니다.")

            if (!fresh.isAwaitingDecision) {
                return PersonalAssistResult.AlreadyDecided(
                    message = "다른 기기에서 이미 처리되었습니다 (${fresh.effectiveState.labelKo}).",
                    latestAction = fresh,
                )
            }
            if (fresh.approvalId != expectedApprovalId ||
                fresh.canonicalPayloadSha256 != action.canonicalPayloadSha256 ||
                fresh.permissionVersion != action.permissionVersion ||
                fresh.effectId != action.effectId
            ) {
                return PersonalAssistResult.PermissionChanged("승인 내용 또는 권한 버전이 변경되어 다시 확인해야 합니다.")
            }

            val approveResp = api.approvePersonalAction(
                actionId = fresh.actionId,
                request = PersonalActionBoundDecisionRequestDto(
                    approvalId = expectedApprovalId,
                    canonicalPayloadSha256 = fresh.canonicalPayloadSha256,
                    permissionVersion = fresh.permissionVersion,
                    effectId = fresh.effectId,
                ),
                binding = bound.binding,
            )
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (approveResp.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (!approveResp.isSuccessful) {
                val mapped = mapErrorResponse(approveResp)
                if (mapped is PersonalAssistResult.AlreadyDecided) {
                    val latest = fetchLatestActionSafe(fresh.actionId, bound)
                    if (latest != null && !latest.isAwaitingDecision) {
                        return PersonalAssistResult.AlreadyDecided(
                            message = "다른 기기에서 이미 처리되었습니다 (${latest.effectiveState.labelKo}).",
                            latestAction = latest,
                        )
                    }
                }
                return mapped
            }
            val approvedBody = approveResp.body()
                ?: return PersonalAssistResult.Failure("승인 응답이 비어 있습니다.")
            PersonalAssistResult.Success(mapAction(approvedBody.action))
        } catch (_: IOException) {
            PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        } catch (_: SerializationException) {
            PersonalAssistResult.Failure("서버 응답 형식을 해석할 수 없습니다.")
        }
    }

    override suspend fun rejectPersonalAction(
        actionId: String,
        reason: String?,
    ): PersonalAssistResult<PersonalActionSummaryModel> {
        val bound = resolveBoundHost() ?: return PersonalAssistResult.Offline("연결된 호스트가 없습니다.")
        requireOwnerScope(bound)?.let { return it }
        return try {
            val response = api.rejectPersonalAction(
                actionId = actionId,
                request = PersonalActionRejectRequestDto(reason = reason?.trim()?.ifBlank { null }),
                binding = bound.binding,
            )
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (response.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (!response.isSuccessful) {
                val mapped = mapErrorResponse(response)
                if (mapped is PersonalAssistResult.AlreadyDecided) {
                    val latest = fetchLatestActionSafe(actionId, bound)
                    if (latest != null && !latest.isAwaitingDecision) {
                        return PersonalAssistResult.AlreadyDecided(
                            message = "다른 기기에서 이미 처리되었습니다 (${latest.effectiveState.labelKo}).",
                            latestAction = latest,
                        )
                    }
                }
                return mapped
            }
            val body = response.body()
                ?: return PersonalAssistResult.Failure("거절 응답이 비어 있습니다.")
            PersonalAssistResult.Success(mapAction(body.action))
        } catch (_: IOException) {
            PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        } catch (_: SerializationException) {
            PersonalAssistResult.Failure("서버 응답 형식을 해석할 수 없습니다.")
        }
    }

    override suspend fun executePersonalAction(
        action: PersonalActionSummaryModel,
    ): PersonalAssistResult<PersonalActionSummaryModel> {
        val approvalId = action.approvalId?.takeIf { it.isNotBlank() }
            ?: return PersonalAssistResult.InvalidPayload("실행할 승인 식별자가 없습니다.")
        return runPersonalActionOperation { bound ->
            val freshResp = api.getPersonalAction(action.actionId, bound.binding)
            interruptedResult(freshResp, bound)?.let { return@runPersonalActionOperation it }
            if (!freshResp.isSuccessful) return@runPersonalActionOperation mapErrorResponse(freshResp)
            val fresh = freshResp.body()?.action?.let(::mapAction)
                ?: return@runPersonalActionOperation PersonalAssistResult.Failure("실행 직전 상태를 확인하지 못했습니다.")
            if (!fresh.isExecutable(System.currentTimeMillis())) {
                return@runPersonalActionOperation PersonalAssistResult.AlreadyDecided(
                    message = "실행할 수 있는 상태가 아니어서 실행하지 않았습니다 (${fresh.effectiveState.labelKo}).",
                    latestAction = fresh,
                )
            }
            if (fresh.approvalId != approvalId ||
                fresh.canonicalPayloadSha256 != action.canonicalPayloadSha256 ||
                fresh.permissionVersion != action.permissionVersion ||
                fresh.effectId != action.effectId
            ) {
                return@runPersonalActionOperation PersonalAssistResult.PermissionChanged(
                    "승인한 내용이 바뀌어 실행하지 않았습니다. 다시 확인해 주세요.",
                )
            }
            val response = api.executePersonalAction(
                actionId = action.actionId,
                request = PersonalActionBoundDecisionRequestDto(
                    approvalId = approvalId,
                    canonicalPayloadSha256 = action.canonicalPayloadSha256,
                    permissionVersion = action.permissionVersion,
                    effectId = action.effectId,
                ),
                binding = bound.binding,
            )
            interruptedResult(response, bound) ?: mapActionOutcome(response)
        }
    }

    override suspend fun reconcilePersonalAction(
        actionId: String,
    ): PersonalAssistResult<PersonalActionSummaryModel> = runPersonalActionOperation { bound ->
        val response = api.reconcilePersonalAction(
            actionId = actionId,
            request = PersonalActionReconcileRequestDto(),
            binding = bound.binding,
        )
        interruptedResult(response, bound) ?: mapActionOutcome(response)
    }

    private suspend fun runPersonalActionOperation(
        call: suspend (BoundHost) -> PersonalAssistResult<PersonalActionSummaryModel>,
    ): PersonalAssistResult<PersonalActionSummaryModel> {
        val bound = resolveBoundHost() ?: return PersonalAssistResult.Offline("연결된 호스트가 없습니다.")
        requireOwnerScope(bound)?.let { return it }
        return try {
            call(bound)
        } catch (_: IOException) {
            PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        } catch (_: SerializationException) {
            PersonalAssistResult.Failure("서버 응답 형식을 해석할 수 없습니다.")
        }
    }

    private suspend fun interruptedResult(
        response: Response<*>,
        bound: BoundHost,
    ): PersonalAssistResult<Nothing>? {
        if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
        if (response.code() != 401) return null
        expiry.expire(bound.profile)
        return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
    }

    private fun mapActionOutcome(
        response: Response<PersonalActionExecuteResponseDto>,
    ): PersonalAssistResult<PersonalActionSummaryModel> {
        if (response.isSuccessful) {
            return response.body()?.action?.let { PersonalAssistResult.Success(mapAction(it)) }
                ?: PersonalAssistResult.Failure("작업 결과를 확인하지 못했습니다.")
        }
        val rawBody = response.errorBody()?.string().orEmpty()
        val action = try {
            outcomeJson.decodeFromString<PersonalActionExecuteResponseDto>(rawBody).action
        } catch (_: SerializationException) {
            null
        }
        return action?.let { PersonalAssistResult.Success(mapAction(it)) } ?: mapErrorResponse(response, rawBody)
    }

    override suspend fun fetchWebHandoffSessionStatus(
        sessionId: String,
    ): PersonalAssistResult<PersonalWebHandoffStatusModel> {
        val bound = resolveBoundHost() ?: return PersonalAssistResult.Offline("연결된 호스트가 없습니다.")
        if (sessionId.isBlank()) {
            return PersonalAssistResult.OwnerHostRequired(PersonalAccessPolicy.OWNER_HOST_HANDOFF_GUIDANCE)
        }
        return try {
            val response = api.getWebHandoffSessionStatus(sessionId.trim(), bound.binding)
            if (!isStillBound(bound)) return PersonalAssistResult.Offline("호스트 연결이 변경되었습니다.")
            if (response.code() == 401) {
                expiry.expire(bound.profile)
                return PersonalAssistResult.Forbidden("unauthorized", "기기 세션 인증이 만료되었습니다.")
            }
            if (response.code() == 403) {
                return PersonalAssistResult.OwnerHostRequired(PersonalAccessPolicy.OWNER_HOST_HANDOFF_GUIDANCE)
            }
            if (!response.isSuccessful) return mapErrorResponse(response)
            val body = response.body()
                ?: return PersonalAssistResult.Failure("웹 로그인 인계 상태 응답이 비어 있습니다.")
            val state = PersonalWebHandoffState.fromWire(body.status)
            val guidance = when (state) {
                PersonalWebHandoffState.AUTHENTICATED ->
                    "서버에서 소유자 웹 세션 인증이 확인되었습니다. 보호된 직접 로그인은 소유자 컴퓨터에서만 진행합니다."
                PersonalWebHandoffState.REAUTH_REQUIRED,
                PersonalWebHandoffState.MFA_REQUIRED,
                PersonalWebHandoffState.EXPIRED,
                PersonalWebHandoffState.REVOKED,
                -> PersonalAccessPolicy.OWNER_HOST_HANDOFF_GUIDANCE
                else -> PersonalAccessPolicy.OWNER_HOST_HANDOFF_GUIDANCE
            }
            PersonalAssistResult.Success(
                PersonalWebHandoffStatusModel(
                    sessionId = body.webSessionId,
                    botId = body.botId,
                    siteId = body.siteId,
                    origin = body.origin,
                    accountId = body.accountId,
                    persistenceMode = body.persistenceMode,
                    state = state,
                    supportsDirectHandoffOnDevice = false,
                    guidance = guidance,
                    observedAt = body.observedAt,
                ),
            )
        } catch (_: IOException) {
            PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        } catch (_: SerializationException) {
            PersonalAssistResult.Failure("서버 응답 형식을 해석할 수 없습니다.")
        }
    }

    private fun mapCapabilities(dto: CapabilitiesSnapshotDto?): PersonalAssistCapabilities {
        if (dto == null || dto.schema != 1) return PersonalAssistCapabilities.UNVERIFIED
        val items = dto.items
        val reasons = buildMap {
            listOf(
                PersonalAssistCapabilities.CAP_CONNECTOR_READ,
                PersonalAssistCapabilities.CAP_WEB_READ,
                PersonalAssistCapabilities.CAP_WEB_HANDOFF,
                PersonalAssistCapabilities.CAP_DEVICE_QUERY,
                PersonalAssistCapabilities.CAP_ACTION,
            ).forEach { key ->
                items[key]?.reason?.takeIf { it.isNotBlank() }?.let { put(key, it) }
            }
        }
        return PersonalAssistCapabilities(
            verified = true,
            connectorRead = items[PersonalAssistCapabilities.CAP_CONNECTOR_READ]?.state == "available",
            webRead = items[PersonalAssistCapabilities.CAP_WEB_READ]?.state == "available",
            webHandoff = items[PersonalAssistCapabilities.CAP_WEB_HANDOFF]?.state == "available",
            deviceQuery = items[PersonalAssistCapabilities.CAP_DEVICE_QUERY]?.state == "available",
            action = items[PersonalAssistCapabilities.CAP_ACTION]?.state == "available",
            reasons = reasons,
        )
    }

    private fun mapConnectionStatus(
        dto: ExternalConnectorStatusDto,
        scope: String,
        capabilities: PersonalAssistCapabilities,
        estopActive: Boolean,
        hostMode: HostMode,
    ): PersonalConnectionAccessStatus {
        val ownerScope = MobileScope.isMobileOwner(scope)
        val connected = dto.state.equals("connected", ignoreCase = true)
        val canRead = connected && capabilities.verified && capabilities.connectorRead && !estopActive
        val canApprove = connected && ownerScope && capabilities.verified && capabilities.action &&
            !estopActive && hostMode == HostMode.NORMAL
        val blockReason = when {
            !connected -> "연결 상태가 활성화되지 않았습니다 (${dto.state})."
            !ownerScope -> PersonalAccessPolicy.blockReasonForScope(scope, capabilities, estopActive, hostMode, true)
            estopActive -> "전체 봇 멈춤이 켜져 있습니다."
            hostMode != HostMode.NORMAL -> "호스트 상태(${hostMode.labelKo})로 제한됩니다."
            !capabilities.verified -> "서버 기능 표지를 확인할 수 없습니다."
            !capabilities.action && !capabilities.connectorRead -> "읽기 및 승인 기능이 비활성화되어 있습니다."
            else -> null
        }
        return PersonalConnectionAccessStatus(
            connectionId = dto.id,
            kind = dto.kind,
            label = dto.label.ifBlank { dto.accountLabel.orEmpty().ifBlank { dto.id } },
            state = dto.state,
            canRead = canRead,
            canApprove = canApprove,
            blockReason = blockReason,
        )
    }

    private fun mapPendingQuery(dto: PendingDeviceQueryDto): PendingDeviceQueryRequest? {
        val kind = PersonalQueryKind.fromWire(dto.queryKind) ?: return null
        val scope = when (kind) {
            PersonalQueryKind.CALENDAR_BUSY -> {
                val timeZone = dto.scope["timeZone"]?.jsonPrimitive?.contentOrNull ?: return null
                val start = dto.scope["start"]?.jsonPrimitive?.contentOrNull ?: return null
                val end = dto.scope["end"]?.jsonPrimitive?.contentOrNull ?: return null
                PersonalDeviceScope.CalendarBusy(
                    timeZone = timeZone,
                    startIso = start,
                    endIso = end,
                )
            }
            PersonalQueryKind.CONTACT_SELECTED -> {
                val fields = dto.scope["allowedFields"]?.jsonArray
                    ?.mapNotNull { PersonalContactField.fromWire(it.jsonPrimitive.contentOrNull) }
                    ?.distinct()
                    .orEmpty()
                if (fields.isEmpty()) return null
                PersonalDeviceScope.ContactSelected(allowedFields = fields)
            }
        }
        return PendingDeviceQueryRequest(
            requestId = dto.requestId,
            deviceId = dto.deviceId,
            botId = dto.botId,
            conversationId = dto.conversationId,
            queryKind = kind,
            scope = scope,
            expiresAtIso = dto.expiresAt,
            permissionVersion = dto.permissionVersion,
        )
    }

    private fun mapAction(dto: PersonalActionSummaryDto): PersonalActionSummaryModel {
        val kind = PersonalActionKind.fromWire(dto.actionKind)
        val effectiveState = PersonalActionState.resolve(dto.state, dto.approvedAt)
        val previewSummary = summarizePreview(kind, dto.preview, dto.targetRef)
        return PersonalActionSummaryModel(
            actionId = dto.actionId,
            approvalId = dto.approvalId,
            owner = dto.owner,
            deviceScope = dto.deviceScope,
            botId = dto.botId,
            conversationId = dto.conversationId,
            connectionId = dto.connectionId,
            connectorId = dto.connectorId,
            serviceKind = dto.serviceKind,
            accountId = dto.accountId,
            actionKind = kind,
            rawState = dto.state,
            effectiveState = effectiveState,
            canonicalPayloadSha256 = dto.canonicalPayloadSha256,
            effectFingerprint = dto.effectFingerprint,
            effectId = dto.effectId,
            permissionVersion = dto.permissionVersion,
            policyEpoch = dto.policyEpoch,
            expiresAtEpochMs = dto.expiresAt,
            confirmRepeat = dto.confirmRepeat,
            targetRef = dto.targetRef,
            previewSummary = previewSummary,
            approvedAt = dto.approvedAt,
            approvedBy = dto.approvedBy,
            approvedDevice = dto.approvedDevice,
            completedAt = dto.completedAt,
            outcomeCode = dto.outcomeCode,
            externalRef = dto.externalRef,
            createdAt = dto.createdAt,
            updatedAt = dto.updatedAt,
        )
    }

    private fun summarizePreview(
        kind: PersonalActionKind,
        preview: JsonElement?,
        fallbackTarget: String,
    ): String {
        val obj = preview as? JsonObject ?: return fallbackTarget
        return when (kind) {
            PersonalActionKind.MAIL_SEND -> {
                val to = (obj["to"] as? JsonArray)
                    ?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }
                    ?.joinToString(", ")
                    .orEmpty()
                val subject = (obj["subject"] as? JsonPrimitive)?.contentOrNull.orEmpty()
                listOfNotNull(
                    to.takeIf { it.isNotBlank() }?.let { "받는 사람: $it" },
                    subject.takeIf { it.isNotBlank() }?.let { "제목: $it" },
                ).joinToString(" · ").ifBlank { fallbackTarget }
            }
            PersonalActionKind.CHANNEL_SEND -> {
                val channel = (obj["channelId"] as? JsonPrimitive)?.contentOrNull.orEmpty()
                channel.takeIf { it.isNotBlank() }?.let { "채널: $it" } ?: fallbackTarget
            }
            PersonalActionKind.CALENDAR_CREATE -> {
                val start = (obj["start"] as? JsonPrimitive)?.contentOrNull.orEmpty()
                val end = (obj["end"] as? JsonPrimitive)?.contentOrNull.orEmpty()
                if (start.isNotBlank() && end.isNotBlank()) "$start ~ $end" else fallbackTarget
            }
            PersonalActionKind.UNKNOWN -> fallbackTarget
        }
    }

    private suspend fun fetchLatestActionSafe(
        actionId: String,
        bound: BoundHost,
    ): PersonalActionSummaryModel? = try {
        val resp = api.getPersonalAction(actionId, bound.binding)
        if (!isStillBound(bound)) null else if (resp.isSuccessful) resp.body()?.action?.let(::mapAction) else null
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: IOException) {
        null
    } catch (_: SerializationException) {
        null
    }

    private fun mapErrorResponse(
        response: Response<*>,
        rawBody: String = runCatching { response.errorBody()?.string() }.getOrNull().orEmpty(),
    ): PersonalAssistResult<Nothing> {
        val errorObj = runCatching {
            Json.parseToJsonElement(rawBody).jsonObject["error"]?.jsonObject
        }.getOrNull()
        val code = errorObj?.get("code")?.jsonPrimitive?.contentOrNull.orEmpty()
        val capability = errorObj?.get("capability")?.jsonPrimitive?.contentOrNull.orEmpty()
        val refusalReason = PERSONAL_ACTION_REFUSAL_REASONS[code]
        return when {
            response.code() == 403 && code == "owner_required" ->
                PersonalAssistResult.OwnerHostRequired(PersonalAccessPolicy.OWNER_HOST_HANDOFF_GUIDANCE)
            response.code() == 403 ->
                PersonalAssistResult.Forbidden(
                    code = code.ifBlank { "forbidden" },
                    message = refusalReason ?: "권한이 없어 요청이 거부되었습니다.",
                )
            refusalReason != null -> PersonalAssistResult.Failure(refusalReason)
            response.code() == 409 && (
                code == "approval_already_decided" ||
                    code == "approval_not_pending" ||
                    code == "duplicate_response"
                ) ->
                PersonalAssistResult.AlreadyDecided("이미 처리된 요청입니다.")
            response.code() == 409 && (
                code == "approval_expired" ||
                    code == "request_expired"
                ) ->
                PersonalAssistResult.Expired("요청 시간이 만료되었습니다.")
            response.code() == 409 && (
                code == "permission_changed" ||
                    code == "approval_binding_mismatch" ||
                    code == "payload_hash_mismatch"
                ) ->
                PersonalAssistResult.PermissionChanged("권한 또는 승인 내용이 변경되어 다시 확인해야 합니다.")
            response.code() == 409 && (
                code == "estop_active" ||
                    code == "host_boot_hold"
                ) ->
                PersonalAssistResult.Forbidden(
                    code = code,
                    message = "호스트 안전 잠금 상태($code)에서는 처리할 수 없습니다.",
                )
            response.code() == 410 || code == "request_expired" ->
                PersonalAssistResult.Expired("요청 시간이 만료되었습니다.")
            response.code() == 422 ->
                PersonalAssistResult.InvalidPayload("요청 범위와 일치하지 않는 항목이 있어 거부되었습니다.")
            response.code() == 503 && (code == "capability_unavailable" || capability.isNotBlank()) ->
                PersonalAssistResult.CapabilityUnavailable(
                    capability = capability,
                    message = "서버에서 해당 기능이 꺼져 있습니다.",
                )
            response.code() == 503 ->
                PersonalAssistResult.Offline("서버 또는 기기 연결을 사용할 수 없습니다.")
            else ->
                PersonalAssistResult.Failure(
                    "요청을 처리하지 못했습니다 (HTTP ${response.code()}${code.takeIf { it.isNotBlank() }?.let { " · $it" }.orEmpty()}).",
                )
        }
    }

    private companion object {
        val PERSONAL_ACTION_REFUSAL_REASONS = mapOf(
            "calendar_conflict_reconfirm_required" to
                "그 시간에 다른 일정이 있어 실행하지 않았습니다. 시간을 다시 정해 새로 승인해 주세요.",
            "reauth_required" to "외부 계정 로그인이 풀렸습니다. 컴퓨터에서 계정을 다시 연결해 주세요.",
            "connector_credentials_missing" to "외부 계정의 로그인 정보가 없습니다. 컴퓨터에서 계정을 다시 연결해 주세요.",
            "connector_not_found" to "연결된 외부 계정을 찾을 수 없습니다. 컴퓨터에서 연결을 확인해 주세요.",
            "reconcile_connection_unavailable" to
                "외부 계정 연결이 끊겨 결과를 확인할 수 없습니다. 컴퓨터에서 연결을 확인해 주세요.",
            "account_suspended" to "외부 계정이 일시 중지되어 실행하지 않았습니다. 컴퓨터에서 연결을 확인해 주세요.",
            "insufficient_scope" to "외부 계정에 이 작업을 할 권한이 없습니다. 컴퓨터에서 권한을 다시 허용해 주세요.",
            "device_scope_denied" to "이 작업은 이 기기에서 처리할 수 없습니다.",
            "approval_not_approved" to "아직 승인되지 않은 작업입니다. 먼저 승인해 주세요.",
            "provider_endpoint_unavailable" to "이 외부 서비스에는 아직 실행할 수 없습니다.",
            "source_unavailable" to "외부 서비스에 연결하지 못했습니다. 잠시 후 다시 확인해 주세요.",
            "action_already_claimed" to "이미 실행 중인 작업입니다. 다시 실행하지 말고 잠시 후 새로고침해 주세요.",
            "action_already_executed" to "이미 실행이 끝난 작업입니다.",
            "action_already_closed" to "이미 실패로 끝난 작업입니다. 다시 하려면 새로 승인해 주세요.",
            "action_rejected" to "거절된 작업입니다.",
            "permission_revoked" to "이 작업의 권한이 취소되었습니다.",
            "payload_unavailable" to "승인한 작업 내용이 남아 있지 않아 실행하지 않았습니다. 새로 승인해 주세요.",
            "lease_invalid" to "실행 준비가 취소되어 외부로 보내지 않았습니다. 최신 상태를 확인해 주세요.",
            "outcome_uncertain_reconcile_required" to
                "이전 실행 결과를 확정하지 못했습니다. 다시 실행하지 말고 실행 결과 확인을 눌러 주세요.",
            "action_not_uncertain" to "이미 결과가 정해진 작업입니다. 최신 상태를 확인해 주세요.",
        )
    }
}
