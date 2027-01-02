package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.core.network.dto.ProjectMaterialKindsDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import org.junit.rules.TemporaryFolder
import com.agentflow.mobile.core.network.dto.AfActRequestDto
import com.agentflow.mobile.core.network.dto.ArtifactResponseDto
import com.agentflow.mobile.core.network.dto.SessionFlowResponseDto
import com.agentflow.mobile.core.network.dto.SessionScheduleActionRequestDto
import com.agentflow.mobile.core.network.dto.SessionScheduleConfirmDraftRequestDto
import com.agentflow.mobile.core.network.dto.SessionSchedulesResponseDto
import com.agentflow.mobile.core.network.dto.RoomMessagesPageResponseDto
import com.agentflow.mobile.core.network.dto.RoomsResponseDto
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.DiffResultDto
import com.agentflow.mobile.core.network.dto.DismissInboxRequestDto
import com.agentflow.mobile.core.network.dto.DismissInboxResponseDto
import com.agentflow.mobile.core.network.dto.HarnessRunProgressDto
import com.agentflow.mobile.core.network.dto.QaEvidenceListDto
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageResponseDto
import com.agentflow.mobile.core.network.dto.HomeProjectRequestDto
import com.agentflow.mobile.core.network.dto.ConfirmHomeProjectRequestDto
import com.agentflow.mobile.core.network.dto.HomeProjectRequestResponseDto
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionQueueResponseDto
import com.agentflow.mobile.core.network.dto.SessionWindowResponseDto
import com.agentflow.mobile.core.network.dto.CommitRoomCardRequestDto
import com.agentflow.mobile.core.network.dto.SendRoomMessageRequestDto
import com.agentflow.mobile.core.network.dto.StopRoomRequestDto
import com.agentflow.mobile.core.network.dto.StopSubagentRequestDto
import com.agentflow.mobile.core.network.dto.StopSubagentResponseDto
import com.agentflow.mobile.core.network.dto.SessionUsageDto
import com.agentflow.mobile.core.network.dto.UsageReportDto
import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.BudgetsDto
import com.agentflow.mobile.core.network.dto.IncidentsOverviewDto
import com.agentflow.mobile.core.network.dto.SignOutResponseDto
import com.agentflow.mobile.core.network.dto.AfOperationRequestDto
import com.agentflow.mobile.core.network.dto.AfOperationResponseDto
import com.agentflow.mobile.core.network.dto.AuthStatusDto
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.CancelStoppedRunRequestDto
import com.agentflow.mobile.core.network.dto.BotGenUiBlocksResponseDto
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
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffRequestDto
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffResponseDto
import com.agentflow.mobile.core.network.dto.ComposerFolderFilesDto
import com.agentflow.mobile.core.network.dto.ComposerSlashCommandDto
import com.agentflow.mobile.core.network.dto.ConnectorsResponseDto
import com.agentflow.mobile.core.network.dto.CreateRoomRequestDto
import com.agentflow.mobile.core.network.dto.DeleteBotResponseDto
import com.agentflow.mobile.core.network.dto.EstopRequestDto
import com.agentflow.mobile.core.network.dto.EstopResponseDto
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.IssueBotTicketRequestDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketResponseDto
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
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallRequestDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallResponseDto
import com.agentflow.mobile.core.network.dto.ResolveInboxRequestDto
import com.agentflow.mobile.core.network.dto.SignedActionTicketDto
import com.agentflow.mobile.core.network.dto.SignedTicketDispatchRequestDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.dto.TicketDispatchResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowDefinitionsResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowRunStepsResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowRunsResponseDto
import com.agentflow.mobile.core.network.dto.BiometricChallengeRequestDto
import com.agentflow.mobile.core.network.dto.BiometricChallengeResponseDto
import com.agentflow.mobile.core.network.dto.EstopReleaseChallengeResponseDto
import com.agentflow.mobile.core.network.dto.GenUiSubmitRequestDto
import com.agentflow.mobile.core.network.dto.GenUiSubmitResponseDto
import com.agentflow.mobile.core.network.dto.MobileDevicesResponseDto
import com.agentflow.mobile.core.network.dto.OrchestratorSessionResponseDto
import com.agentflow.mobile.core.network.dto.PushTokenRemovedDto
import com.agentflow.mobile.core.network.dto.PushTokenRequestDto
import com.agentflow.mobile.core.network.dto.PushTokenResponseDto
import com.agentflow.mobile.core.network.dto.RevokeDeviceResponseDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.ProviderCliUpdateStatusDto
import com.agentflow.mobile.core.network.dto.ServerUpdateInstallRequestDto
import com.agentflow.mobile.core.network.dto.ServerUpdateStatusDto
import com.agentflow.mobile.core.network.dto.SetupStatusResponseDto
import com.agentflow.mobile.core.network.dto.HostResumeResponseDto
import com.agentflow.mobile.core.network.dto.HostStatusDto
import com.agentflow.mobile.core.network.dto.McpInstallEnvelopeDto
import com.agentflow.mobile.core.network.dto.McpInstallToggleRequestDto
import com.agentflow.mobile.core.network.dto.McpInstallsResponseDto
import com.agentflow.mobile.core.network.dto.McpPreviewResponseDto
import com.agentflow.mobile.core.network.dto.QaApproveRequestDto
import com.agentflow.mobile.core.network.dto.QaAttemptDto
import com.agentflow.mobile.core.network.dto.BotSkillHealthSummaryDto
import com.agentflow.mobile.core.network.dto.CreateOncallReproPlanRequestDto
import com.agentflow.mobile.core.network.dto.DeskSettingsDto
import com.agentflow.mobile.core.network.dto.HillClimbRunsResponseDto
import com.agentflow.mobile.core.network.dto.OncallReproPlanEnvelopeDto
import com.agentflow.mobile.core.network.dto.OncallReproRunsResponseDto
import com.agentflow.mobile.core.network.dto.ContextHandoffRequestDto
import com.agentflow.mobile.core.network.dto.ContextHandoffResponseDto
import com.agentflow.mobile.core.network.dto.ProviderAccountsResponseDto
import com.agentflow.mobile.core.network.dto.QaNodesResponseDto
import com.agentflow.mobile.core.network.dto.QaRequestDto
import com.agentflow.mobile.core.network.dto.QaRequestsResponseDto
import com.agentflow.mobile.core.network.dto.ResumableSessionsResponseDto
import com.agentflow.mobile.core.network.dto.ResumeRecoveryResponseDto
import com.agentflow.mobile.core.network.dto.SessionAgentsResponseDto
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import okhttp3.ResponseBody
import com.agentflow.mobile.core.network.dto.BiometricKeyRequestDto
import retrofit2.Response

/** Every endpoint answers a harmless default or fails loudly; each test overrides only what its path touches. */
open class StubApiService : AgentFlowApiService {
    override suspend fun getRecentProjectMaterialKind(projectId: String, binding: HostBinding): Response<ProjectMaterialKindsDto> = unused()
    override suspend fun getAuthStatus(): Response<AuthStatusDto> = Response.success(AuthStatusDto())
    override suspend fun getSnapshot(): Response<SnapshotResponseDto> = Response.success(SnapshotResponseDto())
    override suspend fun getSnapshotIfNoneMatch(ifNoneMatch: String): Response<SnapshotResponseDto> = getSnapshot()
    override suspend fun getBots(): Response<BotsListResponseDto> = Response.success(BotsListResponseDto())
    override suspend fun getBotsStatus(): Response<BotsStatusDto> = Response.success(BotsStatusDto())
    override suspend fun getBotApprovals(): Response<BotApprovalsResponseDto> =
        Response.success(BotApprovalsResponseDto(approvals = emptyList()))
    override suspend fun cancelStoppedRun(request: CancelStoppedRunRequestDto): Response<TicketDispatchResponseDto> =
        unused()
    override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
        Response.success(IssueBotTicketResponseDto(ticket = null))
    override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> =
        Response.success(TicketDispatchResponseDto(dispatched = false))
    override suspend fun setBotEstop(request: EstopRequestDto): Response<EstopResponseDto> =
        Response.success(EstopResponseDto())
    override suspend fun resolveInboxItem(id: String, request: ResolveInboxRequestDto): Response<Unit> =
        Response.success(Unit)
    override suspend fun dismissInboxItems(request: DismissInboxRequestDto): Response<DismissInboxResponseDto> = unused()
    override suspend fun invokeAfOp(op: String, request: AfOperationRequestDto): Response<AfOperationResponseDto> =
        Response.success(AfOperationResponseDto())
    // Paths under test must not reach these endpoints; fail loudly if they do.
    override suspend fun actOnRun(request: AfActRequestDto): Response<AfOperationResponseDto> = unused()
    override suspend fun getRooms(): Response<RoomsResponseDto> = unused()
    override suspend fun createRoom(request: CreateRoomRequestDto): Response<JsonObject> = unused()
    override suspend fun getRoom(roomId: String, binding: HostBinding): Response<JsonObject> = unused()
    override suspend fun getRoomReplyProgress(roomId: String, chainId: String, binding: HostBinding): Response<JsonObject> = unused()
    override suspend fun getRoomMessagesPage(
        roomId: String,
        limit: Int,
        beforeSeq: String?,
    ): Response<RoomMessagesPageResponseDto> = unused()
    override suspend fun updateRoom(roomId: String, request: PatchRoomRequestDto): Response<JsonObject> = unused()
    override suspend fun roomDeliveryStatus(roomId: String, request: Map<String, String>, binding: HostBinding): Response<JsonObject> = unused()
    override suspend fun resumeRoomDelivery(roomId: String, request: Map<String, String>, binding: HostBinding): Response<JsonObject> = unused()
    override suspend fun sendRoomMessage(roomId: String, request: SendRoomMessageRequestDto, binding: HostBinding): Response<JsonObject> = unused()
    override suspend fun stopRoom(roomId: String, request: StopRoomRequestDto): Response<JsonObject> = unused()
    override suspend fun haltRoom(roomId: String, request: StopRoomRequestDto): Response<JsonObject> = unused()
    override suspend fun commitRoomCard(roomId: String, cardId: String, request: CommitRoomCardRequestDto): Response<JsonObject> = unused()
    override suspend fun getSessionDiff(
        sessionId: String,
        request: DiffRequestDto,
        host: HostBinding?,
    ): Response<DiffResultDto> = unused()
    override suspend fun getHarnessProgress(runId: String): Response<HarnessRunProgressDto> = unused()
    override suspend fun getQaEvidence(runId: String): Response<QaEvidenceListDto> = unused()
    override suspend fun getRecentSessionTurn(sessionId: String, binding: HostBinding): Response<SessionDetailResponseDto> = unused()
    override suspend fun getSessionWindow(sessionId: String, itemId: String): Response<SessionWindowResponseDto> = unused()
    override suspend fun getSessionEarlierTurns(
        sessionId: String,
        turns: Int,
        beforeTurnId: String?,
        countEarlier: Boolean,
    ): Response<SessionWindowResponseDto> = unused()
    override suspend fun getSessionEarlierTurnsIfNoneMatch(
        sessionId: String,
        ifNoneMatch: String,
        turns: Int,
        beforeTurnId: String?,
        countEarlier: Boolean,
    ): Response<SessionWindowResponseDto> = unused()
    override suspend fun getSessionQueue(sessionId: String): Response<SessionQueueResponseDto> = Response.success(SessionQueueResponseDto())
    override suspend fun getSessionDetail(sessionId: String): Response<SessionDetailResponseDto> = unused()
    override suspend fun getSessionDetailIfNoneMatch(sessionId: String, ifNoneMatch: String): Response<SessionDetailResponseDto> = unused()
    override suspend fun sendSessionMessage(sessionId: String, request: SendMessageRequestDto): Response<SendMessageResponseDto> = unused()
    override suspend fun interruptSession(sessionId: String, body: EmptyJsonBodyDto): Response<SendMessageResponseDto> = unused()
    override suspend fun sendQueuedMessageNow(sessionId: String, messageId: String, body: EmptyJsonBodyDto): Response<JsonObject> = unused()
    override suspend fun deleteQueuedMessage(sessionId: String, messageId: String): Response<JsonObject> = unused()
    override suspend fun stopSubagent(sessionId: String, request: StopSubagentRequestDto): Response<StopSubagentResponseDto> = unused()
    override suspend fun getOrchestratorSession(): Response<OrchestratorSessionResponseDto> = unused()
    override suspend fun sendOrchestratorMessage(request: SendMessageRequestDto): Response<SendMessageResponseDto> = unused()
    override suspend fun sendHomeProjectRequest(request: HomeProjectRequestDto): Response<HomeProjectRequestResponseDto> = unused()
    override suspend fun confirmHomeProjectRequest(bindingId: String, request: ConfirmHomeProjectRequestDto): Response<HomeProjectRequestResponseDto> = unused()
    override suspend fun getSessionUsage(id: String, binding: HostBinding): Response<SessionUsageDto> = unused()
    override suspend fun getCommands(provider: String?, binding: HostBinding): Response<List<ComposerSlashCommandDto>> = unused()
    override suspend fun getProjectCommands(id: String, provider: String?, binding: HostBinding): Response<List<ComposerSlashCommandDto>> = unused()
    override suspend fun getProjectFiles(id: String, binding: HostBinding): Response<ComposerFolderFilesDto> = unused()
    override suspend fun getSessionCommands(id: String, provider: String?, binding: HostBinding): Response<List<ComposerSlashCommandDto>> = unused()
    override suspend fun getSessionFiles(id: String, binding: HostBinding): Response<ComposerFolderFilesDto> = unused()
    override suspend fun getBotSkills(botId: String, binding: HostBinding): Response<BotPinnedSkillsDto> = unused()
    override suspend fun getUsageReport(from: String, to: String, tzOffsetMinutes: Int?): Response<UsageReportDto> = unused()
    override suspend fun getUsageLimits(binding: HostBinding?): Response<RateLimitsDto> = unused()
    override suspend fun getUsageBudgets(): Response<BudgetsDto> = unused()
    override suspend fun getIncidents(): Response<IncidentsOverviewDto> = unused()
    override suspend fun signOut(): Response<SignOutResponseDto> = unused()
    override suspend fun requestBiometricChallenge(request: BiometricChallengeRequestDto): Response<BiometricChallengeResponseDto> = unused()
    override suspend fun requestEstopReleaseChallenge(): Response<EstopReleaseChallengeResponseDto> = unused()
    override suspend fun getBotGenUiBlocks(botId: String, binding: HostBinding?): Response<BotGenUiBlocksResponseDto> =
        Response.success(BotGenUiBlocksResponseDto())
    override suspend fun submitGenUiBlock(botId: String, blockId: String, request: GenUiSubmitRequestDto, binding: HostBinding?): Response<GenUiSubmitResponseDto> = unused()
    override suspend fun getBotChatModels(botId: String): Response<ChatModelsResponseDto> = unused()
    override suspend fun getSessionChatModels(sessionId: String): Response<ChatModelsResponseDto> = unused()
    override suspend fun getBotMessages(botId: String, conversationId: String?, afterSeq: Int?, limit: Int?): Response<BotChatMessagesResponseDto> = unused()
    override suspend fun sendBotMessage(botId: String, request: BotChatSendRequestDto): Response<BotChatSendResponseDto> = unused()
    override suspend fun stopBotConversation(botId: String, conversationId: String, binding: HostBinding, body: EmptyJsonBodyDto): Response<BotConversationStopResponseDto> = unused()
    override suspend fun startBotRun(botId: String, request: BotRunPromptRequestDto): Response<BotRunPromptResponseDto> = unused()
    override suspend fun registerBiometricKey(request: BiometricKeyRequestDto): Response<Unit> = unused()
    override suspend fun getMobileDevices(): Response<MobileDevicesResponseDto> = unused()
    override suspend fun revokeCurrentDevice(): Response<RevokeDeviceResponseDto> = unused()
    override suspend fun registerPushToken(request: PushTokenRequestDto, binding: HostBinding?): Response<PushTokenResponseDto> = unused()
    override suspend fun removePushToken(binding: HostBinding?): Response<PushTokenRemovedDto> = unused()
    override suspend fun getQaEvidenceImage(evidenceId: String, artifactId: String?): Response<ResponseBody> = unused()
    override suspend fun getHostStatus(): Response<HostStatusDto> = unused()
    override suspend fun resumeHost(body: EmptyJsonBodyDto): Response<HostResumeResponseDto> = unused()
    override suspend fun getQaRequests(projectId: String?, afRun: String?): Response<QaRequestsResponseDto> = unused()
    override suspend fun getQaRequest(requestId: String): Response<QaRequestDto> = unused()
    override suspend fun approveQaRequest(requestId: String, request: QaApproveRequestDto): Response<QaRequestDto> = unused()
    override suspend fun discardQaRequest(requestId: String, body: EmptyJsonBodyDto): Response<QaRequestDto> = unused()
    override suspend fun cancelQaAttempt(requestId: String, platform: String, attempt: Int, body: EmptyJsonBodyDto): Response<QaAttemptDto> = unused()
    override suspend fun rerunQaPlatform(requestId: String, platform: String, body: EmptyJsonBodyDto): Response<QaAttemptDto> = unused()
    override suspend fun downloadQaArtifact(requestId: String, platform: String, attempt: Int, artifactId: String): Response<ResponseBody> = unused()
    override suspend fun getMcpInstalls(): Response<McpInstallsResponseDto> = unused()
    override suspend fun toggleMcpInstall(installId: String, request: McpInstallToggleRequestDto): Response<McpInstallEnvelopeDto> = unused()
    override suspend fun getBotDetail(botId: String): Response<BotDetailResponseDto> = unused()
    override suspend fun patchBot(botId: String, request: PatchBotRequestDto): Response<PatchBotResponseDto> = unused()
    override suspend fun deleteBot(botId: String): Response<DeleteBotResponseDto> = unused()
    override suspend fun getScheduleCalendar(tzOffsetMinutes: Int, upcomingLimit: Int): Response<ScheduleCalendarResponseDto> = unused()
    override suspend fun parseSchedule(request: ParseScheduleRequestDto): Response<ParseScheduleResponseDto> = unused()
    override suspend fun previewSchedule(request: SchedulePreviewRequestDto): Response<SchedulePreviewResponseDto> = unused()
    override suspend fun createBotRoutine(botId: String, request: CreateBotRoutineRequestDto): Response<CreateBotRoutineResponseDto> = unused()
    override suspend fun patchBotRoutine(botId: String, routineId: String, request: PatchBotRoutineRequestDto): Response<PatchBotRoutineResponseDto> = unused()
    override suspend fun deleteBotRoutine(botId: String, routineId: String): Response<DeleteBotRoutineResponseDto> = unused()
    override suspend fun runBotRoutine(botId: String, routineId: String, request: RunBotRoutineRequestDto): Response<RunBotRoutineResponseDto> = unused()
    override suspend fun getBotBrowserScreenshot(botId: String, artifactId: String): Response<ResponseBody> = unused()
    override suspend fun resolveBotBrowserWall(botId: String, request: ResolveBrowserWallRequestDto): Response<ResolveBrowserWallResponseDto> = unused()
    override suspend fun getWorkflowRuns(botId: String?, status: String?, limit: Int?, includeDelegation: Int): Response<WorkflowRunsResponseDto> = unused()
    override suspend fun getBotWorkflowDefinitions(botId: String): Response<WorkflowDefinitionsResponseDto> = unused()
    override suspend fun getWorkflowRunSteps(runId: String, includeDelegation: Int): Response<WorkflowRunStepsResponseDto> = unused()
    override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, request: CompleteWorkflowHandoffRequestDto, includeDelegation: Int): Response<CompleteWorkflowHandoffResponseDto> = unused()
    override suspend fun getConnectors(): Response<ConnectorsResponseDto> = unused()
    override suspend fun getBotTemplates(botId: String?): Response<BotTemplatesResponseDto> = unused()
    override suspend fun getResumableSessions(): Response<ResumableSessionsResponseDto> = unused()
    override suspend fun resumeSessionRecovery(sessionId: String, body: EmptyJsonBodyDto): Response<ResumeRecoveryResponseDto> = unused()
    override suspend fun getMcpPreview(projectId: String?, botId: String?): Response<McpPreviewResponseDto> = unused()
    override suspend fun getBotIntegrations(botId: String): Response<BotIntegrationsResponseDto> = unused()
    override suspend fun getAutomations(projectId: String?, botId: String?, limit: Int?): Response<JsonElement> = unused()
    override suspend fun getQaNodes(): Response<QaNodesResponseDto> = unused()
    override suspend fun getBotSkillHealthSummary(days: Int): Response<BotSkillHealthSummaryDto> = unused()
    override suspend fun getOncallReproRuns(limit: Int): Response<OncallReproRunsResponseDto> = unused()
    override suspend fun createOncallReproPlan(request: CreateOncallReproPlanRequestDto): Response<OncallReproPlanEnvelopeDto> = unused()
    override suspend fun getHillClimbRuns(limit: Int): Response<HillClimbRunsResponseDto> = unused()
    override suspend fun getSettings(): Response<DeskSettingsDto> = unused()
    override suspend fun patchSettings(body: JsonObject): Response<DeskSettingsDto> = unused()
    override suspend fun getProviderAccounts(): Response<ProviderAccountsResponseDto> = unused()
    override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> = unused()
    override suspend fun installServerUpdate(request: ServerUpdateInstallRequestDto): Response<ServerUpdateStatusDto> = unused()
    override suspend fun restartServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> = unused()
    override suspend fun rollbackServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> = unused()
    override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> = unused()
    override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> = unused()
    override suspend fun triggerProviderCliUpdate(providerId: String, body: EmptyJsonBodyDto): Response<ProviderCliUpdateStatusDto> = unused()
    override suspend fun createSideChat(
        sessionId: String,
        body: com.agentflow.mobile.core.network.dto.SideChatRequestDto,
    ): Response<com.agentflow.mobile.core.network.dto.SideChatResponseDto> = unused()
    override suspend fun getSessionFlow(host: HostBinding, sessionId: String): Response<SessionFlowResponseDto> = unused()
    override suspend fun getTurnArtifacts(
        host: HostBinding,
        sessionId: String,
        origin: String,
    ): Response<List<ArtifactResponseDto>> = unused()
    override suspend fun getArtifactContent(
        host: HostBinding,
        artifactId: String,
    ): Response<okhttp3.ResponseBody> = unused()
    override suspend fun getArtifactHtmlPreview(
        host: HostBinding,
        artifactId: String,
        view: String,
        sessionId: String,
        itemId: String,
    ): Response<JsonObject> = unused()
    override suspend fun getSessionSchedules(
        host: HostBinding,
        sessionId: String,
    ): Response<SessionSchedulesResponseDto> = unused()
    override suspend fun confirmSessionScheduleDraft(
        host: HostBinding,
        sessionId: String,
        draftId: String,
        request: SessionScheduleConfirmDraftRequestDto,
    ): Response<JsonObject> = unused()
    override suspend fun cancelSessionScheduleDraft(
        host: HostBinding,
        sessionId: String,
        draftId: String,
        request: SessionScheduleActionRequestDto,
    ): Response<JsonObject> = unused()
    override suspend fun pauseSessionSchedule(
        host: HostBinding,
        sessionId: String,
        scheduleId: String,
        request: SessionScheduleActionRequestDto,
    ): Response<JsonObject> = unused()
    override suspend fun resumeSessionSchedule(
        host: HostBinding,
        sessionId: String,
        scheduleId: String,
        request: SessionScheduleActionRequestDto,
    ): Response<JsonObject> = unused()
    override suspend fun runSessionScheduleNow(
        host: HostBinding,
        sessionId: String,
        scheduleId: String,
        request: SessionScheduleActionRequestDto,
    ): Response<JsonObject> = unused()
    override suspend fun deleteSessionSchedule(
        host: HostBinding,
        sessionId: String,
        scheduleId: String,
        request: SessionScheduleActionRequestDto,
    ): Response<JsonObject> = unused()
    override suspend fun getSessionAgents(
        host: HostBinding?,
        sessionId: String,
        scope: String,
        limit: Int,
        cursor: String?,
    ): Response<SessionAgentsResponseDto> = unused()
    override suspend fun contextHandoffSession(
        host: HostBinding?,
        sessionId: String,
        request: ContextHandoffRequestDto,
    ): Response<ContextHandoffResponseDto> = unused()

    private fun <T> unused(): T = throw UnsupportedOperationException("endpoint not used by this test")
}

internal suspend fun TemporaryFolder.roomRepository(
    host: HostConnectionRepository,
    api: AgentFlowApiService,
    realtime: DeskRealtimeRepository,
): RoomRepositoryImpl {
    val registry = ActiveHostRegistry()
    registry.update(host.activeProfile.value?.baseUrl, host.activeBearerToken())
    return RoomRepositoryImpl(host, api, realtime, registry, RoomOutbox(root, NetworkModule.provideJson()), SessionExpiry())
}

class FakeHostRepository(val removed: MutableList<String> = mutableListOf()) : com.agentflow.mobile.domain.repository.HostConnectionRepository {
    private val profile = com.agentflow.mobile.core.model.HostProfile(
        id = "pair-desk",
        displayName = "desk.tail9f.ts.net",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = com.agentflow.mobile.core.model.TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
    )
    override val profiles = kotlinx.coroutines.flow.MutableStateFlow(listOf(profile))
    override val activeProfile = kotlinx.coroutines.flow.MutableStateFlow<com.agentflow.mobile.core.model.HostProfile?>(profile)
    override val vpnState = kotlinx.coroutines.flow.MutableStateFlow(com.agentflow.mobile.core.model.VpnTransportState())
    override suspend fun saveAndActivateProfile(profile: com.agentflow.mobile.core.model.HostProfile, bearerToken: String?) = Unit
    override suspend fun switchActiveHost(profileId: String) = profile
    override suspend fun removeProfile(profileId: String) { removed += profileId }
    override suspend fun pairFromPayload(payload: com.agentflow.mobile.core.model.PairingPayload, deviceLabel: String) = Result.success(profile)
    override suspend fun probeHost(baseUrl: String, bearerToken: String?) = com.agentflow.mobile.core.model.HostProbeResult(reachable = true)
    override suspend fun activeBearerToken(): String = "cds_token"
    override suspend fun previewHost(baseUrl: String) = com.agentflow.mobile.core.model.HostPreview()
    override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
}

/** Records what was asked to be signed; answers with `result` instead of a real biometric prompt. */
class FakeSigner(private val result: Result<String> = Result.success("c2ln")) : com.agentflow.mobile.domain.repository.BiometricSigner {
    val payloads = mutableListOf<String>()
    val subtitles = mutableListOf<String>()
    override suspend fun sign(request: com.agentflow.mobile.domain.repository.BiometricSignRequest): Result<String> {
        payloads += request.payload
        subtitles += request.subtitle
        return result
    }
}
