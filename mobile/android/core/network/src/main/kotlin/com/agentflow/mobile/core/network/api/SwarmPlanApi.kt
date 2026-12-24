package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import okhttp3.RequestBody
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.PATCH
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Tag

@Serializable
data class SwarmPlanWorkflowDto(
    val selector: String = "",
    val label: String = "",
    val disposition: String? = null,
    val sha256: String = "",
)

@Serializable
data class SwarmPlanSliceDto(
    val ref: String,
    val task: String? = null,
    val provider: String = "",
    val model: String = "",
    val effort: String? = null,
    val composition: SwarmPlanWorkflowDto? = null,
    val ownedPaths: List<String> = emptyList(),
    val acceptanceCommand: String = "",
    val status: String = "",
    val retryable: Boolean = false,
    val attemptCount: Int = 0,
)

@Serializable
data class SwarmPlanDto(
    val batchId: String,
    val planSha: String,
    val state: String,
    val slices: List<SwarmPlanSliceDto>,
)

@Serializable
data class SwarmPlansResponseDto(val batches: List<SwarmPlanDto>)

@Serializable
data class SwarmPlanStartedSliceDto(val afRunId: String? = null)

@Serializable
data class SwarmPlanFailureDto(val code: String = "", val message: String = "")

@Serializable
data class SwarmPlanDecisionDto(
    val slices: List<SwarmPlanStartedSliceDto>,
    val retried: List<SwarmPlanStartedSliceDto> = emptyList(),
    val preserved: List<JsonObject> = emptyList(),
    val unknown: List<JsonObject> = emptyList(),
    val dispatchError: SwarmPlanFailureDto? = null,
)

interface SwarmPlanApi {
    @GET("/api/projects/{projectId}/swarm/batches?state=all")
    suspend fun plans(
        @Tag host: HostBinding,
        @Path("projectId") projectId: String,
    ): Response<SwarmPlansResponseDto>

    @POST("/api/projects/{projectId}/swarm/batches/{batchId}/{action}")
    suspend fun act(
        @Tag host: HostBinding,
        @Path("projectId") projectId: String,
        @Path("batchId") batchId: String,
        @Path("action") action: String,
        @Body body: RequestBody,
    ): Response<SwarmPlanDecisionDto>

    @PATCH("/api/projects/{projectId}/swarm/batches/{batchId}")
    suspend fun revise(
        @Tag host: HostBinding,
        @Path("projectId") projectId: String,
        @Path("batchId") batchId: String,
        @Body body: RequestBody,
    ): Response<JsonObject>
}
