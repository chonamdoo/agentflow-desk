package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.AfOperationRequestDto
import com.agentflow.mobile.core.network.dto.AfOperationResponseDto
import com.agentflow.mobile.core.network.dto.AuthStatusDto
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.BotsListResponseDto
import com.agentflow.mobile.core.network.dto.BotsStatusDto
import com.agentflow.mobile.core.network.dto.EnvironmentInfoDto
import com.agentflow.mobile.core.network.dto.EstopRequestDto
import com.agentflow.mobile.core.network.dto.EstopResponseDto
import com.agentflow.mobile.core.network.dto.HealthResponseDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketRequestDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketResponseDto
import com.agentflow.mobile.core.network.dto.PairExchangeRequestDto
import com.agentflow.mobile.core.network.dto.PairExchangeResponseDto
import com.agentflow.mobile.core.network.dto.ResolveInboxRequestDto
import com.agentflow.mobile.core.network.dto.SignedTicketDispatchRequestDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.dto.TicketDispatchResponseDto
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Url

interface UnauthenticatedAgentFlowApiService {
    @GET
    suspend fun probeHealth(
        @Url fullUrl: String,
    ): Response<HealthResponseDto>

    @GET
    suspend fun getEnvironmentInfo(
        @Url fullUrl: String,
    ): Response<EnvironmentInfoDto>

    @POST
    suspend fun exchangePairingCode(
        @Url fullUrl: String,
        @Body request: PairExchangeRequestDto,
    ): Response<PairExchangeResponseDto>
}

interface AgentFlowApiService {
    @GET("/api/auth/status")
    suspend fun getAuthStatus(): Response<AuthStatusDto>

    @GET("/api/snapshot")
    suspend fun getSnapshot(): Response<SnapshotResponseDto>

    @GET("/api/bots")
    suspend fun getBots(): Response<BotsListResponseDto>

    @GET("/api/bots/status")
    suspend fun getBotsStatus(): Response<BotsStatusDto>

    @GET("/api/bots/approvals")
    suspend fun getBotApprovals(): Response<BotApprovalsResponseDto>

    @POST("/api/bots/tickets/issue")
    suspend fun issueBotTicket(
        @Body request: IssueBotTicketRequestDto,
    ): Response<IssueBotTicketResponseDto>

    @POST("/api/bots/tickets/dispatch")
    suspend fun dispatchBotTicket(
        @Body request: SignedTicketDispatchRequestDto,
    ): Response<TicketDispatchResponseDto>

    @POST("/api/bots/estop")
    suspend fun setBotEstop(
        @Body request: EstopRequestDto,
    ): Response<EstopResponseDto>

    @POST("/api/inbox/{id}/resolve")
    suspend fun resolveInboxItem(
        @Path("id") id: String,
        @Body request: ResolveInboxRequestDto,
    ): Response<Unit>

    @POST("/api/af/{op}")
    suspend fun invokeAfOp(
        @Path("op") op: String,
        @Body request: AfOperationRequestDto,
    ): Response<AfOperationResponseDto>
}
