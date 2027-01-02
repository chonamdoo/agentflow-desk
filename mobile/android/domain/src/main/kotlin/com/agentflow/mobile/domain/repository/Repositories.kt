package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.BotAutomationSummary
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotIntegrationSummary
import com.agentflow.mobile.core.model.ParsedScheduleDraft
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.SchedulePreviewRequest
import com.agentflow.mobile.core.model.SchedulePreviewResult
import com.agentflow.mobile.core.model.RoutineWriteSpec
import com.agentflow.mobile.core.model.ScheduleCalendarSnapshot
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.AfActionAnswer
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.HostUpdatesOverview
import com.agentflow.mobile.core.model.ProviderCliToolStatus
import com.agentflow.mobile.core.model.ServerDeskUpdateStatus
import com.agentflow.mobile.core.model.DeviceOverview
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.EvidenceImage
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.McpPreviewServer
import com.agentflow.mobile.core.model.CompletionCheckUsage
import com.agentflow.mobile.core.model.ComposerDirectoryItem
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ComposerUsage
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.SubscriptionLimit
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostResumeResult
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.OwnerRotationEdit
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.SubagentStopResult
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QaArtifact
import com.agentflow.mobile.core.model.QaAttempt
import com.agentflow.mobile.core.model.QaNode
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaRequest
import com.agentflow.mobile.core.model.QaResumeAnchor
import com.agentflow.mobile.core.model.ResumableSession
import com.agentflow.mobile.core.model.ResumeRecoveryResult
import com.agentflow.mobile.core.model.RoomCardActionKind
import com.agentflow.mobile.core.model.RoomCardCommitResult
import com.agentflow.mobile.core.model.RoomMessagesPage
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.BotSkillHealthSummary
import com.agentflow.mobile.core.model.CreateOncallReproPlanDraft
import com.agentflow.mobile.core.model.HillClimbRunsReport
import com.agentflow.mobile.core.model.OncallReproPlan
import com.agentflow.mobile.core.model.OncallReproRunsReport
import com.agentflow.mobile.core.model.ProviderFailoverPolicyData
import com.agentflow.mobile.core.model.WorkflowRunStepsDetail
import com.agentflow.mobile.core.model.WorkflowRunSummary
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.coroutines.flow.Flow
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.usecase.GenUiHold
import com.agentflow.mobile.domain.usecase.GenUiThread
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.flowOf
import com.agentflow.mobile.core.model.VpnTransportState

data class HostProfilesSnapshot(
    val profiles: List<HostProfile> = emptyList(),
    val activeProfile: HostProfile? = null,
    val isLoaded: Boolean = false,
)

interface HostConnectionRepository {
    val profiles: StateFlow<List<HostProfile>>
    val activeProfile: StateFlow<HostProfile?>
    val vpnState: StateFlow<VpnTransportState>
    val profilesLoaded: StateFlow<Boolean>
        get() = kotlinx.coroutines.flow.MutableStateFlow(true)
    val profilesSnapshot: StateFlow<HostProfilesSnapshot>?
        get() = null

    suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?)
    suspend fun switchActiveHost(profileId: String): HostProfile?
    suspend fun removeProfile(profileId: String)
    suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile>
    suspend fun probeHost(baseUrl: String, bearerToken: String? = null): HostProbeResult
    suspend fun activeBearerToken(): String?
    suspend fun signOutActiveDevice(): Result<Unit>
    suspend fun previewHost(baseUrl: String): HostPreview
}

enum class PairingFailureReason {
    HOST_NOT_FOUND,
    NOT_ON_TAILNET,
    TLS_FAILED,
    TIMED_OUT,
    CODE_REJECTED,
    TICKET_EXPIRED,
    CODE_MISMATCH,
    ENVIRONMENT_MISMATCH,
    RESPONSE_LOST,
    SERVER_REJECTED,
    OTHER,
}

/** [exchangeRequestSent] is true once `POST /api/auth/pair/exchange` may have reached the host, so the code must not be re-sent. */
class PairingFailedException(
    val reason: PairingFailureReason,
    message: String,
    val exchangeRequestSent: Boolean = false,
) : IllegalStateException(message)

class HostNotConnectedException : IllegalStateException("연결된 Nara 호스트가 없습니다")

class UnauthorizedSessionException(
    message: String = "기기 인증이 만료됐거나 해제됐습니다. 기기를 다시 연결해 주세요.",
) : IllegalStateException(message)

class AccessForbiddenException(
    val httpStatus: Int = 403,
    val errorCode: String? = null,
    override val message: String = "이 대화에 접근할 권한이 없습니다 (HTTP $httpStatus)",
) : IllegalStateException(message)

fun isForbiddenScopeCode(code: String?): Boolean = when (code?.trim()?.lowercase()) {
    "forbidden",
    "mobile_forbidden",
    "mobile_scope_denied",
    "mobile_readonly",
    "project_forbidden",
    "room_forbidden",
    "bot_forbidden",
    -> true
    else -> false
}

data class InboxDismissResult(
    val updated: Int,
    val skippedAfIds: List<String> = emptyList(),
)

interface DeskSnapshotRepository {
    suspend fun fetchSnapshot(): Result<DeskSnapshot>
    suspend fun fetchSnapshot(forceFresh: Boolean): Result<DeskSnapshot> = fetchSnapshot()
    suspend fun dismissInboxItems(ids: List<String>): Result<InboxDismissResult> =
        Result.failure(UnsupportedOperationException("알림 정리가 지원되지 않습니다"))
    suspend fun resolveInboxItem(id: String, status: String): Result<Unit> =
        Result.failure(UnsupportedOperationException("알림 처리를 지원하지 않습니다."))
}

interface ApprovalRepository {
    suspend fun resolveApproval(decision: ApprovalDecision): Result<ApprovalOutcome>
}

interface BotStreamRepository {
    fun observeBotStream(botId: String, runId: String? = null): Flow<AgUiStreamSignal>

    fun observeBotStream(thread: GenUiThread, runId: String?): Flow<AgUiStreamSignal> =
        observeBotStream(thread.botId, runId)
}

interface BotChatRepository {
    suspend fun loadMessages(botId: String, conversationId: String? = null): Result<BotChatThread>
    suspend fun loadModels(botId: String): Result<List<ChatModelOption>> = Result.success(emptyList())
    suspend fun sendMessage(botId: String, prompt: String, conversationId: String? = null, selection: ChatModelOption? = null): Result<BotChatSendResult>
    suspend fun sendMessage(
        botId: String,
        prompt: String,
        conversationId: String? = null,
        selection: ChatModelOption? = null,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
    ): Result<BotChatSendResult> = sendMessage(botId, prompt, conversationId, selection)
    suspend fun sendMessage(
        botId: String,
        prompt: String,
        conversationId: String? = null,
        selection: ChatModelOption? = null,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
        deepDrill: Boolean?,
    ): Result<BotChatSendResult> = sendMessage(botId, prompt, conversationId, selection, attachments)
    suspend fun stopConversation(
        botId: String,
        conversationId: String,
    ): Result<Unit>
    suspend fun loadMcpInstalls(): Result<List<com.agentflow.mobile.core.model.McpInstallSummary>> = Result.success(emptyList())
    suspend fun toggleBotMcpInstall(
        installId: String,
        botId: String,
        enabled: Boolean,
    ): Result<com.agentflow.mobile.core.model.McpInstallSummary>
    suspend fun loadMcpPreview(
        projectId: String? = null,
        botId: String? = null,
    ): Result<List<McpPreviewServer>> = Result.success(emptyList())
}

/** What the host wants signed: a single-use challenge (60 s) bound to this device and a subject (ticket or E-Stop epoch). */
data class BiometricChallenge(val id: String, val signingPayload: String)

/** One biometric prompt that signs `payload` (the host's `signingPayload`) with the hardware-bound key. */
class BiometricSignRequest(val title: String, val subtitle: String, val payload: String)

interface BiometricSigner {
    /** Base64 DER ECDSA signature. Fails when the prompt is cancelled or the key is missing or invalidated; nothing is signed then. */
    suspend fun sign(request: BiometricSignRequest): Result<String>
}

/** The phone's biometric-bound signing key; the private half never leaves the secure hardware. */
interface BiometricKeyProvider {
    /** Base64 X.509 SPKI of the key, creating it if needed; null when this phone cannot make one (no strong biometric enrolled). */
    fun publicKeyBase64(): String?
}

interface BiometricKeyRepository {
    /** Creates the key, proves it with one biometric prompt, and registers it with the paired host. */
    suspend fun register(): Result<Unit>
}

interface EstopRepository {
    suspend fun engage(reason: String): Result<EstopState>

    /** Release step 1: the host's challenge for this device and the current E-Stop epoch. */
    suspend fun requestReleaseChallenge(): Result<BiometricChallenge>

    /** Release step 2: with the challenge signed by the biometric-bound key. */
    suspend fun release(challengeId: String, signature: String, reason: String): Result<EstopState>
}

interface EvidenceRepository {
    suspend fun loadEvidence(target: EvidenceTarget): Result<EvidenceDetail>
}

interface AfActionRepository {
    /** Sends the ledger's own action by index; the server derives argv from its projection. */
    suspend fun act(target: EvidenceTarget, action: AfActionRef, answer: AfActionAnswer): Result<ApprovalOutcome>
}

interface UsageRepository {
    fun subscriptionLimits(host: HostProfile): Flow<Loadable<List<SubscriptionLimit>?>>
    suspend fun sessionUsage(host: HostProfile, id: String): Result<ComposerUsage>
    suspend fun completionCheckUsage(host: HostProfile, id: String): Result<CompletionCheckUsage?>
    suspend fun composerDirectory(
        host: HostProfile,
        target: ComposerDirectoryTarget,
        skills: Boolean,
    ): Result<List<String>> = composerDirectoryItems(host, target, skills, provider = null)
        .map { items -> items.map(ComposerDirectoryItem::name) }
    suspend fun composerDirectoryItems(
        host: HostProfile,
        target: ComposerDirectoryTarget,
        skills: Boolean,
        provider: String? = null,
        providerDirectory: ProviderDirectory = ProviderDirectory(),
    ): Result<List<ComposerDirectoryItem>>
    fun cachedComposerDirectory(
        host: HostProfile,
        target: ComposerDirectoryTarget,
        skills: Boolean,
    ): List<String>? = cachedComposerDirectoryItems(host, target, skills, provider = null)
        ?.map(ComposerDirectoryItem::name)
    fun cachedComposerDirectoryItems(
        host: HostProfile,
        target: ComposerDirectoryTarget,
        skills: Boolean,
        provider: String? = null,
        providerDirectory: ProviderDirectory = ProviderDirectory(),
    ): List<ComposerDirectoryItem>? = null
    suspend fun load(): Result<UsageSnapshot>
}

interface IncidentRepository {
    suspend fun load(): Result<IncidentOverview>
}

interface GenUiRepository {
    suspend fun loadBlocks(botId: String): Result<List<kotlinx.serialization.json.JsonObject>> =
        Result.success(emptyList())

    suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission>

    fun threadFor(botId: String): GenUiThread = GenUiThread(host = null, botId = botId)

    suspend fun loadBlocks(thread: GenUiThread): Result<List<kotlinx.serialization.json.JsonObject>> =
        loadBlocks(thread.botId)

    suspend fun submit(thread: GenUiThread, blockId: String, values: Map<String, String>): Result<GenUiSubmission> =
        submit(thread.botId, blockId, values)

    fun currentHold(thread: GenUiThread): GenUiHold = GenUiHold()

    fun observeHold(thread: GenUiThread): Flow<GenUiHold> = flowOf(GenUiHold())

    fun holdThread(thread: GenUiThread) {}

    fun holdBlock(thread: GenUiThread, blockId: String) {}
}

interface DeviceRepository {
    suspend fun load(): Result<DeviceOverview>

    /** Revokes this phone's own session on the host, then forgets the host profile locally. */
    suspend fun revokeCurrent(): Result<Unit>
}

data class PushQuietHours(
    val enabled: Boolean,
    val start: String,
    val end: String,
    val timezone: String,
)

interface PushRegistrationRepository {
    /** Registers an FCM token for this paired device. Returns whether the host can actually send pushes. */
    suspend fun registerFcmToken(
        token: String,
        quietHours: PushQuietHours? = null,
    ): Result<Boolean>

    suspend fun remove(): Result<Unit>
}

interface EvidenceImageRepository {
    /** Fetches the image bytes with the session bearer and checks them against the recorded sha256. */
    suspend fun load(visual: VisualEvidence): Result<EvidenceImage>
}

data class HomeInstructionReceipt(
    val status: String,
    val sessionId: String? = null,
)

enum class RecentSessionLogin { REQUIRED, EXPIRED }

class RecentProjectMaterial(val kind: String, val title: String, val excerpt: String = "")

interface QuickInstructionRepository {
    suspend fun recentProjectMaterial(host: HostProfile, projectId: String): Result<RecentProjectMaterial?> =
        Result.success(null)
    suspend fun recentSessionLogin(host: HostProfile, session: ProjectSessionSummary): Result<RecentSessionLogin?> =
        Result.success(null)
    suspend fun resolveSession(): Result<ProjectSessionSummary>
    suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail>
    suspend fun loadModels(sessionId: String): Result<List<ChatModelOption>> = Result.success(emptyList())
    suspend fun send(
        sessionId: String?,
        text: String,
        selection: ChatModelOption? = null,
    ): Result<HomeInstructionReceipt>
    suspend fun send(
        sessionId: String?,
        text: String,
        selection: ChatModelOption? = null,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
    ): Result<HomeInstructionReceipt> = send(sessionId, text, selection)
    suspend fun sendHomeProjectRequest(
        input: com.agentflow.mobile.core.model.HomeProjectRequestInput,
    ): Result<com.agentflow.mobile.core.model.HomeProjectRequestResult>
    suspend fun confirmHomeProjectRequest(
        bindingId: String,
        input: com.agentflow.mobile.core.model.ConfirmHomeProjectRequestInput,
    ): Result<com.agentflow.mobile.core.model.HomeProjectRequestResult>
}

interface ProjectSessionRepository {
    suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail>
    suspend fun loadSessionAround(sessionId: String, itemId: String): Result<ProjectSessionDetail> = loadSession(sessionId)
    suspend fun loadEarlierTurns(
        sessionId: String,
        beforeTurnId: String? = null,
        turns: Int = 20,
    ): Result<ProjectSessionDetail> =
        Result.failure(UnsupportedOperationException("이전 턴 조회를 지원하지 않습니다"))
    suspend fun loadWorktreeConflicts(
        projectId: String,
        sessionId: String,
    ): Result<List<com.agentflow.mobile.core.model.WorktreeConflictNotice>> = Result.success(emptyList())
    suspend fun loadModels(sessionId: String): Result<List<ChatModelOption>> = Result.success(emptyList())
    suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption? = null): Result<String>
    suspend fun sendMessage(
        sessionId: String,
        text: String,
        selection: ChatModelOption? = null,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
    ): Result<String> = sendMessage(sessionId, text, selection)
    suspend fun sendMessage(
        sessionId: String,
        text: String,
        selection: ChatModelOption?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
        quoteRefs: List<com.agentflow.mobile.core.model.QuoteRef>,
        excludeMemoryIds: List<String>,
        clientMessageId: String?,
    ): Result<String>
    suspend fun deliverMessage(
        sessionId: String,
        text: String,
        selection: ChatModelOption?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
        quoteRefs: List<com.agentflow.mobile.core.model.QuoteRef>,
        excludeMemoryIds: List<String>,
        clientMessageId: String?,
    ): Result<SentMessage> =
        if (quoteRefs.isEmpty() && excludeMemoryIds.isEmpty() && clientMessageId == null) {
            sendMessage(sessionId, text, selection, attachments)
        } else {
            sendMessage(sessionId, text, selection, attachments, quoteRefs, excludeMemoryIds, clientMessageId)
        }.map { SentMessage(it, null) }
    suspend fun interruptSession(sessionId: String): Result<String>
    suspend fun sendQueuedMessageNow(sessionId: String, messageId: String): Result<Unit> =
        Result.failure(UnsupportedOperationException("대기 말 즉시 전송이 지원되지 않습니다"))
    suspend fun cancelQueuedMessage(sessionId: String, messageId: String): Result<Unit> =
        Result.failure(UnsupportedOperationException("대기 말 취소가 지원되지 않습니다"))
    suspend fun stopSubagent(
        sessionId: String,
        itemId: String,
        controlId: String,
    ): Result<SubagentStopResult>
    suspend fun createSideChat(
        parentSessionId: String,
        question: String,
    ): Result<ProjectSessionSummary> =
        Result.failure(UnsupportedOperationException("잠깐 물어보기가 지원되지 않습니다"))
}

interface NotificationReadStore {
    val lastReadEpochMs: StateFlow<Long>
    fun markAllRead(nowEpochMs: Long)
}

interface HostModeRepository {
    suspend fun fetchStatus(): Result<HostStatus>
    suspend fun resume(): Result<HostResumeResult>
}

interface QaRepository {
    suspend fun listRequests(projectId: String? = null, afRun: String? = null): Result<List<QaRequest>>
    suspend fun getRequest(requestId: String): Result<QaRequest>
    suspend fun approveRequest(requestId: String, expectedPayloadSha256: String): Result<QaRequest>
    suspend fun discardRequest(requestId: String): Result<QaRequest>
    suspend fun cancelAttempt(requestId: String, platform: QaPlatform, attempt: Int): Result<QaAttempt>
    suspend fun rerunPlatform(requestId: String, platform: QaPlatform): Result<QaAttempt>
    suspend fun downloadArtifact(
        requestId: String,
        platform: QaPlatform,
        attempt: Int,
        artifact: QaArtifact,
    ): Result<EvidenceImage>
    suspend fun listNodes(): Result<List<QaNode>> = Result.success(emptyList())
}

interface QaResumeStore {
    val current: StateFlow<QaResumeAnchor?>
    fun save(anchor: QaResumeAnchor)
    fun clear()
}

interface BotBrowserRepository {
    suspend fun loadScreenshot(botId: String, artifactId: String): Result<ByteArray>
    suspend fun resolveWall(botId: String, action: String, runId: String? = null): Result<Unit>
}

interface BotOperationsRepository {
    suspend fun loadBotDetail(botId: String): Result<BotDetailSummary>
    suspend fun toggleBotPaused(botId: String, paused: Boolean): Result<BotSummary>
    suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean): Result<BotRoutineSummary>
    suspend fun completeWorkflowHandoff(
        runId: String,
        handoffId: String,
        approved: Boolean,
        reason: String? = null,
    ): Result<WorkflowRunSummary>
    suspend fun loadWorkflowRunSteps(runId: String): Result<WorkflowRunStepsDetail> =
        Result.failure(UnsupportedOperationException("loadWorkflowRunSteps not supported"))
    suspend fun loadTemplates(): Result<Pair<List<BotTemplateCategory>, List<BotTemplateSummary>>>
    suspend fun loadConnectors(): Result<List<ConnectorHealthSummary>>
    suspend fun loadBotIntegrations(botId: String): Result<List<BotIntegrationSummary>> =
        Result.success(emptyList())
    suspend fun loadBotAutomations(botId: String): Result<List<BotAutomationSummary>> =
        Result.success(emptyList())
    suspend fun deleteBot(botId: String): Result<Unit>
    suspend fun loadScheduleCalendar(tzOffsetMinutes: Int = 540): Result<ScheduleCalendarSnapshot>
    suspend fun parseNaturalLanguageSchedule(
        text: String,
        tzOffsetMinutes: Int = 540,
    ): Result<ParsedScheduleDraft>
    suspend fun previewSchedule(
        request: SchedulePreviewRequest,
    ): Result<SchedulePreviewResult> =
        Result.failure(UnsupportedOperationException("previewSchedule not supported"))
    suspend fun createRoutine(botId: String, spec: RoutineWriteSpec): Result<BotRoutineSummary>
    suspend fun updateRoutine(
        botId: String,
        routineId: String,
        spec: RoutineWriteSpec,
    ): Result<BotRoutineSummary>
    suspend fun deleteRoutine(botId: String, routineId: String): Result<Unit>
    suspend fun runRoutineNow(botId: String, routineId: String): Result<String>
    suspend fun setBotExecutionMode(botId: String, executionMode: String): Result<BotSummary>
}

interface SessionRecoveryRepository {
    suspend fun loadResumableSessions(): Result<List<ResumableSession>>
    suspend fun resumeSession(sessionId: String): Result<ResumeRecoveryResult>
}

interface DeskRealtimeRepository {
    fun observeEvents(): Flow<DeskRealtimeEvent>
    fun observePersonalEvents(): Flow<DeskRealtimeEvent> = observeEvents()
    fun observeSessionEvents(): Flow<DeskRealtimeEvent> = observeEvents()
}

interface RoomRepository {
    suspend fun checkHeldExecution(context: RoomDeliveryContext, id: String, resumeToken: String?): Result<HeldExecutionState>

    suspend fun listRooms(): Result<List<RoomSummary>>
    suspend fun getRoom(roomId: String): Result<RoomSummary>
    suspend fun listRoomMessagesPage(
        roomId: String,
        beforeSeq: String? = null,
        limit: Int = DEFAULT_ROOM_MESSAGES_PAGE_SIZE,
    ): Result<RoomMessagesPage>
    suspend fun createRoom(
        name: String,
        botIds: List<String>,
        mode: String = "coordinator",
        maxHops: Int? = null,
        coordinatorBotId: String? = null,
        starterPrompt: String? = null,
    ): Result<RoomSummary>
    suspend fun updateRoom(
        roomId: String,
        name: String? = null,
        botIds: List<String>? = null,
        mode: String? = null,
        maxHops: Int? = null,
        coordinatorBotId: String? = null,
    ): Result<RoomSummary>
    suspend fun updateRoom(
        roomId: String,
        name: String? = null,
        botIds: List<String>? = null,
        mode: String? = null,
        maxHops: Int? = null,
        coordinatorBotId: String? = null,
        turnSeq: Int?,
    ): Result<RoomSummary> = updateRoom(roomId, name, botIds, mode, maxHops, coordinatorBotId)
    suspend fun openThread(roomId: String): Result<RoomThreadSnapshot>
    fun isCurrentDelivery(context: RoomDeliveryContext): Boolean
    suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult>
    suspend fun retry(context: RoomDeliveryContext, pending: PendingRoomDelivery): Result<RoomSendResult>
    suspend fun resumePendingDelivery(
        context: RoomDeliveryContext,
        pending: PendingRoomDelivery,
        resumeToken: String,
    ): Result<RoomSendResult> = Result.failure(UnsupportedOperationException("resumePendingDelivery not implemented"))
    suspend fun discard(context: RoomDeliveryContext, pending: PendingRoomDelivery): Result<Unit>
    suspend fun stopRoom(
        roomId: String,
        reason: String? = null,
    ): Result<RoomSummary>
    suspend fun stopRoom(
        roomId: String,
        reason: String? = null,
        botId: String?,
    ): Result<RoomSummary>
    suspend fun commitRoomCard(
        roomId: String,
        cardId: String,
        actionKind: RoomCardActionKind,
        optionId: String? = null,
        params: Map<String, String>? = null,
    ): Result<RoomCardCommitResult>
    fun observeRealtimeEvents(): Flow<DeskRealtimeEvent>

    companion object {
        const val DEFAULT_ROOM_MESSAGES_PAGE_SIZE: Int = 40
    }
}

enum class HealthStudioFailureKind {
    CAPABILITY_UNAVAILABLE,
    FORBIDDEN,
    BOOT_HOLD,
    VALIDATION,
    SERVER_OR_NETWORK,
}

class HealthStudioException(
    val kind: HealthStudioFailureKind,
    val code: String? = null,
    val httpStatus: Int? = null,
    override val message: String,
) : IllegalStateException(message)

interface HealthStudioRepository {
    suspend fun fetchBotSkillHealthSummary(days: Int = 7): Result<BotSkillHealthSummary>
    suspend fun fetchOncallReproRuns(limit: Int = 50): Result<OncallReproRunsReport>
    suspend fun createOncallReproPlan(draft: CreateOncallReproPlanDraft): Result<OncallReproPlan>
    suspend fun fetchHillClimbRuns(limit: Int = 50): Result<HillClimbRunsReport>
}

interface AccountFailoverRepository {
    suspend fun load(): Result<AccountFailoverSnapshot>
    suspend fun patchPolicy(
        provider: ProviderId,
        edit: OwnerRotationEdit,
    ): Result<ImmutableMap<ProviderId, ProviderFailoverPolicyData>>
}

interface UpdatesRepository {
    suspend fun loadOverview(refresh: Boolean = false): Result<HostUpdatesOverview>
    suspend fun installServerUpdate(
        version: String? = null,
        restart: Boolean? = null,
    ): Result<ServerDeskUpdateStatus>
    suspend fun restartServerUpdate(): Result<ServerDeskUpdateStatus>
    suspend fun rollbackServerUpdate(): Result<ServerDeskUpdateStatus>
    suspend fun triggerProviderCliUpdate(provider: ProviderId): Result<ProviderCliToolStatus>
}
