package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SwarmPlan
import com.agentflow.mobile.core.model.SwarmPlanOutcome
import com.agentflow.mobile.core.model.SwarmPlanSlice
import com.agentflow.mobile.core.model.SwarmPlanSliceEdit
import com.agentflow.mobile.core.model.SwarmPlanWorkflow
import com.agentflow.mobile.core.network.api.OneShotJsonRequestBody
import com.agentflow.mobile.core.network.api.SwarmPlanApi
import com.agentflow.mobile.core.network.api.SwarmPlanDecisionDto
import com.agentflow.mobile.core.network.api.SwarmPlanDto
import com.agentflow.mobile.core.network.api.SwarmPlanSliceDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SwarmPlanRepository
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject

@Singleton
class SwarmPlanRepositoryImpl @Inject constructor(
    profiles: HostConnectionRepository,
    registry: ActiveHostRegistry,
    private val api: SwarmPlanApi,
    sessionExpiry: SessionExpiry,
    json: Json,
) : SwarmPlanRepository {
    private val guard = ParityRequestGuard(profiles, registry, sessionExpiry, json)

    override suspend fun plans(host: HostProfile, projectId: String): Result<List<SwarmPlan>> =
        guard.execute(host) { binding ->
            val project = requireCleanId(projectId, "프로젝트")
            guard.unwrap(api.plans(binding, project), "계획을 불러오지 못했습니다").batches.map(::toPlan)
        }

    override suspend fun approve(
        host: HostProfile,
        projectId: String,
        plan: SwarmPlan,
        compositionsShown: Boolean,
    ): Result<SwarmPlanOutcome> = decide(host, projectId, plan, "approve") {
        if (compositionsShown) put("compositionsShown", JsonPrimitive(true))
    }

    override suspend fun reject(host: HostProfile, projectId: String, plan: SwarmPlan): Result<SwarmPlanOutcome> =
        decide(host, projectId, plan, "reject") {}

    override suspend fun retry(
        host: HostProfile,
        projectId: String,
        plan: SwarmPlan,
        sliceRef: String,
    ): Result<SwarmPlanOutcome> = decide(host, projectId, plan, "retry") {
        put("sliceRefs", JsonArray(listOf(JsonPrimitive(sliceRef))))
    }

    override suspend fun revise(
        host: HostProfile,
        projectId: String,
        plan: SwarmPlan,
        edits: List<SwarmPlanSliceEdit>,
    ): Result<Unit> = guard.execute(host, write = true) { binding ->
        val byRef = edits.associateBy { it.ref }
        val body = buildJsonObject {
            put("planSha", JsonPrimitive(plan.planSha))
            put("slices", JsonArray(plan.slices.map { revisedSlice(it, byRef[it.ref] ?: SwarmPlanSliceEdit.of(it)) }))
        }
        guard.unwrap(
            api.revise(binding, requireCleanId(projectId, "프로젝트"), requireCleanId(plan.batchId, "계획"), oneShot(body)),
            "계획을 수정하지 못했습니다",
        )
        Unit
    }

    private suspend fun decide(
        host: HostProfile,
        projectId: String,
        plan: SwarmPlan,
        action: String,
        extra: JsonObjectBuilder.() -> Unit,
    ): Result<SwarmPlanOutcome> = guard.execute(host, write = true) { binding: HostBinding ->
        val body = buildJsonObject {
            put("planSha", JsonPrimitive(plan.planSha))
            extra()
        }
        val response = api.act(
            binding,
            requireCleanId(projectId, "프로젝트"),
            requireCleanId(plan.batchId, "계획"),
            action,
            oneShot(body),
        )
        toOutcome(guard.unwrap(response, "계획을 처리하지 못했습니다"), retried = action == "retry")
    }

    private fun oneShot(body: JsonObject) = OneShotJsonRequestBody(body.toString().toByteArray())

    private fun revisedSlice(slice: SwarmPlanSlice, edit: SwarmPlanSliceEdit): JsonObject = buildJsonObject {
        val provider = edit.provider.trim()
        val model = edit.model.trim()
        put("ref", JsonPrimitive(slice.ref))
        put("task", JsonPrimitive(edit.task.trim()))
        put("ownedPaths", JsonArray(slice.ownedPaths.map(::JsonPrimitive)))
        put("acceptanceCommand", JsonPrimitive(slice.acceptanceCommand))
        put("provider", JsonPrimitive(provider))
        put("model", JsonPrimitive(model))
        val effort = edit.effort.trim().ifEmpty { null }
        val keptByServer = slice.effort.takeIf { provider == slice.provider && model == slice.model }
        if (effort != keptByServer) put("effort", effort?.let(::JsonPrimitive) ?: JsonNull)
        if (edit.removeWorkflow && slice.workflow != null) put("composition", JsonNull)
    }

    private fun toOutcome(dto: SwarmPlanDecisionDto, retried: Boolean) = SwarmPlanOutcome(
        started = if (retried) dto.retried.size else dto.slices.count { !it.afRunId.isNullOrBlank() },
        preserved = dto.preserved.size,
        unknown = dto.unknown.size,
        failureCode = dto.dispatchError?.code,
        failureMessage = dto.dispatchError?.message,
    )

    private fun toPlan(dto: SwarmPlanDto) = SwarmPlan(
        batchId = dto.batchId,
        planSha = dto.planSha,
        state = dto.state,
        slices = dto.slices.map(::toSlice).toImmutableList(),
    )

    private fun toSlice(dto: SwarmPlanSliceDto) = SwarmPlanSlice(
        ref = dto.ref,
        task = dto.task?.takeIf { it.isNotBlank() },
        provider = dto.provider,
        model = dto.model,
        effort = dto.effort?.takeIf { it.isNotBlank() },
        workflow = dto.composition?.let { SwarmPlanWorkflow(it.selector, it.label, it.disposition, it.sha256) },
        ownedPaths = dto.ownedPaths.toImmutableList(),
        acceptanceCommand = dto.acceptanceCommand,
        status = dto.status,
        retryable = dto.retryable,
        attemptCount = dto.attemptCount,
    )
}
