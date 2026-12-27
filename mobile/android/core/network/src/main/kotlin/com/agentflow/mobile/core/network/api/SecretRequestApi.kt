package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.serialization.Serializable
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Tag

@Serializable
data class SecretRequestFieldDto(
    val name: String,
    val label: String,
    val placeholder: String? = null,
    val secret: Boolean = true,
    val optional: Boolean = false,
)

@Serializable
data class SecretRequestDto(
    val requestId: String,
    val sessionId: String,
    val label: String,
    val reason: String,
    val url: String? = null,
    val fields: List<SecretRequestFieldDto>,
    val status: String,
    val templateId: String,
    val createdAt: String,
)

@Serializable
data class SecretRequestsResponseDto(
    val sessionId: String,
    val secretRequests: List<SecretRequestDto>,
)

@Serializable
class SecretRequestAnswerDto(
    val type: String,
    val values: Map<String, String>? = null,
)

@Serializable
class SecretRequestAnswerBodyDto(val answer: SecretRequestAnswerDto)

@Serializable
data class SecretRequestReceiptDto(
    val status: String,
    val answeredAt: String,
)

interface SecretRequestApi {
    @GET("/api/sessions/{sessionId}/secret-requests")
    suspend fun list(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
    ): Response<SecretRequestsResponseDto>

    @POST("/api/sessions/{sessionId}/secret-requests/{requestId}/answer")
    suspend fun answer(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
        @Path("requestId") requestId: String,
        @Body body: SecretRequestAnswerBodyDto,
    ): Response<SecretRequestReceiptDto>
}
