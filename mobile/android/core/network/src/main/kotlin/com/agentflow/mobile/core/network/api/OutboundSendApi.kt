package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import java.util.concurrent.TimeUnit
import okhttp3.OkHttpClient
import okhttp3.RequestBody
import okhttp3.ResponseBody
import retrofit2.Response
import retrofit2.Retrofit
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Tag

interface OutboundSendApi {
    @POST("/api/connectors/{connectorId}/send-execute")
    suspend fun execute(
        @Path("connectorId") connectorId: String,
        @Body body: RequestBody,
        @Tag host: HostBinding,
    ): Response<ResponseBody>

    @GET("/api/bots/approvals")
    suspend fun approvals(@Tag host: HostBinding): Response<BotApprovalsResponseDto>
}

const val OUTBOUND_SEND_ANSWER_TIMEOUT_MINUTES = 5L

fun createOutboundSendApi(retrofit: Retrofit, client: OkHttpClient): OutboundSendApi = retrofit.newBuilder()
    .client(client.newBuilder().readTimeout(OUTBOUND_SEND_ANSWER_TIMEOUT_MINUTES, TimeUnit.MINUTES).build())
    .build()
    .create(OutboundSendApi::class.java)
