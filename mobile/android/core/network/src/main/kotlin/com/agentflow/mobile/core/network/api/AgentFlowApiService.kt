package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.AfActRequestDto
import com.agentflow.mobile.core.network.dto.AfOperationRequestDto
import com.agentflow.mobile.core.network.dto.AfOperationResponseDto
import com.agentflow.mobile.core.network.dto.AuthStatusDto
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.BotsListResponseDto
import com.agentflow.mobile.core.network.dto.BotsStatusDto
import com.agentflow.mobile.core.network.dto.BotRunPromptRequestDto
import com.agentflow.mobile.core.network.dto.BotRunPromptResponseDto
import com.agentflow.mobile.core.network.dto.BudgetsDto
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.DiffResultDto
import com.agentflow.mobile.core.network.dto.HarnessRunProgressDto
import com.agentflow.mobile.core.network.dto.IncidentsOverviewDto
import com.agentflow.mobile.core.network.dto.QaEvidenceListDto
import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.RoomsResponseDto
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageResponseDto
import com.agentflow.mobile.core.network.dto.SignOutResponseDto
import com.agentflow.mobile.core.network.dto.UsageReportDto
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
import retrofit2.http.Query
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

    @POST("/api/af/act")
    suspend fun actOnRun(
        @Body request: AfActRequestDto,
    ): Response<AfOperationResponseDto>

    @GET("/api/bots/rooms")
    suspend fun getRooms(): Response<RoomsResponseDto>

    @POST("/api/sessions/{id}/diff")
    suspend fun getSessionDiff(
        @Path("id") sessionId: String,
        @Body request: DiffRequestDto,
    ): Response<DiffResultDto>

    @GET("/api/harness-progress/{runId}")
    suspend fun getHarnessProgress(
        @Path("runId") runId: String,
    ): Response<HarnessRunProgressDto>

    @GET("/api/qa-evidence")
    suspend fun getQaEvidence(
        @Query("runId") runId: String,
    ): Response<QaEvidenceListDto>

    @POST("/api/sessions/{id}/messages")
    suspend fun sendSessionMessage(
        @Path("id") sessionId: String,
        @Body request: SendMessageRequestDto,
    ): Response<SendMessageResponseDto>

    @GET("/api/usage/report")
    suspend fun getUsageReport(
        @Query("from") from: String,
        @Query("to") to: String,
    ): Response<UsageReportDto>

    @GET("/api/usage/limits")
    suspend fun getUsageLimits(): Response<RateLimitsDto>

    @GET("/api/usage/budgets")
    suspend fun getUsageBudgets(): Response<BudgetsDto>

    @GET("/api/af/incidents")
    suspend fun getIncidents(): Response<IncidentsOverviewDto>

    @POST("/api/bots/{botId}/runs")
    suspend fun sendBotPrompt(
        @Path("botId") botId: String,
        @Body request: BotRunPromptRequestDto,
    ): Response<BotRunPromptResponseDto>

    @POST("/api/auth/sign-out")
    suspend fun signOut(): Response<SignOutResponseDto>
}
