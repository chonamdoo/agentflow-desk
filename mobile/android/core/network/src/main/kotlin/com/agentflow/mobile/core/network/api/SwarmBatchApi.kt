package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.PATCH
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Query
import retrofit2.http.Tag

@Serializable
data class PlanCompositionDto(
    val selector: String = "",
    val label: String = "",
    val disposition: String? = null,
    val sha256: String = "",
)

@Serializable
data class SwarmScopeDriftDto(
    @SerialName("run_id") val runId: String = "",
    @SerialName("slice_id") val sliceId: String? = null,
    val path: String = "",
    val kind: String = "",
)

@Serializable
data class SwarmRuntimeConflictDto(
    @SerialName("run_a") val runA: String = "",
    @SerialName("run_b") val runB: String = "",
    @SerialName("overlapping_paths") val overlappingPaths: List<String> = emptyList(),
    @SerialName("declared_overlaps") val declaredOverlaps: List<List<String>> = emptyList(),
)

@Serializable
data class SwarmPlanWarningDto(
    val code: String = "",
    val message: String = "",
    val unblock: String? = null,
)

@Serializable
data class SwarmSliceBlockedDto(
    val code: String = "",
    val message: String = "",
)

@Serializable
data class SwarmSliceDto(
    val ref: String = "",
    val sliceId: String? = null,
    val attemptCount: Int = 0,
    val state: String = "",
    val status: String? = null,
    val task: String = "",
    val title: String? = null,
    val kind: String? = null,
    val completion: String? = null,
    val dependsOn: List<String> = emptyList(),
    val ownedPaths: List<String> = emptyList(),
    val acceptanceCommand: String = "",
    val provider: String = "",
    val model: String = "",
    val pinnedProvider: String? = null,
    val pinnedModel: String? = null,
    val pinnedEffort: String? = null,
    val observedModel: String? = null,
    val modelObservationStatus: String = "",
    val effort: String? = null,
    val composition: PlanCompositionDto? = null,
    val afRunId: String? = null,
    val boardProvider: String? = null,
    val boardCardState: String? = null,
    val boardDesired: String? = null,
    val completedAt: String? = null,
    val declaredOwnedPaths: List<String> = emptyList(),
    val actualChangedPaths: List<String> = emptyList(),
    val scopeMatchesApproved: Boolean? = null,
    val scopeDrift: List<SwarmScopeDriftDto> = emptyList(),
    val includedInIntegration: Boolean = false,
    val retryable: Boolean = false,
    val startable: Boolean? = null,
    val blocked: SwarmSliceBlockedDto? = null,
)

@Serializable
data class SwarmBatchScopeDto(
    val conflicts: List<SwarmRuntimeConflictDto> = emptyList(),
    val scopeDrift: List<SwarmScopeDriftDto> = emptyList(),
    val completionWithheld: Boolean = false,
    val degraded: String? = null,
)

@Serializable
data class SwarmBatchIntegrationDto(
    val ready: Boolean = false,
    val completionWithheld: Boolean = false,
    val includedSliceIds: List<String> = emptyList(),
    val excludedCancelledSliceIds: List<String> = emptyList(),
    val runningSliceIds: List<String> = emptyList(),
    val failedSliceIds: List<String> = emptyList(),
    val unknownSliceIds: List<String> = emptyList(),
)

@Serializable
data class SwarmBatchDto(
    val batchId: String = "",
    val planSha: String = "",
    val previousPlanSha: String? = null,
    val state: String = "proposed",
    val baseOid: String? = null,
    val boardAvailable: Boolean = true,
    val approvedAt: String? = null,
    val consumedAt: String? = null,
    val createdAt: String? = null,
    val updatedAt: String? = null,
    val slices: List<SwarmSliceDto> = emptyList(),
    val warnings: List<SwarmPlanWarningDto> = emptyList(),
    val scope: SwarmBatchScopeDto? = null,
    val integration: SwarmBatchIntegrationDto? = null,
)

@Serializable
data class SwarmBatchListResponseDto(
    val batches: List<SwarmBatchDto> = emptyList(),
)

@Serializable
data class SwarmDispatchErrorDto(
    val code: String = "",
    val message: String = "",
)

@Serializable
data class SwarmBatchDecisionResponseDto(
    val slices: List<SwarmSliceDto> = emptyList(),
    val dispatchError: SwarmDispatchErrorDto? = null,
)

@Serializable
data class SwarmBatchRetryResponseDto(
    val slices: List<SwarmSliceDto> = emptyList(),
    val retried: List<SwarmSliceDto> = emptyList(),
    val preserved: List<SwarmSliceDto> = emptyList(),
    val unknown: List<SwarmSliceDto> = emptyList(),
    val excludedCancelled: List<SwarmSliceDto> = emptyList(),
    val dispatchError: SwarmDispatchErrorDto? = null,
)

interface SwarmBatchApi {

    @GET("/api/projects/{project}/swarm/batches")
    suspend fun listBatches(
        @Path("project") projectId: String,
        @Query("state") state: String = "all",
        @Query("limit") limit: Int = 50,
        @Tag binding: HostBinding? = null,
    ): Response<SwarmBatchListResponseDto>

    @GET("/api/projects/{project}/swarm/batches/{batch}")
    suspend fun inspectBatch(
        @Path("project") projectId: String,
        @Path("batch") batchId: String,
        @Tag binding: HostBinding? = null,
    ): Response<SwarmBatchDto>

    @POST("/api/projects/{project}/swarm/batches/{batch}/approve")
    suspend fun approveBatch(
        @Path("project") projectId: String,
        @Path("batch") batchId: String,
        @Body body: JsonObject,
        @Tag binding: HostBinding? = null,
    ): Response<SwarmBatchDecisionResponseDto>

    @POST("/api/projects/{project}/swarm/batches/{batch}/reject")
    suspend fun rejectBatch(
        @Path("project") projectId: String,
        @Path("batch") batchId: String,
        @Body body: JsonObject,
        @Tag binding: HostBinding? = null,
    ): Response<SwarmBatchDecisionResponseDto>

    @PATCH("/api/projects/{project}/swarm/batches/{batch}")
    suspend fun reviseBatch(
        @Path("project") projectId: String,
        @Path("batch") batchId: String,
        @Body body: JsonObject,
        @Tag binding: HostBinding? = null,
    ): Response<SwarmBatchDto>

    @POST("/api/projects/{project}/swarm/batches/{batch}/retry")
    suspend fun retryBatch(
        @Path("project") projectId: String,
        @Path("batch") batchId: String,
        @Body body: JsonObject,
        @Tag binding: HostBinding? = null,
    ): Response<SwarmBatchRetryResponseDto>
}
