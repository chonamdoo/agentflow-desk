package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.serialization.json.JsonObject
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.PUT
import retrofit2.http.Query
import retrofit2.http.Tag

interface ReviewConfigApi {
    @GET("/api/snapshot")
    suspend fun snapshot(@Tag host: HostBinding): Response<SnapshotResponseDto>

    @GET("/api/af/review/status")
    suspend fun status(
        @Tag host: HostBinding,
        @Query("projectId") projectId: String,
        @Query("refresh") refresh: Int?,
    ): Response<JsonObject>

    @PUT("/api/af/review/config")
    suspend fun update(@Tag host: HostBinding, @Body body: JsonObject): Response<JsonObject>

    @GET("/api/provider-accounts")
    suspend fun accounts(@Tag host: HostBinding): Response<JsonObject>

    @GET("/api/usage/limits")
    suspend fun limits(@Tag host: HostBinding): Response<RateLimitsDto>
}
