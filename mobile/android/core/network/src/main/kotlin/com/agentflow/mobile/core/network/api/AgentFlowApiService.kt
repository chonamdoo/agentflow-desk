package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.AfActRequestDto
import com.agentflow.mobile.core.network.dto.ArtifactResponseDto
import com.agentflow.mobile.core.network.dto.ContextHandoffRequestDto
import com.agentflow.mobile.core.network.dto.ContextHandoffResponseDto
import com.agentflow.mobile.core.network.dto.SessionAgentsResponseDto
import com.agentflow.mobile.core.network.dto.SessionFlowResponseDto
import com.agentflow.mobile.core.network.dto.SessionScheduleActionRequestDto
import com.agentflow.mobile.core.network.dto.SessionScheduleConfirmDraftRequestDto
import com.agentflow.mobile.core.network.dto.SessionSchedulesResponseDto
import com.agentflow.mobile.core.network.dto.AfOperationRequestDto
import com.agentflow.mobile.core.network.dto.AfOperationResponseDto
import com.agentflow.mobile.core.network.dto.AuthStatusDto
import com.agentflow.mobile.core.network.dto.BiometricChallengeRequestDto
import com.agentflow.mobile.core.network.dto.BiometricKeyRequestDto
import com.agentflow.mobile.core.network.dto.BiometricChallengeResponseDto
import com.agentflow.mobile.core.network.dto.EstopReleaseChallengeResponseDto
import com.agentflow.mobile.core.network.dto.BotGenUiBlocksResponseDto
import com.agentflow.mobile.core.network.dto.GenUiSubmitRequestDto
import com.agentflow.mobile.core.network.dto.GenUiSubmitResponseDto
import com.agentflow.mobile.core.network.dto.MobileDevicesResponseDto
import com.agentflow.mobile.core.network.dto.OrchestratorSessionResponseDto
import com.agentflow.mobile.core.network.dto.PushTokenRemovedDto
import com.agentflow.mobile.core.network.dto.PushTokenRequestDto
import com.agentflow.mobile.core.network.dto.ProjectMaterialKindsDto
import com.agentflow.mobile.core.network.dto.PushTokenResponseDto
import com.agentflow.mobile.core.network.dto.RevokeDeviceResponseDto
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.CancelStoppedRunRequestDto
import com.agentflow.mobile.core.network.dto.ChatModelsResponseDto
import com.agentflow.mobile.core.network.dto.BotChatMessagesResponseDto
import com.agentflow.mobile.core.network.dto.BotChatSendRequestDto
import com.agentflow.mobile.core.network.dto.BotChatSendResponseDto
import com.agentflow.mobile.core.network.dto.BotConversationStopResponseDto
import com.agentflow.mobile.core.network.dto.BotDetailResponseDto
import com.agentflow.mobile.core.network.dto.BotIntegrationsResponseDto
import com.agentflow.mobile.core.network.dto.BotPinnedSkillsDto
import com.agentflow.mobile.core.network.dto.BotRunPromptRequestDto
import com.agentflow.mobile.core.network.dto.BotRunPromptResponseDto
import com.agentflow.mobile.core.network.dto.BotTemplatesResponseDto
import com.agentflow.mobile.core.network.dto.BotsListResponseDto
import com.agentflow.mobile.core.network.dto.BotsStatusDto
import com.agentflow.mobile.core.network.dto.BudgetsDto
import com.agentflow.mobile.core.network.dto.CommitRoomCardRequestDto
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffRequestDto
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffResponseDto
import com.agentflow.mobile.core.network.dto.ComposerFolderFilesDto
import com.agentflow.mobile.core.network.dto.ComposerSlashCommandDto
import com.agentflow.mobile.core.network.dto.ConfirmHomeProjectRequestDto
import com.agentflow.mobile.core.network.dto.ConnectorsResponseDto
import com.agentflow.mobile.core.network.dto.CreateRoomRequestDto
import com.agentflow.mobile.core.network.dto.DeleteBotResponseDto
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.DiffResultDto
import com.agentflow.mobile.core.network.dto.DismissInboxRequestDto
import com.agentflow.mobile.core.network.dto.DismissInboxResponseDto
import com.agentflow.mobile.core.network.dto.HarnessRunProgressDto
import com.agentflow.mobile.core.network.dto.HomeProjectRequestDto
import com.agentflow.mobile.core.network.dto.HomeProjectRequestResponseDto
import com.agentflow.mobile.core.network.dto.IncidentsOverviewDto
import com.agentflow.mobile.core.network.dto.PatchBotRequestDto
import com.agentflow.mobile.core.network.dto.PatchBotResponseDto
import com.agentflow.mobile.core.network.dto.CreateBotRoutineRequestDto
import com.agentflow.mobile.core.network.dto.CreateBotRoutineResponseDto
import com.agentflow.mobile.core.network.dto.DeleteBotRoutineResponseDto
import com.agentflow.mobile.core.network.dto.ParseScheduleRequestDto
import com.agentflow.mobile.core.network.dto.ParseScheduleResponseDto
import com.agentflow.mobile.core.network.dto.SchedulePreviewRequestDto
import com.agentflow.mobile.core.network.dto.SchedulePreviewResponseDto
import com.agentflow.mobile.core.network.dto.PatchBotRoutineRequestDto
import com.agentflow.mobile.core.network.dto.PatchBotRoutineResponseDto
import com.agentflow.mobile.core.network.dto.RunBotRoutineRequestDto
import com.agentflow.mobile.core.network.dto.RunBotRoutineResponseDto
import com.agentflow.mobile.core.network.dto.ScheduleCalendarResponseDto
import com.agentflow.mobile.core.network.dto.PatchRoomRequestDto
import com.agentflow.mobile.core.network.dto.QaEvidenceListDto
import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallRequestDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallResponseDto
import com.agentflow.mobile.core.network.dto.ResumableSessionsResponseDto
import com.agentflow.mobile.core.network.dto.ResumeRecoveryResponseDto
import com.agentflow.mobile.core.network.dto.RoomMessagesPageResponseDto
import com.agentflow.mobile.core.network.dto.RoomsResponseDto
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageResponseDto
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionQueueResponseDto
import com.agentflow.mobile.core.network.dto.SessionWindowResponseDto
import com.agentflow.mobile.core.network.dto.SendRoomMessageRequestDto
import com.agentflow.mobile.core.network.dto.SignOutResponseDto
import com.agentflow.mobile.core.network.dto.StopRoomRequestDto
import com.agentflow.mobile.core.network.dto.StopSubagentRequestDto
import com.agentflow.mobile.core.network.dto.StopSubagentResponseDto
import com.agentflow.mobile.core.network.dto.SessionUsageDto
import com.agentflow.mobile.core.network.dto.UsageReportDto
import com.agentflow.mobile.core.network.dto.WorkflowDefinitionsResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowRunStepsResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowRunsResponseDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.EnvironmentInfoDto
import com.agentflow.mobile.core.network.dto.EstopRequestDto
import com.agentflow.mobile.core.network.dto.EstopResponseDto
import com.agentflow.mobile.core.network.dto.HealthResponseDto
import com.agentflow.mobile.core.network.dto.HostResumeResponseDto
import com.agentflow.mobile.core.network.dto.HostStatusDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketRequestDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketResponseDto
import com.agentflow.mobile.core.network.dto.McpInstallEnvelopeDto
import com.agentflow.mobile.core.network.dto.McpInstallToggleRequestDto
import com.agentflow.mobile.core.network.dto.McpInstallsResponseDto
import com.agentflow.mobile.core.network.dto.McpPreviewResponseDto
import com.agentflow.mobile.core.network.dto.PairExchangeResponseDto
import com.agentflow.mobile.core.network.dto.QaApproveRequestDto
import com.agentflow.mobile.core.network.dto.QaAttemptDto
import com.agentflow.mobile.core.network.dto.BotSkillHealthSummaryDto
import com.agentflow.mobile.core.network.dto.CreateOncallReproPlanRequestDto
import com.agentflow.mobile.core.network.dto.DeskSettingsDto
import com.agentflow.mobile.core.network.dto.HillClimbRunsResponseDto
import com.agentflow.mobile.core.network.dto.OncallReproPlanEnvelopeDto
import com.agentflow.mobile.core.network.dto.OncallReproRunsResponseDto
import com.agentflow.mobile.core.network.dto.ProviderAccountsResponseDto
import com.agentflow.mobile.core.network.dto.ProviderCliUpdateStatusDto
import com.agentflow.mobile.core.network.dto.QaNodesResponseDto
import com.agentflow.mobile.core.network.dto.QaRequestDto
import com.agentflow.mobile.core.network.dto.QaRequestsResponseDto
import com.agentflow.mobile.core.network.dto.ResolveInboxRequestDto
import com.agentflow.mobile.core.network.dto.ServerUpdateInstallRequestDto
import com.agentflow.mobile.core.network.dto.ServerUpdateStatusDto
import com.agentflow.mobile.core.network.dto.SetupStatusResponseDto
import com.agentflow.mobile.core.network.dto.SignedTicketDispatchRequestDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.dto.TicketDispatchResponseDto
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody
import okhttp3.ResponseBody
import okio.BufferedSink
import retrofit2.Response
import com.agentflow.mobile.core.network.interceptor.HostBinding
import retrofit2.http.Tag
import retrofit2.http.Body
import retrofit2.http.DELETE
import retrofit2.http.GET
import retrofit2.http.Headers
import retrofit2.http.PATCH
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Query
import retrofit2.http.Streaming
import retrofit2.http.Url

interface UnauthenticatedAgentFlowApiService {
    @Headers("Connection: close")
    @GET
    suspend fun probeHealth(
        @Url fullUrl: String,
    ): Response<HealthResponseDto>

    @Headers("Connection: close")
    @GET
    suspend fun getEnvironmentInfo(
        @Url fullUrl: String,
    ): Response<EnvironmentInfoDto>

    @Headers("Connection: close")
    @POST
    suspend fun exchangePairingCode(
        @Url fullUrl: String,
        @Body request: RequestBody,
    ): Response<PairExchangeResponseDto>
}

class OneShotJsonRequestBody(private val payload: ByteArray) : RequestBody() {
    override fun contentType() = JSON_MEDIA_TYPE
    override fun contentLength() = payload.size.toLong()
    override fun isOneShot() = true
    override fun writeTo(sink: BufferedSink) {
        sink.write(payload)
    }

    private companion object {
        val JSON_MEDIA_TYPE = "application/json; charset=utf-8".toMediaType()
    }
}

interface AgentFlowApiService {
    @GET("/api/auth/status")
    suspend fun getAuthStatus(): Response<AuthStatusDto>

    @GET("/api/snapshot")
    suspend fun getSnapshot(): Response<SnapshotResponseDto>

    @GET("/api/snapshot")
    suspend fun getSnapshotIfNoneMatch(
        @retrofit2.http.Header("If-None-Match") ifNoneMatch: String,
    ): Response<SnapshotResponseDto>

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

    @POST("/api/bots/tickets/dispatch")
    suspend fun cancelStoppedRun(
        @Body request: CancelStoppedRunRequestDto,
    ): Response<TicketDispatchResponseDto>

    @POST("/api/bots/tickets/biometric-challenge")
    suspend fun requestBiometricChallenge(
        @Body request: BiometricChallengeRequestDto,
    ): Response<BiometricChallengeResponseDto>

    @POST("/api/bots/estop/release-challenge")
    suspend fun requestEstopReleaseChallenge(): Response<EstopReleaseChallengeResponseDto>

    @POST("/api/bots/estop")
    suspend fun setBotEstop(
        @Body request: EstopRequestDto,
    ): Response<EstopResponseDto>

    @POST("/api/inbox/{id}/resolve")
    suspend fun resolveInboxItem(
        @Path("id") id: String,
        @Body request: ResolveInboxRequestDto,
    ): Response<Unit>

    @POST("/api/inbox/dismiss")
    suspend fun dismissInboxItems(
        @Body request: DismissInboxRequestDto,
    ): Response<DismissInboxResponseDto>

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

    @POST("/api/bots/rooms")
    suspend fun createRoom(
        @Body request: CreateRoomRequestDto,
    ): Response<JsonObject>

    @GET("/api/bots/rooms/{roomId}")
    suspend fun getRoom(
        @Path("roomId") roomId: String,
        @Tag binding: HostBinding,
    ): Response<JsonObject>

    @GET("/api/bots/rooms/{roomId}/chains/{chainId}/reply-progress")
    suspend fun getRoomReplyProgress(
        @Path("roomId") roomId: String,
        @Path("chainId") chainId: String,
        @Tag binding: HostBinding,
    ): Response<JsonObject>

    @GET("/api/bots/rooms/{roomId}/messages")
    suspend fun getRoomMessagesPage(
        @Path("roomId") roomId: String,
        @Query("limit") limit: Int = 40,
        @Query("beforeSeq") beforeSeq: String? = null,
    ): Response<RoomMessagesPageResponseDto>

    @PATCH("/api/bots/rooms/{roomId}")
    suspend fun updateRoom(
        @Path("roomId") roomId: String,
        @Body request: PatchRoomRequestDto,
    ): Response<JsonObject>

    @POST("/api/bots/rooms/{roomId}/delivery-status")
    suspend fun roomDeliveryStatus(
        @Path("roomId") roomId: String,
        @Body request: Map<String, String>,
        @Tag binding: HostBinding,
    ): Response<JsonObject>

    @POST("/api/bots/rooms/{roomId}/resume-delivery")
    suspend fun resumeRoomDelivery(
        @Path("roomId") roomId: String,
        @Body request: Map<String, String>,
        @Tag binding: HostBinding,
    ): Response<JsonObject>

    @POST("/api/bots/rooms/{roomId}/messages")
    suspend fun sendRoomMessage(
        @Path("roomId") roomId: String,
        @Body request: SendRoomMessageRequestDto,
        @Tag binding: HostBinding,
    ): Response<JsonObject>

    @POST("/api/bots/rooms/{roomId}/stop")
    suspend fun stopRoom(
        @Path("roomId") roomId: String,
        @Body request: StopRoomRequestDto = StopRoomRequestDto(),
    ): Response<JsonObject>

    @POST("/api/bots/rooms/{roomId}/halt")
    suspend fun haltRoom(
        @Path("roomId") roomId: String,
        @Body request: StopRoomRequestDto = StopRoomRequestDto(),
    ): Response<JsonObject>

    @POST("/api/bots/rooms/{roomId}/cards/{cardId}/commit")
    suspend fun commitRoomCard(
        @Path("roomId") roomId: String,
        @Path("cardId") cardId: String,
        @Body request: CommitRoomCardRequestDto,
    ): Response<JsonObject>

    @POST("/api/sessions/{id}/diff")
    suspend fun getSessionDiff(
        @Path("id") sessionId: String,
        @Body request: DiffRequestDto,
        @Tag host: HostBinding? = null,
    ): Response<DiffResultDto>

    @GET("/api/sessions/{id}/flow")
    suspend fun getSessionFlow(
        @Tag host: HostBinding,
        @Path("id") sessionId: String,
    ): Response<SessionFlowResponseDto>

    @GET("/api/sessions/{id}/schedules")
    suspend fun getSessionSchedules(
        @Tag host: HostBinding,
        @Path("id") sessionId: String,
    ): Response<SessionSchedulesResponseDto>

    @GET("/api/sessions/{id}/agents")
    suspend fun getSessionAgents(
        @Tag host: HostBinding? = null,
        @Path("id") sessionId: String,
        @Query("scope") scope: String = "active",
        @Query("limit") limit: Int = 50,
        @Query("cursor") cursor: String? = null,
    ): Response<SessionAgentsResponseDto>

    @POST("/api/sessions/{id}/context-handoff")
    suspend fun contextHandoffSession(
        @Tag host: HostBinding? = null,
        @Path("id") sessionId: String,
        @Body request: ContextHandoffRequestDto,
    ): Response<ContextHandoffResponseDto>

    @POST("/api/sessions/{id}/schedule-drafts/{draftId}/confirm")
    suspend fun confirmSessionScheduleDraft(
        @Tag host: HostBinding,
        @Path("id") sessionId: String,
        @Path("draftId") draftId: String,
        @Body request: SessionScheduleConfirmDraftRequestDto,
    ): Response<JsonObject>

    @retrofit2.http.HTTP(method = "DELETE", path = "/api/sessions/{id}/schedule-drafts/{draftId}", hasBody = true)
    suspend fun cancelSessionScheduleDraft(
        @Tag host: HostBinding,
        @Path("id") sessionId: String,
        @Path("draftId") draftId: String,
        @Body request: SessionScheduleActionRequestDto,
    ): Response<JsonObject>

    @POST("/api/sessions/{id}/schedules/{scheduleId}/pause")
    suspend fun pauseSessionSchedule(
        @Tag host: HostBinding,
        @Path("id") sessionId: String,
        @Path("scheduleId") scheduleId: String,
        @Body request: SessionScheduleActionRequestDto,
    ): Response<JsonObject>

    @POST("/api/sessions/{id}/schedules/{scheduleId}/resume")
    suspend fun resumeSessionSchedule(
        @Tag host: HostBinding,
        @Path("id") sessionId: String,
        @Path("scheduleId") scheduleId: String,
        @Body request: SessionScheduleActionRequestDto,
    ): Response<JsonObject>

    @POST("/api/sessions/{id}/schedules/{scheduleId}/run")
    suspend fun runSessionScheduleNow(
        @Tag host: HostBinding,
        @Path("id") sessionId: String,
        @Path("scheduleId") scheduleId: String,
        @Body request: SessionScheduleActionRequestDto,
    ): Response<JsonObject>

    @retrofit2.http.HTTP(method = "DELETE", path = "/api/sessions/{id}/schedules/{scheduleId}", hasBody = true)
    suspend fun deleteSessionSchedule(
        @Tag host: HostBinding,
        @Path("id") sessionId: String,
        @Path("scheduleId") scheduleId: String,
        @Body request: SessionScheduleActionRequestDto,
    ): Response<JsonObject>

    @Headers("Cache-Control: no-store")
    @GET("/api/artifacts")
    suspend fun getTurnArtifacts(
        @Tag host: HostBinding,
        @Query("sessionId") sessionId: String,
        @Query("origin") origin: String = "turn",
    ): Response<List<ArtifactResponseDto>>

    @Headers("Cache-Control: no-store")
    @GET("/api/artifacts/{id}")
    suspend fun getArtifactHtmlPreview(
        @Tag host: HostBinding,
        @Path("id") artifactId: String,
        @Query("view") view: String = "html-preview",
        @Query("sessionId") sessionId: String,
        @Query("itemId") itemId: String,
    ): Response<JsonObject>

    @Streaming
    @GET("/api/artifacts/{id}")
    suspend fun getArtifactContent(
        @Tag host: HostBinding,
        @Path("id") artifactId: String,
    ): Response<ResponseBody>

    @GET("/api/harness-progress/{runId}")
    suspend fun getHarnessProgress(
        @Path("runId") runId: String,
    ): Response<HarnessRunProgressDto>

    @GET("/api/qa-evidence")
    suspend fun getQaEvidence(
        @Query("runId") runId: String,
    ): Response<QaEvidenceListDto>

    @GET("/api/sessions/{id}/chat-models")
    suspend fun getSessionChatModels(@Path("id") sessionId: String): Response<ChatModelsResponseDto>

    @GET("/api/bots/{botId}/chat-models")
    suspend fun getBotChatModels(@Path("botId") botId: String): Response<ChatModelsResponseDto>

    @GET("/api/projects/{id}/materials?limit=1")
    suspend fun getRecentProjectMaterialKind(
        @Path("id") projectId: String,
        @Tag binding: HostBinding,
    ): Response<ProjectMaterialKindsDto>

    @GET("/api/sessions/{id}/snapshot?turns=1&countEarlier=false")
    suspend fun getRecentSessionTurn(
        @Path("id") sessionId: String,
        @Tag binding: HostBinding,
    ): Response<SessionDetailResponseDto>

    @GET("/api/sessions/{id}/snapshot?turns=20")
    suspend fun getSessionWindow(
        @Path("id") sessionId: String,
        @Query("item") itemId: String,
    ): Response<SessionWindowResponseDto>

    @GET("/api/sessions/{id}/snapshot")
    suspend fun getSessionEarlierTurns(
        @Path("id") sessionId: String,
        @Query("turns") turns: Int = 20,
        @Query("before") beforeTurnId: String? = null,
        @Query("countEarlier") countEarlier: Boolean = true,
    ): Response<SessionWindowResponseDto>

    @GET("/api/sessions/{id}/snapshot")
    suspend fun getSessionEarlierTurnsIfNoneMatch(
        @Path("id") sessionId: String,
        @retrofit2.http.Header("If-None-Match") ifNoneMatch: String,
        @Query("turns") turns: Int = 20,
        @Query("before") beforeTurnId: String? = null,
        @Query("countEarlier") countEarlier: Boolean = true,
    ): Response<SessionWindowResponseDto>

    @GET("/api/sessions/{id}/queue")
    suspend fun getSessionQueue(
        @Path("id") sessionId: String,
    ): Response<SessionQueueResponseDto>

    @GET("/api/sessions/{id}")
    suspend fun getSessionDetail(
        @Path("id") sessionId: String,
    ): Response<SessionDetailResponseDto>

    @GET("/api/sessions/{id}")
    suspend fun getSessionDetailIfNoneMatch(
        @Path("id") sessionId: String,
        @retrofit2.http.Header("If-None-Match") ifNoneMatch: String,
    ): Response<SessionDetailResponseDto>

    @POST("/api/sessions/{id}/messages")
    suspend fun sendSessionMessage(
        @Path("id") sessionId: String,
        @Body request: SendMessageRequestDto,
    ): Response<SendMessageResponseDto>

    @POST("/api/sessions/{id}/interrupt")
    suspend fun interruptSession(
        @Path("id") sessionId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<SendMessageResponseDto>

    @POST("/api/sessions/{id}/queue/{messageId}/send-now")
    suspend fun sendQueuedMessageNow(
        @Path("id") sessionId: String,
        @Path("messageId") messageId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<JsonObject>

    @DELETE("/api/sessions/{id}/queue/{messageId}")
    suspend fun deleteQueuedMessage(
        @Path("id") sessionId: String,
        @Path("messageId") messageId: String,
    ): Response<JsonObject>

    @POST("/api/sessions/{id}/subagents/stop")
    suspend fun stopSubagent(
        @Path("id") sessionId: String,
        @Body request: StopSubagentRequestDto,
    ): Response<StopSubagentResponseDto>

    @GET("/api/orchestration/orchestrator")
    suspend fun getOrchestratorSession(): Response<OrchestratorSessionResponseDto>

    @POST("/api/orchestration/orchestrator/messages")
    suspend fun sendOrchestratorMessage(
        @Body request: SendMessageRequestDto,
    ): Response<SendMessageResponseDto>

    @POST("/api/orchestration/home/project-request")
    suspend fun sendHomeProjectRequest(
        @Body request: HomeProjectRequestDto,
    ): Response<HomeProjectRequestResponseDto>

    @POST("/api/orchestration/home/project-request/{bindingId}/confirm")
    suspend fun confirmHomeProjectRequest(
        @Path("bindingId") bindingId: String,
        @Body request: ConfirmHomeProjectRequestDto,
    ): Response<HomeProjectRequestResponseDto>

    @GET("/api/usage/sessions/{id}")
    suspend fun getSessionUsage(@Path("id") id: String, @Tag binding: HostBinding): Response<SessionUsageDto>

    @GET("/api/commands")
    suspend fun getCommands(
        @retrofit2.http.Query("provider") provider: String? = null,
        @Tag binding: HostBinding,
    ): Response<List<ComposerSlashCommandDto>>

    @GET("/api/projects/{id}/commands")
    suspend fun getProjectCommands(
        @Path("id") id: String,
        @retrofit2.http.Query("provider") provider: String? = null,
        @Tag binding: HostBinding,
    ): Response<List<ComposerSlashCommandDto>>

    @GET("/api/projects/{id}/files")
    suspend fun getProjectFiles(
        @Path("id") id: String,
        @Tag binding: HostBinding,
    ): Response<ComposerFolderFilesDto>

    @GET("/api/sessions/{id}/commands")
    suspend fun getSessionCommands(
        @Path("id") id: String,
        @retrofit2.http.Query("provider") provider: String? = null,
        @Tag binding: HostBinding,
    ): Response<List<ComposerSlashCommandDto>>

    @GET("/api/sessions/{id}/files")
    suspend fun getSessionFiles(
        @Path("id") id: String,
        @Tag binding: HostBinding,
    ): Response<ComposerFolderFilesDto>

    @GET("/api/bots/{botId}/skills")
    suspend fun getBotSkills(
        @Path("botId") botId: String,
        @Tag binding: HostBinding,
    ): Response<BotPinnedSkillsDto>

    @GET("/api/usage/report")
    suspend fun getUsageReport(
        @Query("from") from: String,
        @Query("to") to: String,
        @Query("tzOffsetMinutes") tzOffsetMinutes: Int? = null,
    ): Response<UsageReportDto>

    @GET("/api/usage/limits")
    suspend fun getUsageLimits(@Tag binding: HostBinding? = null): Response<RateLimitsDto>

    @GET("/api/usage/budgets")
    suspend fun getUsageBudgets(): Response<BudgetsDto>

    @GET("/api/af/incidents")
    suspend fun getIncidents(): Response<IncidentsOverviewDto>

    @Headers("Cache-Control: no-cache")
    @GET("/api/bots/{botId}/genui")
    suspend fun getBotGenUiBlocks(
        @Path("botId") botId: String,
        @Tag binding: HostBinding? = null,
    ): Response<BotGenUiBlocksResponseDto>

    @POST("/api/bots/{botId}/genui/{blockId}/submit")
    suspend fun submitGenUiBlock(
        @Path("botId") botId: String,
        @Path("blockId") blockId: String,
        @Body request: GenUiSubmitRequestDto,
        @Tag binding: HostBinding? = null,
    ): Response<GenUiSubmitResponseDto>

    @GET("/api/bots/{botId}/messages")
    suspend fun getBotMessages(
        @Path("botId") botId: String,
        @Query("conversationId") conversationId: String? = null,
        @Query("afterSeq") afterSeq: Int? = null,
        @Query("limit") limit: Int? = null,
    ): Response<BotChatMessagesResponseDto>

    @POST("/api/bots/{botId}/messages")
    suspend fun sendBotMessage(
        @Path("botId") botId: String,
        @Body request: BotChatSendRequestDto,
    ): Response<BotChatSendResponseDto>

    @POST("/api/bots/{botId}/conversations/{conversationId}/stop")
    suspend fun stopBotConversation(
        @Path("botId") botId: String,
        @Path("conversationId") conversationId: String,
        @Tag binding: HostBinding,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<BotConversationStopResponseDto>

    @POST("/api/bots/{botId}/runs")
    suspend fun startBotRun(
        @Path("botId") botId: String,
        @Body request: BotRunPromptRequestDto,
    ): Response<BotRunPromptResponseDto>

    @GET("/api/mobile/devices")
    suspend fun getMobileDevices(): Response<MobileDevicesResponseDto>

    /** 200 when this device had no key or the same key; 409 `pairing_key_changed` when it had a different one. */
    @POST("/api/mobile/biometric-key")
    suspend fun registerBiometricKey(
        @Body request: BiometricKeyRequestDto,
    ): Response<Unit>

    @DELETE("/api/mobile/devices/current")
    suspend fun revokeCurrentDevice(): Response<RevokeDeviceResponseDto>

    @POST("/api/mobile/push-token")
    suspend fun registerPushToken(
        @Body request: PushTokenRequestDto,
        @Tag binding: HostBinding? = null,
    ): Response<PushTokenResponseDto>

    @DELETE("/api/mobile/push-token")
    suspend fun removePushToken(
        @Tag binding: HostBinding? = null,
    ): Response<PushTokenRemovedDto>

    /** Bytes of the first image artifact (or `artifactId`); the server checks size and sha256 before sending. */
    @GET("/api/qa-evidence/{evidenceId}/image")
    suspend fun getQaEvidenceImage(
        @Path("evidenceId") evidenceId: String,
        @Query("artifactId") artifactId: String? = null,
    ): Response<ResponseBody>

    @POST("/api/auth/sign-out")
    suspend fun signOut(): Response<SignOutResponseDto>

    @GET("/api/host/status")
    suspend fun getHostStatus(): Response<HostStatusDto>

    @POST("/api/host/resume")
    suspend fun resumeHost(
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<HostResumeResponseDto>

    @GET("/api/qa/requests")
    suspend fun getQaRequests(
        @Query("projectId") projectId: String? = null,
        @Query("afRun") afRun: String? = null,
    ): Response<QaRequestsResponseDto>

    @GET("/api/qa/requests/{requestId}")
    suspend fun getQaRequest(
        @Path("requestId") requestId: String,
    ): Response<QaRequestDto>

    @POST("/api/qa/requests/{requestId}/approve")
    suspend fun approveQaRequest(
        @Path("requestId") requestId: String,
        @Body request: QaApproveRequestDto,
    ): Response<QaRequestDto>

    @POST("/api/qa/requests/{requestId}/discard")
    suspend fun discardQaRequest(
        @Path("requestId") requestId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<QaRequestDto>

    @POST("/api/qa/requests/{requestId}/jobs/{platform}/{attempt}/cancel")
    suspend fun cancelQaAttempt(
        @Path("requestId") requestId: String,
        @Path("platform") platform: String,
        @Path("attempt") attempt: Int,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<QaAttemptDto>

    @POST("/api/qa/requests/{requestId}/jobs/{platform}/rerun")
    suspend fun rerunQaPlatform(
        @Path("requestId") requestId: String,
        @Path("platform") platform: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<QaAttemptDto>

    @GET("/api/qa/requests/{requestId}/jobs/{platform}/{attempt}/artifacts/{artifactId}")
    suspend fun downloadQaArtifact(
        @Path("requestId") requestId: String,
        @Path("platform") platform: String,
        @Path("attempt") attempt: Int,
        @Path("artifactId") artifactId: String,
    ): Response<ResponseBody>

    @GET("/api/mcp-marketplace/installs")
    suspend fun getMcpInstalls(): Response<McpInstallsResponseDto>

    @PATCH("/api/mcp-marketplace/installs/{installId}")
    suspend fun toggleMcpInstall(
        @Path("installId") installId: String,
        @Body request: McpInstallToggleRequestDto,
    ): Response<McpInstallEnvelopeDto>

    @GET("/api/bots/{botId}")
    suspend fun getBotDetail(
        @Path("botId") botId: String,
    ): Response<BotDetailResponseDto>

    @PATCH("/api/bots/{botId}")
    suspend fun patchBot(
        @Path("botId") botId: String,
        @Body request: PatchBotRequestDto,
    ): Response<PatchBotResponseDto>

    @DELETE("/api/bots/{botId}")
    suspend fun deleteBot(
        @Path("botId") botId: String,
    ): Response<DeleteBotResponseDto>

    @GET("/api/schedules/calendar")
    suspend fun getScheduleCalendar(
        @Query("tzOffsetMinutes") tzOffsetMinutes: Int = 540,
        @Query("upcomingLimit") upcomingLimit: Int = 25,
    ): Response<ScheduleCalendarResponseDto>

    @POST("/api/schedules/parse")
    suspend fun parseSchedule(
        @Body request: ParseScheduleRequestDto,
    ): Response<ParseScheduleResponseDto>

    @POST("/api/schedules/preview")
    suspend fun previewSchedule(
        @Body request: SchedulePreviewRequestDto,
    ): Response<SchedulePreviewResponseDto>

    @POST("/api/bots/{botId}/routines")
    suspend fun createBotRoutine(
        @Path("botId") botId: String,
        @Body request: CreateBotRoutineRequestDto,
    ): Response<CreateBotRoutineResponseDto>

    @PATCH("/api/bots/{botId}/routines/{routineId}")
    suspend fun patchBotRoutine(
        @Path("botId") botId: String,
        @Path("routineId") routineId: String,
        @Body request: PatchBotRoutineRequestDto,
    ): Response<PatchBotRoutineResponseDto>

    @DELETE("/api/bots/{botId}/routines/{routineId}")
    suspend fun deleteBotRoutine(
        @Path("botId") botId: String,
        @Path("routineId") routineId: String,
    ): Response<DeleteBotRoutineResponseDto>

    @POST("/api/bots/{botId}/routines/{routineId}/run")
    suspend fun runBotRoutine(
        @Path("botId") botId: String,
        @Path("routineId") routineId: String,
        @Body request: RunBotRoutineRequestDto = RunBotRoutineRequestDto(),
    ): Response<RunBotRoutineResponseDto>

    @GET("/api/bots/{botId}/browser/screenshots/{artifactId}")
    suspend fun getBotBrowserScreenshot(
        @Path("botId") botId: String,
        @Path("artifactId") artifactId: String,
    ): Response<ResponseBody>

    @POST("/api/bots/{botId}/browser/wall/resolve")
    suspend fun resolveBotBrowserWall(
        @Path("botId") botId: String,
        @Body request: ResolveBrowserWallRequestDto,
    ): Response<ResolveBrowserWallResponseDto>

    @GET("/api/bots/workflows")
    suspend fun getWorkflowRuns(
        @Query("botId") botId: String? = null,
        @Query("status") status: String? = null,
        @Query("limit") limit: Int? = null,
        @Query("includeDelegation") includeDelegation: Int = 1,
    ): Response<WorkflowRunsResponseDto>

    @GET("/api/bots/{botId}/workflows")
    suspend fun getBotWorkflowDefinitions(
        @Path("botId") botId: String,
    ): Response<WorkflowDefinitionsResponseDto>

    @GET("/api/bots/workflows/{runId}/steps")
    suspend fun getWorkflowRunSteps(
        @Path("runId") runId: String,
        @Query("includeDelegation") includeDelegation: Int = 1,
    ): Response<WorkflowRunStepsResponseDto>

    @POST("/api/bots/workflows/{runId}/handoffs/{handoffId}/complete")
    suspend fun completeWorkflowHandoff(
        @Path("runId") runId: String,
        @Path("handoffId") handoffId: String,
        @Body request: CompleteWorkflowHandoffRequestDto,
        @Query("includeDelegation") includeDelegation: Int = 1,
    ): Response<CompleteWorkflowHandoffResponseDto>

    @GET("/api/connectors")
    suspend fun getConnectors(): Response<ConnectorsResponseDto>

    @GET("/api/bots/templates")
    suspend fun getBotTemplates(
        @Query("botId") botId: String? = null,
    ): Response<BotTemplatesResponseDto>

    @GET("/api/sessions/resumable")
    suspend fun getResumableSessions(): Response<ResumableSessionsResponseDto>

    @POST("/api/sessions/{id}/resume-recovery")
    suspend fun resumeSessionRecovery(
        @Path("id") sessionId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<ResumeRecoveryResponseDto>

    @GET("/api/mcp/preview")
    suspend fun getMcpPreview(
        @Query("projectId") projectId: String? = null,
        @Query("botId") botId: String? = null,
    ): Response<McpPreviewResponseDto>

    @GET("/api/bots/{botId}/integrations")
    suspend fun getBotIntegrations(
        @Path("botId") botId: String,
    ): Response<BotIntegrationsResponseDto>

    @GET("/api/automations")
    suspend fun getAutomations(
        @Query("projectId") projectId: String? = null,
        @Query("botId") botId: String? = null,
        @Query("limit") limit: Int? = null,
    ): Response<JsonElement>

    @GET("/api/qa/nodes")
    suspend fun getQaNodes(): Response<QaNodesResponseDto>

    @GET("/api/bots/health-summary")
    suspend fun getBotSkillHealthSummary(
        @Query("days") days: Int = 7,
    ): Response<BotSkillHealthSummaryDto>

    @GET("/api/oncall/repro-runs")
    suspend fun getOncallReproRuns(
        @Query("limit") limit: Int = 50,
    ): Response<OncallReproRunsResponseDto>

    @POST("/api/oncall/repro-plan")
    suspend fun createOncallReproPlan(
        @Body request: CreateOncallReproPlanRequestDto,
    ): Response<OncallReproPlanEnvelopeDto>

    @GET("/api/bots/hill-climb-runs")
    suspend fun getHillClimbRuns(
        @Query("limit") limit: Int = 50,
    ): Response<HillClimbRunsResponseDto>

    @GET("/api/settings")
    suspend fun getSettings(): Response<DeskSettingsDto>

    @PATCH("/api/settings")
    suspend fun patchSettings(
        @Body body: JsonObject,
    ): Response<DeskSettingsDto>

    @GET("/api/provider-accounts")
    suspend fun getProviderAccounts(): Response<ProviderAccountsResponseDto>

    @GET("/api/updates")
    suspend fun getServerUpdates(
        @Query("refresh") refresh: Int? = null,
    ): Response<ServerUpdateStatusDto>

    @POST("/api/updates/install")
    suspend fun installServerUpdate(
        @Body request: ServerUpdateInstallRequestDto = ServerUpdateInstallRequestDto(),
    ): Response<ServerUpdateStatusDto>

    @POST("/api/updates/restart")
    suspend fun restartServerUpdate(
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<ServerUpdateStatusDto>

    @POST("/api/updates/rollback")
    suspend fun rollbackServerUpdate(
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<ServerUpdateStatusDto>

    @GET("/api/setup/status")
    suspend fun getSetupStatus(
        @Query("refresh") refresh: Int? = null,
    ): Response<SetupStatusResponseDto>

    @GET("/api/providers/{providerId}/update")
    suspend fun getProviderCliUpdate(
        @Path("providerId") providerId: String,
    ): Response<ProviderCliUpdateStatusDto>

    @POST("/api/providers/{providerId}/update")
    suspend fun triggerProviderCliUpdate(
        @Path("providerId") providerId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<ProviderCliUpdateStatusDto>

    @POST("/api/sessions/{sessionId}/side-chat")
    suspend fun createSideChat(
        @Path("sessionId") sessionId: String,
        @Body body: com.agentflow.mobile.core.network.dto.SideChatRequestDto,
    ): Response<com.agentflow.mobile.core.network.dto.SideChatResponseDto>
}
