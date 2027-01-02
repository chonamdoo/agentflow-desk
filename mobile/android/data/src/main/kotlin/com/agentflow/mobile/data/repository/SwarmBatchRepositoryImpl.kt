package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OptionalFieldPatch
import com.agentflow.mobile.core.model.PlanCompositionInfo
import com.agentflow.mobile.core.model.SwarmBatch
import com.agentflow.mobile.core.model.SwarmBatchDecisionOutcome
import com.agentflow.mobile.core.model.SwarmBatchIntegration
import com.agentflow.mobile.core.model.SwarmBatchScope
import com.agentflow.mobile.core.model.SwarmBatchState
import com.agentflow.mobile.core.model.SwarmDispatchError
import com.agentflow.mobile.core.model.SwarmPlanException
import com.agentflow.mobile.core.model.SwarmPlanWarning
import com.agentflow.mobile.core.model.SwarmRuntimeConflict
import com.agentflow.mobile.core.model.SwarmScopeDrift
import com.agentflow.mobile.core.model.SwarmSlice
import com.agentflow.mobile.core.model.SwarmSliceBlocked
import com.agentflow.mobile.core.model.SwarmSlicePatch
import com.agentflow.mobile.core.model.SwarmSliceStatus
import com.agentflow.mobile.core.model.WorkTaskUnblockTarget
import com.agentflow.mobile.core.model.swarmPlanErrorMessageKo
import com.agentflow.mobile.core.network.api.PlanCompositionDto
import com.agentflow.mobile.core.network.api.SwarmBatchApi
import com.agentflow.mobile.core.network.api.SwarmBatchDto
import com.agentflow.mobile.core.network.api.SwarmBatchIntegrationDto
import com.agentflow.mobile.core.network.api.SwarmBatchScopeDto
import com.agentflow.mobile.core.network.api.SwarmDispatchErrorDto
import com.agentflow.mobile.core.network.api.SwarmPlanWarningDto
import com.agentflow.mobile.core.network.api.SwarmRuntimeConflictDto
import com.agentflow.mobile.core.network.api.SwarmScopeDriftDto
import com.agentflow.mobile.core.network.api.SwarmSliceBlockedDto
import com.agentflow.mobile.core.network.api.SwarmSliceDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SwarmBatchRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import retrofit2.Response

@Singleton
class SwarmBatchRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: SwarmBatchApi,
    private val registry: ActiveHostRegistry,
    private val sessionExpiry: SessionExpiry,
) : SwarmBatchRepository {

    private data class BoundHost(
        val profile: HostProfile,
        val endpoint: ActiveHostEndpoint,
    ) {
        val binding: HostBinding
            get() = endpoint.binding
    }

    override suspend fun listBatches(
        projectId: String,
        state: String,
        limit: Int,
    ): Result<List<SwarmBatch>> = runCatchingSuspend {
        val bound = activeHostBinding(requireWritable = false)
        val body = unwrapResponse(
            bound = bound,
            response = api.listBatches(
                projectId = projectId,
                state = state,
                limit = limit,
                binding = bound.binding,
            ),
        )
        body.batches.map(::mapBatch)
    }

    override suspend fun inspectBatch(
        projectId: String,
        batchId: String,
    ): Result<SwarmBatch> = runCatchingSuspend {
        val bound = activeHostBinding(requireWritable = false)
        mapBatch(
            unwrapResponse(
                bound = bound,
                response = api.inspectBatch(
                    projectId = projectId,
                    batchId = batchId,
                    binding = bound.binding,
                ),
            ),
        )
    }

    override suspend fun approveBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        compositionsShown: Boolean,
    ): Result<SwarmBatchDecisionOutcome> = runCatchingSuspend {
        val bound = activeHostBinding(requireWritable = true)
        val body = unwrapResponse(
            bound = bound,
            response = api.approveBatch(
                projectId = projectId,
                batchId = batchId,
                body = buildApproveBody(planSha = planSha, compositionsShown = compositionsShown),
                binding = bound.binding,
            ),
        )
        SwarmBatchDecisionOutcome(
            slices = body.slices.map(::mapSlice).toImmutableList(),
            dispatchError = body.dispatchError?.let(::mapDispatchError),
        )
    }

    override suspend fun rejectBatch(
        projectId: String,
        batchId: String,
        planSha: String,
    ): Result<SwarmBatchDecisionOutcome> = runCatchingSuspend {
        val bound = activeHostBinding(requireWritable = true)
        val body = unwrapResponse(
            bound = bound,
            response = api.rejectBatch(
                projectId = projectId,
                batchId = batchId,
                body = buildRejectBody(planSha = planSha),
                binding = bound.binding,
            ),
        )
        SwarmBatchDecisionOutcome(
            slices = body.slices.map(::mapSlice).toImmutableList(),
            dispatchError = body.dispatchError?.let(::mapDispatchError),
        )
    }

    override suspend fun reviseBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        baseOid: String?,
        slices: List<SwarmSlicePatch>,
    ): Result<SwarmBatch> = runCatchingSuspend {
        val bound = activeHostBinding(requireWritable = true)
        val body = unwrapResponse(
            bound = bound,
            response = api.reviseBatch(
                projectId = projectId,
                batchId = batchId,
                body = buildReviseBody(
                    planSha = planSha,
                    baseOid = baseOid,
                    slices = slices,
                ),
                binding = bound.binding,
            ),
        )
        mapBatch(body)
    }

    override suspend fun retryBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        sliceRefs: List<String>?,
    ): Result<SwarmBatchDecisionOutcome> = runCatchingSuspend {
        val bound = activeHostBinding(requireWritable = true)
        val body = unwrapResponse(
            bound = bound,
            response = api.retryBatch(
                projectId = projectId,
                batchId = batchId,
                body = buildRetryBody(planSha = planSha, sliceRefs = sliceRefs),
                binding = bound.binding,
            ),
        )
        SwarmBatchDecisionOutcome(
            slices = body.slices.map(::mapSlice).toImmutableList(),
            dispatchError = body.dispatchError?.let(::mapDispatchError),
            retried = body.retried.map(::mapSlice).toImmutableList(),
            preserved = body.preserved.map(::mapSlice).toImmutableList(),
            unknown = body.unknown.map(::mapSlice).toImmutableList(),
            excludedCancelled = body.excludedCancelled.map(::mapSlice).toImmutableList(),
        )
    }

    private fun activeHostBinding(requireWritable: Boolean): BoundHost {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (sessionExpiry.isExpired(active)) {
            throw UnauthorizedSessionException()
        }
        val endpoint = registry.snapshot()
        val matchesHost = endpoint != null &&
            endpoint.baseUrl == active.baseUrl &&
            (endpoint.hostId == null || endpoint.hostId == active.id) &&
            (endpoint.pairedAtEpochMs == 0L || endpoint.pairedAtEpochMs == active.pairedAtEpochMs)
        if (!matchesHost) {
            throw HostNotConnectedException()
        }
        if (endpoint.isRevoked) {
            sessionExpiry.expire(active)
            throw UnauthorizedSessionException()
        }
        if (requireWritable && !MobileScope.isMobileOwner(active.scope)) {
            throw SwarmPlanException(
                httpStatus = 403,
                errorCode = "forbidden",
                message = swarmPlanErrorMessageKo(403, "forbidden", null),
                needsRefresh = false,
            )
        }
        return BoundHost(active, endpoint)
    }

    private fun isStillBound(bound: BoundHost): Boolean {
        val currentProfile = hostRepository.activeProfile.value ?: return false
        val currentEndpoint = registry.snapshot() ?: return false
        return currentEndpoint === bound.endpoint &&
            currentProfile == bound.profile &&
            !currentEndpoint.isRevoked
    }

    private fun <T> unwrapResponse(bound: BoundHost, response: Response<T>): T {
        val code = response.code()
        if (code == 401) {
            val currentProfile = hostRepository.activeProfile.value
            val currentEndpoint = registry.snapshot()
            if (currentEndpoint === bound.endpoint && currentProfile == bound.profile) {
                sessionExpiry.expire(bound.profile)
                throw UnauthorizedSessionException()
            }
            throw IOException(DynamicHostInterceptor.HOST_BINDING_CHANGED_MESSAGE)
        }
        if (!isStillBound(bound)) {
            throw IOException(DynamicHostInterceptor.HOST_BINDING_CHANGED_MESSAGE)
        }
        val body = response.body()
        if (response.isSuccessful && body != null) return body
        val rawErr = response.errorBody()?.string()
        val parsed = parseApiError(rawErr)
        val errorCode = parsed?.code
        throw SwarmPlanException(
            httpStatus = code,
            errorCode = errorCode,
            message = swarmPlanErrorMessageKo(
                httpStatus = code,
                errorCode = errorCode,
                fallbackMessage = parsed?.message,
            ),
        )
    }

    private fun mapBatch(dto: SwarmBatchDto): SwarmBatch = SwarmBatch(
        batchId = dto.batchId,
        planSha = dto.planSha,
        previousPlanSha = dto.previousPlanSha,
        state = SwarmBatchState.fromWire(dto.state),
        baseOid = dto.baseOid,
        boardAvailable = dto.boardAvailable,
        approvedAt = dto.approvedAt,
        consumedAt = dto.consumedAt,
        createdAt = dto.createdAt,
        updatedAt = dto.updatedAt,
        slices = dto.slices.map(::mapSlice).toImmutableList(),
        warnings = dto.warnings.mapNotNull(::mapWarning).toImmutableList(),
        scope = dto.scope?.let(::mapScope) ?: SwarmBatchScope(),
        integration = dto.integration?.let(::mapIntegration) ?: SwarmBatchIntegration(),
    )

    private fun mapWarning(dto: SwarmPlanWarningDto): SwarmPlanWarning? {
        val cleanCode = dto.code.trim()
        val cleanMessage = dto.message.trim()
        if (cleanCode.isEmpty() && cleanMessage.isEmpty()) return null
        return SwarmPlanWarning(
            code = cleanCode.ifEmpty { "warning" },
            message = cleanMessage.ifEmpty { cleanCode },
            unblock = WorkTaskUnblockTarget.fromWire(dto.unblock),
        )
    }

    private fun mapSliceBlocked(dto: SwarmSliceBlockedDto): SwarmSliceBlocked? {
        val cleanCode = dto.code.trim()
        val cleanMessage = dto.message.trim()
        if (cleanCode.isEmpty() && cleanMessage.isEmpty()) return null
        return SwarmSliceBlocked(
            code = cleanCode.ifEmpty { "blocked" },
            message = cleanMessage.ifEmpty { cleanCode },
        )
    }

    private fun mapSlice(dto: SwarmSliceDto): SwarmSlice {
        val resolvedRef = dto.ref.takeIf { it.isNotBlank() } ?: dto.sliceId.orEmpty()
        return SwarmSlice(
            ref = resolvedRef,
            sliceId = dto.sliceId?.takeIf { it.isNotBlank() } ?: resolvedRef,
            attemptCount = dto.attemptCount,
            state = dto.state,
            status = SwarmSliceStatus.fromWire(dto.status ?: dto.state),
            task = dto.task,
            title = dto.title,
            kind = dto.kind,
            completion = dto.completion,
            dependsOn = dto.dependsOn.toImmutableList(),
            ownedPaths = dto.ownedPaths.toImmutableList(),
            acceptanceCommand = dto.acceptanceCommand,
            provider = dto.provider.takeIf { it.isNotBlank() } ?: dto.pinnedProvider.orEmpty(),
            model = dto.model.takeIf { it.isNotBlank() } ?: dto.pinnedModel.orEmpty(),
            observedModel = dto.observedModel,
            modelObservationStatus = dto.modelObservationStatus,
            effort = dto.effort ?: dto.pinnedEffort,
            composition = dto.composition?.let(::mapComposition),
            afRunId = dto.afRunId,
            boardProvider = dto.boardProvider,
            boardCardState = dto.boardCardState,
            boardDesired = dto.boardDesired,
            completedAt = dto.completedAt,
            declaredOwnedPaths = dto.declaredOwnedPaths.toImmutableList(),
            actualChangedPaths = dto.actualChangedPaths.toImmutableList(),
            scopeMatchesApproved = dto.scopeMatchesApproved,
            scopeDrift = dto.scopeDrift.map(::mapScopeDrift).toImmutableList(),
            includedInIntegration = dto.includedInIntegration,
            retryable = dto.retryable,
            startable = dto.startable,
            blocked = dto.blocked?.let(::mapSliceBlocked),
        )
    }

    private fun mapScopeDrift(dto: SwarmScopeDriftDto): SwarmScopeDrift = SwarmScopeDrift(
        runId = dto.runId,
        sliceId = dto.sliceId,
        path = dto.path,
        kind = dto.kind,
    )

    private fun mapRuntimeConflict(dto: SwarmRuntimeConflictDto): SwarmRuntimeConflict = SwarmRuntimeConflict(
        runA = dto.runA,
        runB = dto.runB,
        overlappingPaths = dto.overlappingPaths.toImmutableList(),
        declaredOverlaps = dto.declaredOverlaps
            .mapNotNull { pair -> if (pair.size >= 2) pair[0] to pair[1] else null }
            .toImmutableList(),
    )

    private fun mapComposition(dto: PlanCompositionDto): PlanCompositionInfo = PlanCompositionInfo(
        selector = dto.selector,
        label = dto.label,
        disposition = dto.disposition,
        sha256 = dto.sha256,
    )

    private fun mapScope(dto: SwarmBatchScopeDto): SwarmBatchScope = SwarmBatchScope(
        conflicts = dto.conflicts.map(::mapRuntimeConflict).toImmutableList(),
        scopeDrift = dto.scopeDrift.map(::mapScopeDrift).toImmutableList(),
        completionWithheld = dto.completionWithheld,
        degraded = dto.degraded?.trim()?.takeIf { it.isNotEmpty() },
    )

    private fun mapIntegration(dto: SwarmBatchIntegrationDto): SwarmBatchIntegration = SwarmBatchIntegration(
        ready = dto.ready,
        completionWithheld = dto.completionWithheld,
        includedSliceIds = dto.includedSliceIds.toImmutableList(),
        excludedCancelledSliceIds = dto.excludedCancelledSliceIds.toImmutableList(),
        runningSliceIds = dto.runningSliceIds.toImmutableList(),
        failedSliceIds = dto.failedSliceIds.toImmutableList(),
        unknownSliceIds = dto.unknownSliceIds.toImmutableList(),
    )

    private fun mapDispatchError(dto: SwarmDispatchErrorDto): SwarmDispatchError = SwarmDispatchError(
        code = dto.code,
        message = dto.message,
    )

    private inline fun <T> runCatchingSuspend(block: () -> T): Result<T> = try {
        Result.success(block())
    } catch (e: CancellationException) {
        throw e
    } catch (e: Throwable) {
        Result.failure(e)
    }

    companion object {
        fun buildApproveBody(planSha: String, compositionsShown: Boolean): JsonObject = buildJsonObject {
            put("planSha", JsonPrimitive(planSha))
            put("compositionsShown", JsonPrimitive(compositionsShown))
        }

        fun buildRejectBody(planSha: String): JsonObject = buildJsonObject {
            put("planSha", JsonPrimitive(planSha))
        }

        fun buildReviseBody(
            planSha: String,
            baseOid: String?,
            slices: List<SwarmSlicePatch>,
        ): JsonObject = buildJsonObject {
            put("planSha", JsonPrimitive(planSha))
            val cleanBaseOid = baseOid?.trim()?.takeIf { it.isNotEmpty() }
            if (cleanBaseOid != null) {
                put("baseOid", JsonPrimitive(cleanBaseOid))
            }
            put(
                "slices",
                buildJsonArray {
                    slices.forEach { slice ->
                        add(
                            buildJsonObject {
                                put("ref", JsonPrimitive(slice.ref.trim()))
                                put("task", JsonPrimitive(slice.task))
                                put(
                                    "ownedPaths",
                                    buildJsonArray {
                                        slice.ownedPaths.forEach { path -> add(JsonPrimitive(path)) }
                                    },
                                )
                                put("acceptanceCommand", JsonPrimitive(slice.acceptanceCommand))
                                put("provider", JsonPrimitive(slice.provider.trim()))
                                put("model", JsonPrimitive(slice.model.trim()))
                                when (val effort = slice.effortChange) {
                                    OptionalFieldPatch.Unchanged -> Unit
                                    OptionalFieldPatch.Clear -> put("effort", JsonNull)
                                    is OptionalFieldPatch.Set -> {
                                        val clean = effort.value.trim()
                                        if (clean.isEmpty()) {
                                            throw SwarmPlanException(
                                                httpStatus = 400,
                                                errorCode = "invalid_request",
                                                message = "effort 값을 입력하거나 비우기를 선택해 주세요.",
                                                needsRefresh = false,
                                            )
                                        }
                                        put("effort", JsonPrimitive(clean))
                                    }
                                }
                                when (val composition = slice.compositionChange) {
                                    OptionalFieldPatch.Unchanged -> Unit
                                    OptionalFieldPatch.Clear -> put("composition", JsonNull)
                                    is OptionalFieldPatch.Set -> {
                                        val clean = composition.value.trim()
                                        if (clean.isEmpty()) {
                                            throw SwarmPlanException(
                                                httpStatus = 400,
                                                errorCode = "invalid_request",
                                                message = "작업 흐름 값을 입력하거나 비우기를 선택해 주세요.",
                                                needsRefresh = false,
                                            )
                                        }
                                        put("composition", JsonPrimitive(clean))
                                    }
                                }
                            },
                        )
                    }
                },
            )
        }

        fun buildRetryBody(
            planSha: String,
            sliceRefs: List<String>?,
        ): JsonObject = buildJsonObject {
            put("planSha", JsonPrimitive(planSha))
            val cleanRefs = sliceRefs?.map { it.trim() }?.filter { it.isNotEmpty() }
            if (!cleanRefs.isNullOrEmpty()) {
                put(
                    "sliceRefs",
                    buildJsonArray {
                        cleanRefs.forEach { add(JsonPrimitive(it)) }
                    },
                )
            }
        }
    }
}
