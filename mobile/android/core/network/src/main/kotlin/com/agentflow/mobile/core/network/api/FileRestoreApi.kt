package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import java.util.concurrent.TimeUnit
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.OkHttpClient
import okhttp3.RequestBody
import retrofit2.Response
import retrofit2.Retrofit
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Tag

@Serializable
data class CheckpointDto(val index: Long, val turnId: String? = null, val createdAt: String? = null)

@Serializable
data class CheckpointListDto(val checkpoints: List<CheckpointDto>)

@Serializable
data class RestoreSessionDto(
    val role: String? = null,
    val status: String = "",
    val archivedAt: String? = null,
    val worktreeRemovedAt: String? = null,
    val afRun: String? = null,
)

@Serializable
data class RestoreDetailDto(val session: RestoreSessionDto, val items: List<SessionItemDto> = emptyList())

@Serializable
data class RestoredFilesDto(val restored: List<String>, val deleted: List<String>)

interface FileRestoreApi {
    @GET("/api/sessions/{id}/checkpoints")
    suspend fun checkpoints(@Tag host: HostBinding, @Path("id") session: String): Response<CheckpointListDto>

    @GET("/api/sessions/{id}")
    suspend fun detail(@Tag host: HostBinding, @Path("id") session: String): Response<RestoreDetailDto>

    @POST("/api/sessions/{id}/restore")
    suspend fun restore(@Tag host: HostBinding, @Path("id") session: String, @Body body: RequestBody): Response<RestoredFilesDto>
}

private const val READ_TIMEOUT_SECONDS = 180L

fun restoreBeforeTurn(turnId: String): RequestBody =
    OneShotJsonRequestBody(buildJsonObject { put("turnId", turnId) }.toString().toByteArray())

internal fun fileRestoreApi(retrofit: Retrofit): FileRestoreApi {
    val client = (retrofit.callFactory() as OkHttpClient).newBuilder()
        .readTimeout(READ_TIMEOUT_SECONDS, TimeUnit.SECONDS)
        .build()
    return retrofit.newBuilder().client(client).build().create(FileRestoreApi::class.java)
}
