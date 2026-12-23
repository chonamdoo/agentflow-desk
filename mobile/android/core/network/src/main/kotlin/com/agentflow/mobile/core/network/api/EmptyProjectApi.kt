package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.ApiErrorDetailDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import java.util.concurrent.TimeUnit
import kotlinx.serialization.Serializable
import okhttp3.OkHttpClient
import okhttp3.ResponseBody
import retrofit2.Response
import retrofit2.Retrofit
import retrofit2.http.Body
import retrofit2.http.POST
import retrofit2.http.Tag

@Serializable
data class EmptyProjectRequestDto(val name: String)

@Serializable
data class EmptyProjectReplyDto(
    val code: Int? = null,
    val stderr: String? = null,
    val timedOut: Boolean? = null,
    val registration: Registration? = null,
    val error: ApiErrorDetailDto? = null,
) {
    @Serializable
    data class Registration(val project: Project? = null)

    @Serializable
    data class Project(val id: String? = null)
}

interface EmptyProjectApi {
    @POST("/api/projects/empty")
    suspend fun create(
        @Tag host: HostBinding,
        @Body request: EmptyProjectRequestDto,
    ): Response<ResponseBody>

    companion object {
        private const val REPLY_TIMEOUT_SECONDS = 120L

        fun create(retrofit: Retrofit): EmptyProjectApi {
            val client = (retrofit.callFactory() as OkHttpClient).newBuilder()
                .retryOnConnectionFailure(false)
                .readTimeout(REPLY_TIMEOUT_SECONDS, TimeUnit.SECONDS)
                .build()
            return retrofit.newBuilder().client(client).build().create(EmptyProjectApi::class.java)
        }
    }
}
