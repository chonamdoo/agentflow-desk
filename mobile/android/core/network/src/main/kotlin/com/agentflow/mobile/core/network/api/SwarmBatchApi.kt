package com.agentflow.mobile.core.network.api

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.PATCH
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Query

@Serializable
data class PlanCompositionDto(
    val selector: String = "",
    val label: String = "",
    val disposition: String? = null,
    val sha256: String = "",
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
    val scopeDrift: List<String> = emptyList(),
    val includedInIntegration: Boolean = false,
    val retryable: Boolean = false,
)

@Serializable
data class SwarmBatchScopeDto(
    val conflicts: List<String> = emptyList(),
    val scopeDrift: List<String> = emptyList(),
    val completionWithheld: Boolean = false,
    val degraded: Boolean = false,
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
    val retried: List<String> = emptyList(),
    val preserved: List<String> = emptyList(),
    val unknown: List<String> = emptyList(),
    val excludedCancelled: List<String> = emptyList(),
    val dispatchError: SwarmDispatchErrorDto? = null,
)

interface SwarmBatchApi {

    @GET("/api/projects/{project}/swarm/batches")
    suspend fun listBatches(
        @Path("project") projectId: String,
        @Query("state") state: String = "all",
        @Query("limit") limit: Int = 50,
    ): Response<SwarmBatchListResponseDto>

    @GET("/api/projects/{project}/swarm/batches/{batch}")
    suspend fun inspectBatch(
        @Path("project") projectId: String,
        @Path("batch") batchId: String,
    ): Response<SwarmBatchDto>

    @POST("/api/projects/{project}/swarm/batches/{batch}/approve")
    suspend fun approveBatch(
        @Path("project") projectId: String,
        @Path("batch") batchId: String,
        @Body body: JsonObject,
    ): Response<SwarmBatchDecisionResponseDto>

    @POST("/api/projects/{project}/swarm/batches/{batch}/reject")
    suspend fun rejectBatch(
        @Path("project") projectId: String,
        @Path("batch") batchId: String,
        @Body body: JsonObject,
    ): Response<SwarmBatchDecisionResponseDto>

    @PATCH("/api/projects/{project}/swarm/batches/{batch}")
    suspend fun reviseBatch(
        @Path("project") projectId: String,
        @Path("batch") batchId: String,
        @Body body: JsonObject,
    ): Response<SwarmBatchDto>

    @POST("/api/projects/{project}/swarm/batches/{batch}/retry")
    suspend fun retryBatch(
        @Path("project") projectId: String,
        @Path("batch") batchId: String,
        @Body body: JsonObject,
    ): Response<SwarmBatchRetryResponseDto>
}
