package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.LoginCommandRequestDto
import com.agentflow.mobile.core.network.dto.ProviderAccountImpactDto
import com.agentflow.mobile.core.network.dto.ProviderLoginSessionDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.serialization.json.JsonObject
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.DELETE
import retrofit2.http.GET
import retrofit2.http.PATCH
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Tag

interface AccountManagementApi {
    @POST("/api/provider-accounts")
    suspend fun createAccount(@Tag host: HostBinding, @Body body: JsonObject): Response<JsonObject>

    @PATCH("/api/provider-accounts/{id}")
    suspend fun updateAccount(@Tag host: HostBinding, @Path("id") id: String, @Body body: JsonObject): Response<JsonObject>

    @POST("/api/provider-accounts/reorder")
    suspend fun reorderAccounts(@Tag host: HostBinding, @Body body: JsonObject): Response<JsonObject>

    @DELETE("/api/provider-accounts/{id}")
    suspend fun deleteAccount(@Tag host: HostBinding, @Path("id") id: String): Response<JsonObject>

    @GET("/api/provider-accounts/{id}/impact")
    suspend fun accountImpact(@Tag host: HostBinding, @Path("id") id: String): Response<ProviderAccountImpactDto>

    @POST("/api/provider-accounts/{id}/logout")
    suspend fun logoutAccount(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<JsonObject>

    @POST("/api/provider-accounts/{id}/probe")
    suspend fun probeAccount(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<JsonObject>

    @POST("/api/provider-accounts/{id}/login-command")
    suspend fun loginCommand(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body body: LoginCommandRequestDto,
    ): Response<ProviderLoginSessionDto>
}
