package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive

@Immutable
@Serializable
data class BotSummary(
    val botId: String,
    val slug: String,
    val displayName: String,
    val role: String,
    val cardState: CardState,
    val characterState: BotCharacterState,
    val hueSlot: AgentHueSlot,
    val policyEpoch: Int,
    val activeRunId: String? = null,
    val activeRunSummary: String = "",
    val pendingApprovalCount: Int = 0,
    val sealedDeliverableCount: Int = 0,
    val avatarUrl: String? = null,
    val identitySeed: String = botId,
    val stateRaw: String = "",
    val browserCapability: BotBrowserCapabilityState = BotBrowserCapabilityState(),
    val executionMode: BotExecutionMode = BotExecutionMode.SINGLE_PASS,
    val provider: String? = null,
    val model: String? = null,
    val writeMode: String? = null,
    val projectId: String? = null,
    @kotlinx.serialization.Transient val hasServerSlug: Boolean = false,
) {
    val isPaused: Boolean
        get() = cardState == CardState.PAUSED || stateRaw.equals("paused", ignoreCase = true)

    val isTwoStageDeepExecution: Boolean
        get() = executionMode.isTwoStageDeepExecution
}

@Serializable
data class BotRunStepSummary(
    val stepId: String,
    val seq: Int,
    val kind: String,
    val state: String,
)

@Serializable
data class BotRunSummary(
    val runId: String,
    val botId: String,
    val domain: String,
    val state: BotRunState,
    val policyEpoch: Int,
    val tokenBudget: Int,
    val tokensUsed: Int,
    val steps: List<BotRunStepSummary> = emptyList(),
)

@Immutable
@Serializable
data class ActionDescriptor(
    val toolName: String,
    val actionClass: ActionClass,
    val target: String,
    val payloadSha256: String,
    val policyEpoch: Int,
    val reversible: Boolean,
    val tainted: Boolean,
    val afVerb: String? = null,
)

@Immutable
@Serializable
data class McpInstallSummary(
    val installId: String,
    val titleKo: String,
    val transport: String,
    val riskTier: String,
    val pinnedVersion: String,
    val enabled: Boolean,
    val targetBotIds: List<String> = emptyList(),
    val lastTestOk: Boolean? = null,
    val lastToolCount: Int? = null,
    val authKind: String = "none",
) {
    fun isAttached(botId: String): Boolean = enabled && botId in targetBotIds

    fun attachmentLabelKo(botId: String): String =
        if (isAttached(botId)) "연결됨" else "연결 안 됨"

    fun attachmentTone(botId: String): StatusTone =
        if (isAttached(botId)) StatusTone.DONE else StatusTone.IDLE

    fun botStatusDetailKo(botId: String): String = when {
        isAttached(botId) -> "$transport · $healthLabelKo"
        !enabled -> "$transport · 비활성"
        else -> "$transport · 이 봇에 연결 안 됨"
    }

    val healthLabelKo: String
        get() = when (lastTestOk) {
            true -> "정상 · ${lastToolCount ?: 0}도구"
            false -> "연결 오류"
            null -> "미점검"
        }

    val resolvedAuthKind: IntegrationAuthKind
        get() = IntegrationAuthKind.fromWire(authKind)
}

@Immutable
@Serializable
data class ApprovalAmount(
    val minor: Long,
    val currency: String,
    /** Built by the server (ko-KR), e.g. `₩420,000`. The phone never formats money itself. */
    val display: String,
)

/** What the server recorded and verified for an approval. `tool`, `target` and `amount` are present only if the creating code recorded them. */
@Immutable
@Serializable
data class ApprovalSummary(
    val tool: String? = null,
    val target: String? = null,
    val amount: ApprovalAmount? = null,
    val actionClass: ActionClass,
    val sha256: String,
    val epoch: Int,
    val botName: String,
    val createdAtEpochMs: Long,
)

@Immutable
@Serializable
data class SkillScriptFile(
    val relPath: String,
    val sha256: String,
    val bytes: Long,
)

@Immutable
@Serializable
data class SkillScriptApproval(
    val skillId: String,
    val skillName: String,
    val treeSha256: String,
    val files: ImmutableList<SkillScriptFile> = persistentListOf(),
    val keptUntil: String = "",
)

@Immutable
@Serializable
data class BotApprovalItem(
    val approvalId: String,
    val botId: String,
    val botDisplayName: String,
    val runId: String,
    val actionId: String,
    val descriptor: ActionDescriptor,
    val botProseNote: String,
    val createdAtEpochMs: Long,
    val expiresAtEpochMs: Long,
    val cardState: CardState = CardState.NEEDS_YOU,
    val cardId: String = "",
    val summary: ApprovalSummary? = null,
    val sendPreview: OutboundSendPreview? = null,
    val skillScript: SkillScriptApproval? = null,
    val stoppedRun: Boolean = false,
    val awaitingSend: Boolean = false,
)

@Serializable
enum class ExternalConnectorKind(
    val wire: String,
    val labelKo: String,
) {
    SLACK("slack", "Slack"),
    TELEGRAM("telegram", "Telegram"),
    DISCORD("discord", "Discord"),
    WHATSAPP("whatsapp", "WhatsApp"),
    GMAIL("gmail", "Gmail"),
    IMAP_SMTP("imap_smtp", "이메일"),
    X("x", "X"),
    THREADS("threads", "Threads"),
    LINKEDIN("linkedin", "LinkedIn");

    companion object {
        fun fromWire(raw: String?): ExternalConnectorKind {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: SLACK
        }
    }
}

@Serializable
enum class ExternalConnectorState(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    CONNECTED("connected", "연결됨", StatusTone.DONE),
    RECONNECTING("reconnecting", "다시 연결 중…", StatusTone.NEEDS),
    PAUSED("paused", "일시 멈춤", StatusTone.FAILED),
    DISCONNECTED("disconnected", "미연결", StatusTone.IDLE),
    ERROR("error", "오류", StatusTone.FAILED);

    companion object {
        fun fromWire(raw: String?): ExternalConnectorState {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: DISCONNECTED
        }
    }
}

@Immutable
data class ConnectorHealthSummary(
    val id: String,
    val kind: ExternalConnectorKind,
    val label: String,
    val transportMode: String,
    val state: ExternalConnectorState,
    val hasCredentials: Boolean,
    val accountLabel: String? = null,
    val scopes: ImmutableList<String> = persistentListOf(),
    val boundBotCount: Int = 0,
    val lastInboundAtEpochMs: Long? = null,
    val lastOutboundAtEpochMs: Long? = null,
    val lastError: String? = null,
) {
    val transportLabelKo: String
        get() = when (transportMode.trim().lowercase()) {
            "socket" -> "아웃바운드 소켓"
            "polling" -> "롱폴링"
            "webhook" -> "웹훅"
            "oauth_polling" -> "OAuth 동기화"
            "imap_smtp" -> "IMAP (읽기 전용)"
            "oauth_rest" -> "OAuth 연결"
            else -> transportMode
        }
}

@Immutable
@Serializable
data class OutboundSendPreview(
    val connectorId: String,
    val kind: ExternalConnectorKind,
    val accountLabel: String,
    val recipientsOrTarget: ImmutableList<String>,
    val subject: String? = null,
    val bodyPreview: String,
    val attachmentCount: Int = 0,
    val attachmentSha256s: ImmutableList<String> = persistentListOf(),
    val threadId: String? = null,
    val payloadSha256: String,
    val wireJson: String? = null,
    val unlistedChannelName: String? = null,
) {
    val channelLabelKo: String
        get() = unlistedChannelName ?: kind.labelKo
}

@Immutable
data class BotRoutineSummary(
    val routineId: String,
    val botId: String = "",
    val botName: String = "",
    val title: String,
    val promptMd: String? = null,
    val triggerKind: String = "schedule",
    val state: String = "enabled",
    val paused: Boolean = false,
    val cron: String? = null,
    val timeOfDay: String? = null,
    val timezone: String? = null,
    val timezoneRule: String? = null,
    val scheduleMode: String? = null,
    val scheduleSummary: String? = null,
    val daysOfWeek: ImmutableList<Int> = persistentListOf(),
    val dayOfMonth: Int? = null,
    val intervalMinutes: Int? = null,
    val intervalHours: Int? = null,
    val deepDrill: Boolean = false,
    val nextRunAtEpochMs: Long? = null,
    val lastTickAtEpochMs: Long? = null,
    val lastTickResult: String? = null,
    val consecutiveErrors: Int = 0,
    val needsYouCardId: String? = null,
    val workflowId: String? = null,
) {
    val statusLabelKo: String
        get() = when {
            paused || state.equals("paused", ignoreCase = true) -> "멈춤"
            state.equals("needs_you", ignoreCase = true) || !needsYouCardId.isNullOrBlank() -> "확인 필요"
            else -> "켜짐"
        }

    val statusTone: StatusTone
        get() = when {
            paused || state.equals("paused", ignoreCase = true) -> StatusTone.FAILED
            state.equals("needs_you", ignoreCase = true) || !needsYouCardId.isNullOrBlank() -> StatusTone.NEEDS
            else -> StatusTone.DONE
        }

    val isLocalTimezoneRule: Boolean
        get() = timezoneRule.equals("local", ignoreCase = true)

    val resolvedTimezoneRule: String
        get() = if (isLocalTimezoneRule) "local" else "legacy"
}

@Immutable
data class ScheduleUpcomingItem(
    val routineId: String,
    val botId: String,
    val botName: String,
    val title: String,
    val scheduledAtEpochMs: Long,
    val status: String,
    val scheduleSummary: String,
)

@Immutable
data class ScheduleCalendarSnapshot(
    val timezone: String,
    val routines: ImmutableList<BotRoutineSummary> = persistentListOf(),
    val upcoming: ImmutableList<ScheduleUpcomingItem> = persistentListOf(),
)

@Immutable
data class ParsedScheduleDraft(
    val title: String,
    val promptMd: String,
    val scheduleMode: String,
    val timeOfDay: String? = null,
    val daysOfWeek: ImmutableList<Int> = persistentListOf(),
    val dayOfMonth: Int? = null,
    val intervalMinutes: Int? = null,
    val intervalHours: Int? = null,
    val cron: String? = null,
    val timezone: String? = null,
    val deepDrill: Boolean = false,
    val scheduleSummary: String = "",
)

@Immutable
data class SchedulePreviewRequest(
    val timezoneRule: String = "local",
    val timezone: String,
    val scheduleMode: String,
    val timeOfDay: String? = null,
    val daysOfWeek: List<String>? = null,
    val dayOfMonth: Int? = null,
    val intervalMinutes: Int? = null,
    val intervalHours: Int? = null,
    val cron: String? = null,
) {
    fun cacheKey(): String = listOf(
        timezoneRule,
        timezone,
        scheduleMode,
        timeOfDay.orEmpty(),
        daysOfWeek?.joinToString(",").orEmpty(),
        dayOfMonth?.toString().orEmpty(),
        intervalMinutes?.toString().orEmpty(),
        intervalHours?.toString().orEmpty(),
        cron.orEmpty(),
    ).joinToString("|")
}

@Immutable
data class SchedulePreviewResult(
    val timezoneRule: String,
    val timezone: String,
    val nextRunsMs: ImmutableList<Long> = persistentListOf(),
)

@Immutable
data class SchedulePreviewState(
    val isLoading: Boolean = false,
    val requestKey: String? = null,
    val timezone: String? = null,
    val nextRunsMs: ImmutableList<Long> = persistentListOf(),
    val errorMessage: String? = null,
    val isUnsupported: Boolean = false,
    val isOffline: Boolean = false,
    val isForbidden: Boolean = false,
)

enum class SchedulePreviewFailureKind {
    OFFLINE,
    UNSUPPORTED,
    FORBIDDEN,
    INVALID,
    ERROR,
}

class SchedulePreviewException(
    val kind: SchedulePreviewFailureKind,
    message: String,
) : IllegalStateException(message)

@Immutable
data class RoutineWriteSpec(
    val title: String,
    val promptMd: String,
    val scheduleMode: String = "daily",
    val timeOfDay: String? = "09:00",
    val daysOfWeek: List<Int>? = null,
    val dayOfMonth: Int? = null,
    val intervalMinutes: Int? = null,
    val intervalHours: Int? = null,
    val cron: String? = null,
    val timezone: String = "Asia/Seoul",
    val timezoneRule: String? = null,
    val deepDrill: Boolean = false,
    val paused: Boolean = false,
    val includePaused: Boolean = true,
    val includeSchedule: Boolean = true,
    val includeTimezone: Boolean = true,
    val includeTimezoneRule: Boolean = false,
    val includeDeepDrill: Boolean = true,
    val includeMetadata: Boolean = true,
)

@Serializable
enum class WorkflowRunStatus(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    PENDING("PENDING", "대기 중", StatusTone.IDLE),
    RUNNING("RUNNING", "실행 중", StatusTone.RUNNING),
    WAITING_HANDOFF("WAITING_HANDOFF", "확인 필요", StatusTone.NEEDS),
    SUCCEEDED("SUCCEEDED", "완료", StatusTone.DONE),
    FAILED("FAILED", "실패", StatusTone.FAILED),
    CANCELLED("CANCELLED", "취소됨", StatusTone.IDLE),
    NEEDS_YOU("NEEDS_YOU", "확인 필요", StatusTone.NEEDS);

    val requiresOwnerAction: Boolean
        get() = this == WAITING_HANDOFF || this == NEEDS_YOU

    companion object {
        fun fromWire(raw: String?): WorkflowRunStatus {
            val normalized = raw?.trim()?.uppercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: PENDING
        }
    }
}

@Immutable
data class WorkflowHandoffSummary(
    val handoffId: String,
    val workflowRunId: String,
    val stepIndex: Int,
    val kind: String,
    val state: String,
    val escalationCardId: String? = null,
    val questionOrGoal: String = "",
    val deadlineAtEpochMs: Long = 0L,
) {
    val isPending: Boolean
        get() = state.equals("queued", ignoreCase = true) || state.equals("dispatched", ignoreCase = true)
}

@Immutable
data class WorkflowDelegationProgress(
    val stepIndex: Int,
    val generation: Int,
    val delegationStatus: String,
    val afRunId: String? = null,
    val verificationPending: Boolean = false,
    val reason: String? = null,
)

enum class WorkflowStepDisplayState(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    SUCCEEDED("succeeded", "완료", StatusTone.DONE),
    FAILED("failed", "실패", StatusTone.FAILED),
    RUNNING("running", "실행 중", StatusTone.RUNNING),
    SKIPPED("skipped", "건너뜀", StatusTone.IDLE),
    NOT_RUN("not_run", "미실행", StatusTone.IDLE),
    AWAITING_APPROVAL("awaiting_approval", "승인 대기", StatusTone.NEEDS),
    CANCELLED("cancelled", "취소됨", StatusTone.IDLE);

    companion object {
        fun fromWire(raw: String?): WorkflowStepDisplayState {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: NOT_RUN
        }

        fun fromStepStatus(status: String?): WorkflowStepDisplayState = when (status?.trim()?.lowercase()) {
            "succeeded" -> SUCCEEDED
            "failed", "rejected" -> FAILED
            "waiting_handoff" -> AWAITING_APPROVAL
            "skipped" -> SKIPPED
            else -> NOT_RUN
        }
    }
}

@Immutable
data class WorkflowRunSnapshotNode(
    val nodeId: String,
    val stepIndex: Int,
    val stepName: String = "",
    val kind: String = "",
    val outputKey: String? = null,
    val branchCount: Int = 0,
    val displayState: WorkflowStepDisplayState = WorkflowStepDisplayState.NOT_RUN,
    val thenNextIndex: Int? = null,
    val elseNextIndex: Int? = null,
) {
    val displayName: String
        get() = stepName.trim().ifEmpty { "단계 ${stepIndex + 1}" }
}

@Immutable
data class WorkflowRunSnapshot(
    val version: Int,
    val definitionSha256: String = "",
    val behaviorSha256: String = "",
    val nodes: ImmutableList<WorkflowRunSnapshotNode> = persistentListOf(),
)

@Immutable
data class WorkflowStepExecution(
    val stepIndex: Int,
    val nodeId: String = "",
    val attempt: Int = 1,
    val stepName: String = "",
    val kind: String = "",
    val status: String = "",
    val displayState: WorkflowStepDisplayState = WorkflowStepDisplayState.NOT_RUN,
    val outputKey: String? = null,
    val inputSummary: String = "",
    val outputSummary: String = "",
    val reasonCode: String? = null,
    val branchCount: Int = 0,
    val llmCalls: Int = 0,
    val startedAtEpochMs: Long = 0L,
    val endedAtEpochMs: Long = 0L,
) {
    val displayName: String
        get() = stepName.trim().ifEmpty { "단계 ${stepIndex + 1}" }
}

@Immutable
data class WorkflowRunStepsDetail(
    val workflowRun: WorkflowRunSummary? = null,
    val snapshot: WorkflowRunSnapshot? = null,
    val steps: ImmutableList<WorkflowStepExecution> = persistentListOf(),
    val handoffs: ImmutableList<WorkflowHandoffSummary> = persistentListOf(),
)

@Immutable
data class WorkflowStepKindRecord(
    val stepIndex: Int,
    val kind: String,
    val status: String = "succeeded",
)

@Immutable
data class WorkflowRunSummary(
    val workflowRunId: String,
    val workflowId: String,
    val botId: String,
    val name: String = "",
    val status: WorkflowRunStatus,
    val stepCount: Int,
    val completedSteps: Int,
    val currentStepIndex: Int,
    val pendingHandoff: WorkflowHandoffSummary? = null,
    val updatedAtEpochMs: Long = 0L,
    val delegation: WorkflowDelegationProgress? = null,
    val verifiedStepIndexes: List<Int>? = null,
    val definitionVersion: Int = 1,
    val runNumber: Int? = null,
    val definitionSha256: String = "",
    val behaviorSha256: String? = null,
    val snapshot: WorkflowRunSnapshot? = null,
    val steps: ImmutableList<WorkflowStepExecution> = persistentListOf(),
) {
    val displayTitle: String
        get() = name.ifBlank { workflowId }

    val runVersionLabel: String
        get() = buildList {
            runNumber?.takeIf { it > 0 }?.let { add("#$it") }
            add("v${definitionVersion.coerceAtLeast(1)}")
        }.joinToString(" · ")

    val progressFraction: Float
        get() = if (stepCount <= 0) 0f else (completedSteps.toFloat() / stepCount.toFloat()).coerceIn(0f, 1f)
}

@Immutable
data class BotDetailSummary(
    val bot: BotSummary,
    val browserCapability: BotBrowserCapabilityState = BotBrowserCapabilityState(),
    val routines: ImmutableList<BotRoutineSummary> = persistentListOf(),
    val workflows: ImmutableList<WorkflowRunSummary> = persistentListOf(),
    val estopActive: Boolean = false,
    val integrations: ImmutableList<BotIntegrationSummary> = persistentListOf(),
    val automations: ImmutableList<BotAutomationSummary> = persistentListOf(),
)

@Immutable
data class TemplateConnectorSlot(
    val slot: String,
    val displayName: String,
    val requirement: String,
    val state: String? = null,
)

@Immutable
data class TemplateTriggerSummary(
    val label: String,
    val whenKo: String,
)

@Immutable
data class BotTemplateCategory(
    val id: String,
    val labelKo: String,
)

@Immutable
data class BotTemplateSummary(
    val templateId: String,
    val packId: String,
    val packVersion: Int,
    val galleryCategory: String,
    val titleKo: String,
    val summaryKo: String,
    val source: String,
    val firstStepsKo: ImmutableList<String> = persistentListOf(),
    val bundledSkillNamesKo: ImmutableList<String> = persistentListOf(),
    val defaultTriggers: ImmutableList<TemplateTriggerSummary> = persistentListOf(),
    val integrations: ImmutableList<TemplateConnectorSlot> = persistentListOf(),
    val needsSetup: Boolean = false,
    val executionMode: BotExecutionMode = BotExecutionMode.SINGLE_PASS,
) {
    val isTwoStageDeepExecution: Boolean
        get() = executionMode.isTwoStageDeepExecution
}

enum class ApprovalScopeChoice {
    ONCE,
    SESSION,
    ALWAYS,
    REJECT,
}

@Serializable
data class ApprovalDecision(
    val approvalId: String,
    val scope: ApprovalScopeChoice,
    val rejectionReason: String? = null,
    /** Text of the biometric prompt shown when the decision needs a signature. */
    val biometricPrompt: String = "",
    val cardId: String? = null,
    val payloadSha256: String = "",
    val policyEpoch: Int = 0,
    /** Approving financial or destructive work needs a server challenge signed by the biometric-bound key before dispatch. */
    val needsBiometricChallenge: Boolean = false,
    val stoppedRun: StoppedRunTarget? = null,
)

@Serializable
data class ApprovalOutcome(
    val approvalId: String,
    val accepted: Boolean,
    val exitCode: AfExitCode,
    val awaitingSnapshot: Boolean,
    val detail: String,
    val errorCode: String? = null,
)

@Serializable
data class RunDiffLine(
    val lineNumber: Int?,
    val kind: DiffLineKind,
    val content: String,
    val reviewNote: String? = null,
)

@Serializable
enum class DiffLineKind {
    CONTEXT,
    ADD,
    DELETE,
}

@Serializable
data class RunDiffFile(
    val path: String,
    val additions: Int,
    val deletions: Int,
    val lines: List<RunDiffLine>,
)

@Serializable
data class EstopState(
    val active: Boolean,
    val containmentGrade: String? = null,
    val updatedAtEpochMs: Long = 0L,
)

@Immutable
@Serializable
data class ModelServiceTier(
    val id: String,
    val label: String = "",
    val description: String? = null,
)

@Immutable
@Serializable
data class ChatModelOption(
    val accountId: String,
    val provider: String,
    val model: String,
    val label: String,
    val providerLabel: String? = null,
    val efforts: List<String> = emptyList(),
    val defaultEffort: String? = null,
    val effort: String? = null,
    val clearEffort: Boolean = false,
    val serviceTiers: List<ModelServiceTier> = emptyList(),
    val serviceTier: String? = null,
    val clearServiceTier: Boolean = false,
) {
    fun withEffort(selectedEffort: String?): ChatModelOption {
        val cleaned = selectedEffort?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
        return copy(effort = cleaned, clearEffort = cleaned == null)
    }

    fun withServiceTier(selectedTier: String?): ChatModelOption {
        val cleaned = selectedTier?.trim()?.lowercase()?.takeIf { it.isNotEmpty() && it != "standard" }
        val allowed = cleaned != null && serviceTiers.any { it.id.trim().equals(cleaned, ignoreCase = true) }
        val nextTier = if (allowed) cleaned else null
        return copy(serviceTier = nextTier, clearServiceTier = nextTier == null)
    }
}

@Immutable
data class FavoriteModel(val provider: String, val model: String)

@Immutable
data class ModelPreferences(
    val hidden: Map<String, List<String>> = emptyMap(),
) {
    companion object {
        val EMPTY = ModelPreferences()
    }
}

data class DeskSnapshot(
    val serverVersion: String,
    val generatedAt: String,
    val estop: EstopState,
    val bots: List<BotSummary>,
    val approvals: List<BotApprovalItem>,
    val rooms: List<RoomSummary>,
    val boardCards: List<BoardCard>,
    val notifications: List<NotificationEntry>,
    val evidence: List<EvidenceTarget>,
    /** The orchestrator role session that receives a quick instruction; null when the host has none. */
    val orchestratorSessionId: String?,
    val hostMode: HostMode = HostMode.NORMAL,
    val projects: List<RegisteredProject> = emptyList(),
    val approvalFeedState: ApprovalFeedState = ApprovalFeedState.Loaded(approvals),
    val parallelReviewAvailable: Boolean = false,
    val projectMaterialsAvailable: Boolean = false,
    val projectModesAvailable: Boolean = false,
    val liveSurfaceCapabilities: LiveSurfaceCapabilities = LiveSurfaceCapabilities(),
    val sideChatAvailable: Boolean = false,
    val providers: ProviderDirectory = ProviderDirectory(),
    val completionChecksAvailable: Boolean = false,
    val followupsEnabled: Boolean = true,
    val followupsSendOnClick: Boolean = false,
    val favoriteModels: Set<FavoriteModel> = emptySet(),
    val modelPreferences: ModelPreferences = ModelPreferences.EMPTY,
    val knownSessionIds: Set<String>? = null,
    val sessionsCheckpointsAvailable: Boolean = false,
    val sessionsPromoteAvailable: Boolean = false,
    val everydaySessions: List<ProjectSessionSummary> = emptyList(),
    val projectlessSessions: List<ProjectSessionSummary> = emptyList(),
    val pmWorkTasksAvailable: Boolean = false,
    val sessionSchedulesAvailable: Boolean = false,
    val sessionsHandoffAvailable: Boolean = false,
    val sessionsAgentsAvailable: Boolean = false,
    val remoteEncryptedAvailable: Boolean = false,
    val remoteEncryptedState: String? = null,
    val remoteEncryptedReason: String? = null,
) {
    val isApprovalFeedAuthoritative: Boolean
        get() = approvalFeedState is ApprovalFeedState.Loaded
}

@Serializable
enum class BotChatRole {
    USER,
    ASSISTANT,
    SYSTEM,
    TOOL;

    companion object {
        fun fromWire(raw: String): BotChatRole = when (raw.trim().lowercase()) {
            "user" -> USER
            "assistant" -> ASSISTANT
            "system" -> SYSTEM
            "tool" -> TOOL
            else -> ASSISTANT
        }
    }
}

@Serializable
enum class BotMessagePhase(val wire: String) {
    PENDING("pending"),
    PASS1("pass1"),
    PASS2("pass2"),
    DONE("done"),
    FAILED("failed"),
    UNKNOWN("unknown");

    val isFinal: Boolean
        get() = this == DONE || this == FAILED

    val isActiveProgress: Boolean
        get() = this == PENDING || this == PASS1 || this == PASS2

    companion object {
        fun fromWire(raw: String?): BotMessagePhase = when (raw?.trim()?.lowercase()) {
            "pending" -> PENDING
            "pass1" -> PASS1
            "pass2" -> PASS2
            "done" -> DONE
            "failed" -> FAILED
            else -> UNKNOWN
        }
    }
}

@Serializable
enum class BotToolActivityKind {
    TOOL,
    SKILL,
    BOT,
}

@Immutable
@Serializable
data class BotToolActivity(
    val kind: BotToolActivityKind,
    val name: String,
    val detail: String = "",
) {
    val badgeLabelKo: String
        get() = when (kind) {
            BotToolActivityKind.SKILL -> "스킬 · $name"
            BotToolActivityKind.BOT -> {
                val handle = if (name.startsWith("@")) name else "@$name"
                "협업 · $handle"
            }
            BotToolActivityKind.TOOL -> "도구 · $name"
        }

    companion object {
        private val INTERNAL_KINDS = setOf("bot_call", "bot_handoff", "outgoing", "incoming", "reply")
        private val COLLAB_KINDS = setOf("bot", "collaboration", "collab")

        fun normalizeAll(
            primary: List<BotToolEventInput>,
            fallback: List<BotToolEventInput> = emptyList(),
        ): ImmutableList<BotToolActivity> {
            val normalizedPrimary = normalizeAndDedup(primary)
            if (normalizedPrimary.isNotEmpty()) return normalizedPrimary
            return normalizeAndDedup(fallback)
        }

        private fun normalizeAndDedup(items: List<BotToolEventInput>): ImmutableList<BotToolActivity> {
            if (items.isEmpty()) return persistentListOf()
            val seen = HashSet<Triple<BotToolActivityKind, String, String>>(items.size)
            val result = ArrayList<BotToolActivity>(items.size)
            for (item in items) {
                val activity = normalizeSingle(item) ?: continue
                val dedupName = if (activity.kind == BotToolActivityKind.BOT) {
                    activity.name.removePrefix("@").lowercase()
                } else {
                    activity.name.lowercase()
                }
                if (seen.add(Triple(activity.kind, dedupName, activity.detail))) {
                    result.add(activity)
                }
            }
            return result.toImmutableList()
        }

        private fun normalizeSingle(raw: BotToolEventInput): BotToolActivity? {
            if (isInternalEnvelope(raw)) return null
            val rawKind = (raw.kind ?: raw.type).orEmpty().trim().lowercase()
            val rawActionClass = raw.actionClass.orEmpty().trim().lowercase()
            val rawSkill = raw.skill?.trim()?.takeIf { it.isNotEmpty() }
            val rawName = raw.name?.trim()?.takeIf { it.isNotEmpty() }
            val rawTool = raw.tool?.trim()?.takeIf { it.isNotEmpty() }
            val resolvedName = when (rawKind) {
                "skill" -> rawName ?: rawSkill ?: rawTool
                else -> rawName ?: rawSkill ?: rawTool
            }?.takeIf { it.isNotBlank() } ?: return null

            val kind = when {
                rawKind == "skill" -> BotToolActivityKind.SKILL
                rawKind in COLLAB_KINDS -> BotToolActivityKind.BOT
                rawKind == "tool" -> if (resolvedName.startsWith("@")) BotToolActivityKind.BOT else BotToolActivityKind.TOOL
                rawSkill != null || rawActionClass == "skill" -> BotToolActivityKind.SKILL
                rawActionClass in COLLAB_KINDS || resolvedName.startsWith("@") -> BotToolActivityKind.BOT
                else -> BotToolActivityKind.TOOL
            }
            val detail = raw.detail?.trim()?.takeIf { it.isNotEmpty() }
                ?: raw.summary?.trim()?.takeIf { it.isNotEmpty() }
                ?: ""
            return BotToolActivity(kind = kind, name = resolvedName, detail = detail)
        }

        private fun isInternalEnvelope(raw: BotToolEventInput): Boolean {
            val toolLower = raw.tool?.trim()?.lowercase().orEmpty()
            val typeLower = raw.type?.trim()?.lowercase().orEmpty()
            val kindLower = raw.kind?.trim()?.lowercase().orEmpty()
            val nameLower = raw.name?.trim()?.lowercase().orEmpty()
            if (toolLower.startsWith("bot_call") || toolLower.startsWith("bot_handoff")) return true
            if (typeLower.startsWith("bot_call") || typeLower.startsWith("bot_handoff")) return true
            if (nameLower.startsWith("bot_call") || nameLower.startsWith("bot_handoff")) return true
            if (kindLower in INTERNAL_KINDS) return true
            val summaryTrimmed = raw.summary?.trim().orEmpty()
            if (!summaryTrimmed.startsWith("{")) return false
            val obj = runCatching { Json.parseToJsonElement(summaryTrimmed) as? JsonObject }.getOrNull() ?: return false
            val envelopeKind = obj["kind"]?.jsonPrimitive?.contentOrNull?.trim()?.lowercase().orEmpty()
            return envelopeKind in INTERNAL_KINDS
        }
    }
}

data class BotToolEventInput(
    val kind: String? = null,
    val type: String? = null,
    val name: String? = null,
    val detail: String? = null,
    val tool: String? = null,
    val actionClass: String? = null,
    val summary: String? = null,
    val status: String? = null,
    val skill: String? = null,
)

@Immutable
@Serializable
data class BotChatMessage(
    val messageId: String,
    val conversationId: String,
    val seq: Int,
    val role: BotChatRole,
    val content: String,
    val linkedRunId: String? = null,
    val linkedApprovalId: String? = null,
    val createdAtEpochMs: Long = 0L,
    val toolEvents: ImmutableList<BotToolActivity> = persistentListOf(),
    val contentRevision: Long? = null,
    val phase: BotMessagePhase = BotMessagePhase.UNKNOWN,
    val isFinal: Boolean? = null,
) {
    val isFinalPhase: Boolean
        get() = phase.isFinal
}

data class BotChatThread(
    val conversationId: String? = null,
    val messages: List<BotChatMessage> = emptyList(),
)

data class BotChatSendResult(
    val conversationId: String? = null,
    val userMessage: BotChatMessage? = null,
    val assistantMessage: BotChatMessage? = null,
    val linkedRunId: String? = null,
    val hasPendingApproval: Boolean = false,
)

@Immutable
data class ResumableSession(
    val id: String,
    val projectId: String? = null,
    val title: String,
    val role: String = "",
    val status: String = "",
    val provider: String? = null,
    val accountId: String? = null,
    val updatedAt: String? = null,
    val reason: String? = null,
) {
    val displayTitle: String
        get() = TextFidelity.truncateCodepoints(
            title.ifBlank { projectId?.takeIf { it.isNotBlank() } ?: "중단된 대화" },
            maxCodePoints = 48,
            ellipsis = "…",
        )
}

@Immutable
data class ResumeRecoveryResult(
    val ok: Boolean,
    val sessionId: String,
    val alreadyQueued: Boolean,
    val turnId: String? = null,
)

@Serializable
enum class McpPreviewStatus(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    CONNECT_ON_SEND("connect_on_send", "전송 시 연결", StatusTone.NEEDS),
    READY("ready", "연결됨", StatusTone.DONE),
    ERROR("error", "연결 오류", StatusTone.FAILED);

    companion object {
        fun fromWire(raw: String?): McpPreviewStatus {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: CONNECT_ON_SEND
        }
    }
}

@Immutable
data class McpPreviewServer(
    val id: String,
    val name: String,
    val transport: String,
    val status: McpPreviewStatus,
    val scope: String = "",
)

@Serializable
enum class IntegrationAuthKind(
    val wire: String,
    val labelKo: String,
) {
    OAUTH("oauth", "OAuth"),
    HEADER_OR_KEY("header_or_key", "헤더 · API 키"),
    NONE("none", "인증 없음");

    companion object {
        fun fromWire(raw: String?): IntegrationAuthKind {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: NONE
        }
    }
}

@Immutable
data class BotIntegrationSummary(
    val id: String,
    val displayName: String,
    val kind: String,
    val authKind: IntegrationAuthKind,
    val transportLabel: String,
    val state: ExternalConnectorState,
    val isMcp: Boolean = false,
)

@Immutable
data class BotAutomationSummary(
    val id: String,
    val name: String,
    val description: String? = null,
    val enabled: Boolean = false,
    val source: String = "database",
    val triggerSummary: String = "",
    val botId: String? = null,
)

@Immutable
@Serializable
data class ProjectSessionSummary(
    val sessionId: String,
    val projectId: String,
    val title: String,
    val status: String,
    val role: String = "agent",
    val provider: String? = null,
    val accountId: String? = null,
    val model: String? = null,
    val updatedAt: String? = null,
    val updatedAtEpochMs: Long = 0L,
    val afRun: String? = null,
    val linkedCardState: CardState? = null,
    val parentSessionId: String? = null,
    val forkKind: String? = null,
    val archivedAt: String? = null,
    val pinnedAt: String? = null,
    val autonomy: String? = null,
    val effectiveAutonomy: String? = null,
    val sessionMode: String? = null,
    val worktreeRemovedAt: String? = null,
    val serviceTier: String? = null,
    val purpose: String? = null,
    val hostLoginInUse: Boolean = false,
    val contextHandoff: SessionContextHandoff? = null,
) {
    val isWorkTask: Boolean
        get() = purpose.equals(WORK_TASK_SESSION_PURPOSE, ignoreCase = true)

    val isEverydayMode: Boolean
        get() = sessionMode?.trim()?.lowercase() in EVERYDAY_MODES

    val autonomyLineKo: String?
        get() {
            val applied = autonomyLabelKo(effectiveAutonomy ?: autonomy) ?: return null
            val capped = effectiveAutonomy != null && autonomy != null && effectiveAutonomy != autonomy
            return if (capped) "권한 · $applied · 상한 적용" else "권한 · $applied"
        }

    val isSideChat: Boolean
        get() = forkKind.equals("side_chat", ignoreCase = true)

    val isActiveTurn: Boolean
        get() = isActiveTurnStatus(status)

    val isArchived: Boolean
        get() = !archivedAt.isNullOrBlank() || status.trim().equals("archived", ignoreCase = true)

    val isPinned: Boolean
        get() = !pinnedAt.isNullOrBlank() && !isArchived

    val isOrchestratorRole: Boolean
        get() = role.equals("orchestrator", ignoreCase = true)

    val isDefaultOrchestratorTitle: Boolean
        get() = isOrchestratorRole && (
            title.isBlank() ||
                title.trim().equals("orchestrator session", ignoreCase = true)
            )

    val isEmptyInternalOrchestrator: Boolean
        get() = isDefaultOrchestratorTitle &&
            updatedAtEpochMs <= 0L &&
            afRun == null &&
            linkedCardState == null

    val displayTitle: String
        get() = if (isDefaultOrchestratorTitle) "총괄 대화" else title

    companion object {
        private val ACTIVE_TURN_STATUSES = setOf("running", "starting", "queued")
        private val EVERYDAY_MODES = setOf("general", "ideation", "doc")

        fun isActiveTurnStatus(raw: String?): Boolean =
            raw?.trim()?.lowercase() in ACTIVE_TURN_STATUSES

        fun parseTimestampEpochMs(raw: String?): Long? {
            val trimmed = raw?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            return runCatching { java.time.Instant.parse(trimmed).toEpochMilli() }
                .recoverCatching { java.time.OffsetDateTime.parse(trimmed).toInstant().toEpochMilli() }
                .getOrNull()
        }

        val pinnedComparator: Comparator<ProjectSessionSummary> = Comparator { a, b ->
            val aEpoch = parseTimestampEpochMs(a.pinnedAt)
            val bEpoch = parseTimestampEpochMs(b.pinnedAt)
            val timeOrder = when {
                aEpoch != null && bEpoch != null -> bEpoch.compareTo(aEpoch)
                aEpoch != null -> -1
                bEpoch != null -> 1
                else -> (b.pinnedAt.orEmpty()).compareTo(a.pinnedAt.orEmpty())
            }
            if (timeOrder != 0) timeOrder else a.sessionId.compareTo(b.sessionId)
        }
    }

    val statusLabelKo: String
        get() = when (status.trim().lowercase()) {
            "running", "starting", "queued" -> "실행 중"
            "completed", "done" -> "완료"
            "stopped", "interrupted" -> "중단"
            "failed", "error" -> "오류"
            else -> "대기"
        }

    val statusTone: StatusTone
        get() = when (status.trim().lowercase()) {
            "running", "starting", "queued" -> StatusTone.RUNNING
            "completed", "done" -> StatusTone.DONE
            "stopped", "interrupted" -> StatusTone.IDLE
            "failed", "error" -> StatusTone.FAILED
            "waiting", "needs_you", "waiting_approval" -> StatusTone.NEEDS
            else -> StatusTone.IDLE
        }
}

@Serializable
enum class ProjectMode(val wire: String) {
    CODING("coding"),
    GENERAL("general"),
    MIXED("mixed");

    companion object {
        fun fromWire(raw: String?): ProjectMode? = when (raw?.trim()?.lowercase()) {
            "coding" -> CODING
            "general" -> GENERAL
            "mixed" -> MIXED
            else -> null
        }
    }
}

@Immutable
@Serializable
data class RegisteredProject(
    val projectId: String,
    val name: String,
    val path: String = "",
    val defaultProvider: String? = null,
    val defaultModel: String? = null,
    val sessions: ImmutableList<ProjectSessionSummary> = persistentListOf(),
    val pinned: Boolean = false,
    val defaultBranch: String? = null,
    val defaultEffort: String? = null,
    val autonomy: String? = null,
    val githubConnected: Boolean = false,
    val projectMode: ProjectMode? = null,
    val codeScopeGlobs: ImmutableList<String> = persistentListOf(),
)

@Immutable
enum class SessionMessageTurnState {
    SENT,
    QUEUED,
    CANCELLED;

    val isSent: Boolean get() = this == SENT
}

@Immutable
data class SideChatDelivery(
    val sessionId: String,
    val title: String,
)

enum class SessionToolStatus {
    RUNNING,
    SUCCEEDED,
    FAILED,
    DECLINED,
    CANCELLED,
}

@Immutable
data class SessionToolChange(
    val path: String,
    val change: String,
    val previousPath: String? = null,
    val additions: Int? = null,
    val deletions: Int? = null,
)

@Immutable
data class SessionToolCall(
    val id: String,
    val toolKind: String,
    val title: String,
    val target: String,
    val status: SessionToolStatus,
    val changes: ImmutableList<SessionToolChange> = persistentListOf(),
    val exitCode: Int? = null,
    val output: String = "",
    val outputTruncated: Boolean = false,
    val error: String = "",
) {
    val outputHidden: Boolean
        get() = HIDDEN_OUTPUT.matches(output.trim().ifEmpty { error.trim() })

    private companion object {
        val HIDDEN_OUTPUT = Regex("""\[REDACTED sha256:[0-9a-fA-F]{12}]""")
    }
}

@Immutable
data class ProjectSessionMessage(
    val messageId: String,
    val role: BotChatRole,
    val content: String,
    val createdAtEpochMs: Long = 0L,
    val isError: Boolean = false,
    val noticeCode: String? = null,
    val noticeLevel: String? = null,
    val genuiBlocks: ImmutableList<GenUiGateResult> = persistentListOf(),
    val renderedFenceIndices: ImmutableList<Int> = persistentListOf(),
    val userQuestion: SessionUserQuestion? = null,
    val turnId: String? = null,
    val turnState: SessionMessageTurnState = SessionMessageTurnState.SENT,
    val hasAttachments: Boolean = false,
    val rawUserText: String? = null,
    val toolCalls: ImmutableList<SessionToolCall> = persistentListOf(),
    val sideChatDelivery: SideChatDelivery? = null,
    val threadId: String? = null,
    val contextHandoff: SessionContextHandoff? = null,
    val errorCode: String? = null,
    val errorRetryable: Boolean? = null,
    val errorDetail: String? = null,
) {
    val displayContent: String
        get() = InlineA2UiFences.strip(content, renderedFenceIndices)
}

data class InlineA2UiFence(val index: Int, val json: String, val firstLine: Int, val lastLine: Int)

fun formatReplyQuote(text: String, maxChars: Int = 280): String {
    val trimmed = text.trim()
    if (trimmed.isEmpty()) return ""
    val clipped = if (trimmed.length > maxChars) trimmed.take(maxChars).trimEnd() + "…" else trimmed
    return clipped.lineSequence().joinToString("\n") { line -> "> $line" }
}

fun appendQuotedReply(draft: String, replyText: String, maxChars: Int = 280): String {
    val quote = formatReplyQuote(replyText, maxChars)
    if (quote.isEmpty()) return draft
    return if (draft.isEmpty()) quote else "$draft\n\n$quote"
}

fun isRustWhitespace(c: Char): Boolean = when (c) {
    in '\u0009'..'\u000D', ' ', '\u0085', '\u00A0', '\u1680', in '\u2000'..'\u200A', '\u2028', '\u2029', '\u202F', '\u205F', '\u3000' -> true
    else -> false
}

object InlineA2UiFences {
    private fun isTargetTag(lang: String): Boolean {
        if (lang.length != 4 && lang.length != 5) return false
        val lower = buildString { lang.forEach { append(if (it in 'A'..'Z') it + 32 else it) } }
        return lower == "a2ui" || lower == "genui"
    }

    private class Open(val char: Char, val length: Int, val isTarget: Boolean)

    private fun parseOpen(trimmed: String): Open? {
        val first = trimmed.firstOrNull() ?: return null
        if (first != '`' && first != '~') return null
        val length = trimmed.takeWhile { it == first }.length
        if (length < 3) return null
        val info = trimmed.substring(length)
        if (first == '`' && info.contains('`')) return null
        val lang = info.trim(::isRustWhitespace)
        return Open(first, length, isTargetTag(lang))
    }

    private fun isClose(trimmed: String, open: Open): Boolean {
        val length = trimmed.takeWhile { it == open.char }.length
        return length >= open.length && trimmed.substring(length).all(::isRustWhitespace)
    }

    private fun splitLines(text: String): List<String> {
        val segments = text.split('\n')
        val lines = segments.mapIndexed { n, line -> if (n < segments.lastIndex) line.removeSuffix("\r") else line }
        return if (lines.size > 1 && lines.last().isEmpty()) lines.dropLast(1) else lines
    }

    private fun scan(lines: List<String>, onCode: (Int, Int) -> Unit = { _, _ -> }): List<InlineA2UiFence> {
        val fences = mutableListOf<InlineA2UiFence>()
        var open: Open? = null
        var openLine = 0
        val code = mutableListOf<String>()
        lines.forEachIndexed { number, line ->
            val trimmed = line.dropWhile(::isRustWhitespace)
            val current = open
            if (current == null) {
                parseOpen(trimmed)?.let {
                    open = it
                    openLine = number
                    code.clear()
                }
            } else if (isClose(trimmed, current)) {
                onCode(openLine, number + 1)
                if (current.isTarget) fences += InlineA2UiFence(fences.size, code.joinToString("\n"), openLine, number)
                open = null
                code.clear()
            } else {
                code += line
            }
        }
        val tail = open
        if (tail != null) onCode(openLine, lines.size)
        if (tail != null && tail.isTarget) fences += InlineA2UiFence(fences.size, code.joinToString("\n"), openLine, lines.lastIndex)
        return fences
    }

    fun extract(text: String): List<InlineA2UiFence> = scan(splitLines(text))

    private val openingTag = Regex("<a2ui(-json)?>")

    private fun tagRanges(source: String, code: List<IntRange>): List<IntRange> {
        val ranges = mutableListOf<IntRange>()
        var cursor = 0
        var nextCode = 0
        while (cursor < source.length) {
            val open = openingTag.find(source, cursor) ?: break
            val start = open.range.first
            while (nextCode < code.size && code[nextCode].last < start) nextCode++
            if (nextCode < code.size && start in code[nextCode]) {
                cursor = code[nextCode].last + 1
                continue
            }
            if (ranges.size >= 8) return emptyList()
            val close = if (open.value == "<a2ui>") "</a2ui>" else "</a2ui-json>"
            val end = source.indexOf(close, open.range.last + 1)
            if (end < 0) return emptyList()
            cursor = end + close.length
            ranges += start until cursor
        }
        return ranges
    }

    fun strip(text: String, indices: Collection<Int>): String {
        if (indices.isEmpty()) return text
        val lines = splitLines(text)
        val source = lines.joinToString("\n")
        val starts = IntArray(lines.size + 1)
        lines.forEachIndexed { n, line -> starts[n + 1] = minOf(source.length, starts[n] + line.length + 1) }
        val code = mutableListOf<IntRange>()
        val fences = scan(lines) { start, end -> code += starts[start] until starts[end] }
        val removed = mutableListOf<IntRange>()
        var tail = lines.size
        for (fence in fences.asReversed()) {
            if (fence.index !in indices) continue
            if (fence.lastLine + 1 == tail) {
                tail = fence.firstLine
            } else {
                removed += starts[fence.firstLine] until starts[fence.lastLine + 1]
            }
        }
        if (tail < lines.size) removed += maxOf(0, starts[tail] - 1) until source.length
        if (indices.any { it >= fences.size } && text.toByteArray().size <= 8 * 65_536) {
            tagRanges(source, code).forEachIndexed { offset, range ->
                if (fences.size + offset in indices) removed += range
            }
        }
        return buildString {
            var cursor = 0
            for (range in removed.sortedBy { it.first }) {
                if (cursor < range.first) append(source, cursor, range.first)
                cursor = maxOf(cursor, range.last + 1)
            }
            append(source, cursor, source.length)
        }
    }
}

@Immutable
data class SessionQueuedMessage(
    val id: String,
    val sessionId: String,
    val text: String,
    val sender: String? = null,
    val createdAt: String = "",
    val editable: Boolean? = null,
    val held: Boolean = false,
)

@Immutable
data class QueuedSessionMessage(
    val messageId: String,
    val text: String,
    val sender: String? = null,
    val createdAt: String = "",
    val editable: Boolean = false,
    val held: Boolean = false,
)

class SessionDetailFetchException(
    val httpStatus: Int,
    val errorCode: String? = null,
    message: String,
) : IllegalStateException(message)

class SessionSendException(
    val httpStatus: Int,
    val errorCode: String? = null,
    message: String,
) : IllegalStateException(message)

@Immutable
data class ProjectSessionDetail(
    val session: ProjectSessionSummary,
    val messages: ImmutableList<ProjectSessionMessage> = persistentListOf(),
    val hasResolvedCardState: Boolean = false,
    val subagents: ImmutableList<SubagentItem> = persistentListOf(),
    val reportedTodo: ReportedTodoList? = null,
    val resumesAtMessageId: String? = null,
    val hasEarlierTurns: Boolean = false,
    val earlierTurnsCount: Int = 0,
    val oldestTurnId: String? = null,
    val activeTodoPlan: ActiveTodoPlan? = null,
    val activeTodoPlanOuterTurnState: TodoOuterTurnState? = null,
    val queuedMessages: ImmutableList<QueuedSessionMessage> = persistentListOf(),
    val completionChecks: ImmutableList<CompletionCheck> = persistentListOf(),
    val automaticReturns: ImmutableList<AutomaticReturn> = persistentListOf(),
    val followups: FollowupList? = null,
    val activeTurnStartedAtEpochMs: Long? = null,
    val limitState: SessionLimitState? = null,
    val turnTiming: TurnTiming? = null,
    val workTasks: WorkTaskListSnapshot? = null,
)

@Immutable
data class ParsedHomeProjectDirective(
    val projectName: String,
    val content: String,
)

private val HOME_PROJECT_DIRECTIVE_REGEX = Regex("^/(?:pm|project)\\s+([\\s\\S]+)$")

fun parseHomeProjectDirective(text: String): ParsedHomeProjectDirective? {
    val trimmed = text.trim()
    val match = HOME_PROJECT_DIRECTIVE_REGEX.matchEntire(trimmed) ?: return null
    val rest = match.groupValues.getOrNull(1)?.trim().orEmpty()
    if (rest.isEmpty()) return null
    val firstChar = rest.first()
    if (firstChar == '"' || firstChar == '\'') {
        val endQuote = rest.indexOf(firstChar, startIndex = 1)
        if (endQuote <= 1) return null
        val projectName = rest.substring(1, endQuote).trim()
        val content = rest.substring(endQuote + 1).trim()
        if (projectName.isEmpty() || content.isEmpty()) return null
        return ParsedHomeProjectDirective(projectName = projectName, content = content)
    }
    val splitIdx = rest.indexOfFirst { it.isWhitespace() }
    if (splitIdx <= 0) return null
    val projectName = rest.substring(0, splitIdx).trim()
    val content = rest.substring(splitIdx + 1).trim()
    if (projectName.isEmpty() || content.isEmpty()) return null
    return ParsedHomeProjectDirective(projectName = projectName, content = content)
}

fun homeProjectAmbiguityMessage(reason: String): String = when (reason) {
    "multiple_matches" -> "같은 이름의 프로젝트가 여러 개 있어요. 요청을 전달할 프로젝트를 선택해 주세요."
    "released_name" -> "이미 정리된 프로젝트 이름이에요. 활성 프로젝트 중에서 선택해 주세요."
    else -> "일치하는 프로젝트를 찾지 못했어요. 요청을 전달할 프로젝트를 아래에서 선택해 주세요."
}

fun formatHomeProjectRequestErrorKo(
    code: String?,
    rawMessage: String?,
    fallback: String,
): String {
    val cleanCode = code?.trim()?.lowercase().orEmpty()
    val raw = rawMessage?.trim().orEmpty()
    val lower = raw.lowercase()
    return when {
        cleanCode == "estop_active" || cleanCode == "e_estop" || lower.contains("estop_active") ->
            "전체 정지가 켜져 있어 요청을 전달할 수 없어요. 정지를 해제한 뒤 다시 시도해 주세요."
        cleanCode == "target_epoch_mismatch" || lower.contains("target_epoch_mismatch") ->
            "프로젝트 상태가 바뀌어 요청을 전달하지 못했어요. 목록을 확인한 뒤 다시 시도해 주세요."
        cleanCode in setOf(
            "binding_already_consumed",
            "binding_not_pending",
            "request_id_reused",
            "home_message_already_bound",
        ) || lower.contains("binding_already_consumed") ||
            lower.contains("binding_not_pending") ||
            lower.contains("request_id_reused") ||
            lower.contains("home_message_already_bound") ->
            "이미 처리된 요청이에요. 새 요청을 다시 보내 주세요."
        cleanCode == "binding_not_found" || lower.contains("binding_not_found") ->
            "요청 정보를 찾지 못했어요. 새 요청을 다시 보내 주세요."
        cleanCode == "raw_sha256_mismatch" || lower.contains("raw_sha256_mismatch") ->
            "원래 요청 내용과 달라 확인하지 못했어요. 다시 요청해 주세요."
        cleanCode == "target_not_candidate" || lower.contains("target_not_candidate") ->
            "선택한 프로젝트가 후보 목록에 없어요. 후보 중에서 다시 선택해 주세요."
        cleanCode == "target_required" || lower.contains("target_required") ->
            "요청을 보낼 프로젝트를 선택하거나 이름을 입력해 주세요."
        cleanCode == "turn_budget_exhausted" || lower.contains("turn_budget_exhausted") ->
            "이 요청의 자동 전달 한도에 도달했어요. 프로젝트 PM 대화에서 이어서 진행해 주세요."
        cleanCode == "project_not_found" || lower.contains("project_not_found") ->
            "대상 프로젝트를 찾지 못했어요. 활성 프로젝트인지 확인해 주세요."
        cleanCode in setOf("mobile_readonly", "mobile_scope_denied") ->
            "보기 전용으로 연결된 기기에서는 요청을 보내거나 확정할 수 없어요."
        raw.isNotEmpty() -> raw
        else -> fallback
    }
}

@Immutable
data class HomeProjectCandidate(
    val projectId: String,
    val projectName: String,
    val targetEpoch: String,
)

data class HomeProjectRequestInput(
    val content: String,
    val targetProjectId: String? = null,
    val projectName: String? = null,
    val targetEpoch: String? = null,
    val homeMessageId: String? = null,
    val requestId: String? = null,
    val whenBusy: String? = null,
)

data class ConfirmHomeProjectRequestInput(
    val content: String,
    val targetProjectId: String,
    val targetEpoch: String,
)

@Immutable
sealed interface HomeProjectRequestResult {
    @Immutable
    data class Delivered(
        val bindingId: String,
        val homeMessageId: String,
        val projectId: String,
        val sessionId: String,
    ) : HomeProjectRequestResult

    @Immutable
    data class Ambiguous(
        val bindingId: String,
        val homeMessageId: String,
        val reason: String,
        val candidates: List<HomeProjectCandidate>,
        val wakes: Int,
    ) : HomeProjectRequestResult
}

@Immutable
sealed interface HomeProjectRequestUiState {
    @Immutable
    data object Idle : HomeProjectRequestUiState

    @Immutable
    data class Sending(
        val targetLabel: String,
        val content: String,
    ) : HomeProjectRequestUiState

    @Immutable
    data class Ambiguous(
        val bindingId: String,
        val reason: String,
        val content: String,
        val candidates: List<HomeProjectCandidate>,
        val confirmingProjectId: String? = null,
        val error: String? = null,
    ) : HomeProjectRequestUiState

    @Immutable
    data class Delivered(
        val bindingId: String,
        val projectId: String,
        val projectName: String,
        val sessionId: String,
        val content: String,
    ) : HomeProjectRequestUiState

    @Immutable
    data class Error(
        val targetLabel: String,
        val content: String,
        val message: String,
    ) : HomeProjectRequestUiState
}
