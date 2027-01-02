package com.agentflow.mobile.core.network.dto

import com.agentflow.mobile.core.model.ChatModelDroppedRegistry
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.BotToolEventInput
import com.agentflow.mobile.core.model.DroppedModelEntry
import com.agentflow.mobile.core.model.DroppedModelsSummary
import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerializationException
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonDecoder
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull

@Serializable
data class HealthResponseDto(
    val ok: Boolean = false,
    val name: String = "",
    val version: String = "",
    val uptimeSec: Double = 0.0,
    val instanceId: String = "",
    val hostMode: String? = null,
)

@Serializable
data class EnvironmentInfoDto(
    val schema: Int = 1,
    val environmentId: String = "",
    val version: String = "",
    val serverVersion: String = "",
    val tailscaleIngress: Boolean = false,
    /** `af` version from the host's tools lock; absent when the host does not know it. */
    val afVersion: String? = null,
)

@Serializable
data class AuthStatusDto(
    val remote: Boolean = false,
    val signedIn: Boolean = false,
    val networkEnabled: Boolean = false,
)

@Serializable
data class PairExchangeRequestDto(
    val code: String,
    val deviceLabel: String,
    val env: String,
    /** Base64 X.509 SPKI of this phone's biometric-bound signing key; omitted when the phone cannot make one. */
    val biometricPublicKey: String? = null,
)

@Serializable
data class PairExchangeResponseDto(
    val sessionId: String,
    val sessionToken: String,
    val scope: String = "mobile:standard",
    val boundHost: String = "",
    val expiresAt: String = "",
    val hostId: String = "",
    val serverVersion: String = "",
)

@Serializable
data class BotDto(
    val botId: String,
    val slug: String = "",
    val displayName: String = "",
    val role: String? = null,
    val policyEpoch: Int = 1,
    val state: String = "IDLE",
    val avatarSeed: String? = null,
    val executionMode: String? = null,
    val provider: String? = null,
    val model: String? = null,
    val writeMode: String? = null,
    val projectId: String? = null,
)

@Serializable
data class DeleteBotResponseDto(
    val ok: Boolean = false,
    val bot: BotDto? = null,
)

@Serializable
data class BotsListResponseDto(
    val bots: List<BotDto> = emptyList(),
)

@Serializable
data class BotsStatusDto(
    val estop: Boolean = false,
    val estopEpoch: Int = 0,
    val policyEpoch: Int = 1,
    @SerialName("guaranteeGrade")
    val rawGuaranteeGrade: JsonElement? = null,
) {
    val guaranteeGrade: String? get() = (rawGuaranteeGrade as? JsonPrimitive)?.takeIf { it.isString }?.content
}

@Serializable
data class ApprovalAmountDto(
    val minor: Long = 0L,
    val currency: String = "",
    val display: String = "",
)

/** Verified facts the server recorded for an approval. `tool`, `target` and `amount` exist only when the creating code recorded them. */
@Serializable
data class ApprovalSummaryDto(
    val tool: String? = null,
    val target: String? = null,
    val amount: ApprovalAmountDto? = null,
    val actionClass: String = "",
    val sha256: String = "",
    val epoch: Int = 0,
    val botName: String = "",
    val createdAt: Long = 0L,
)

@Serializable
data class SkillScriptFileDto(
    val relPath: String = "",
    val sha256: String = "",
    val bytes: Long = 0L,
)

@Serializable
data class SkillScriptApprovalDto(
    val skillId: String = "",
    val skillName: String = "",
    val treeSha256: String = "",
    val files: List<SkillScriptFileDto> = emptyList(),
    val keptUntil: String = "",
)

@Serializable
data class BotApprovalDto(
    val approvalId: String,
    val cardId: String = "",
    val botId: String = "",
    val botName: String = "",
    val runId: String = "",
    val actionId: String = "",
    val actionClass: String = "write_external",
    val descriptor: NeedsYouDescriptorDto? = null,
    val reversible: Boolean = true,
    val tainted: Boolean = false,
    val payloadSha256: String = "",
    val policyEpoch: Int = 1,
    val status: String,
    val createdAt: JsonPrimitive? = null,
    val expiresAt: JsonPrimitive? = null,
    val expiresAtMs: Long = 0L,
    val summary: ApprovalSummaryDto? = null,
    @Serializable(with = OutboundSendPreviewWireSerializer::class)
    val sendPreview: OutboundSendPreviewDto? = null,
    val skillScript: SkillScriptApprovalDto? = null,
    val botExplanation: String = "",
)

@Serializable
data class NeedsYouDescriptorDto(
    val tool: String = "",
    val actionClass: String = "write_external",
    val target: String = "",
)

@Serializable
data class NeedsYouCardDto(
    val cardId: String = "",
    val approvalId: String = "",
    val botId: String = "",
    val botName: String = "",
    val runId: String = "",
    val descriptor: NeedsYouDescriptorDto? = null,
    val payloadSha256: String = "",
    val policyEpoch: Int = 1,
    val summary: ApprovalSummaryDto? = null,
    @Serializable(with = OutboundSendPreviewWireSerializer::class)
    val sendPreview: OutboundSendPreviewDto? = null,
    val skillScript: SkillScriptApprovalDto? = null,
    val botExplanation: String = "",
    val source: String = "",
    val status: String = "",
    val actionId: String = "",
    val actionClass: String = "write_external",
    val reversible: Boolean = true,
    val tainted: Boolean = false,
    val createdAt: JsonPrimitive? = null,
    val expiresAt: JsonPrimitive? = null,
)

@Serializable
data class BotApprovalsResponseDto(
    val estop: Boolean = false,
    val approvals: List<BotApprovalDto>,
    val cards: List<NeedsYouCardDto> = emptyList(),
)

@Serializable
data class IssueBotTicketRequestDto(
    val approvalId: String,
    val cardId: String? = null,
    val action: String,
    val payloadSha256: String,
    val policyEpoch: Int,
)

@Serializable
data class ApiErrorDetailDto(
    val code: String? = null,
    val message: String? = null,
    val capability: String? = null,
    val reason: String? = null,
    val deferReason: String? = null,
)

@Serializable
data class ApiErrorEnvelopeDto(
    val error: ApiErrorDetailDto? = null,
)

@Serializable
data class SignedActionTicketDto(
    val ticketId: String,
    val cardId: String,
    val approvalId: String,
    val action: String,
    val payloadSha256: String,
    val botId: String,
    val policyEpoch: Int,
    val channel: String,
    val deviceBinding: String,
    val exp: Long,
    val nonce: String,
    val mac: String,
)

@Serializable
data class IssueBotTicketResponseDto(
    val ticket: SignedActionTicketDto? = null,
)

@Serializable
data class SignedTicketDispatchRequestDto(
    val kind: String = "ticket",
    val ticket: SignedActionTicketDto,
    /** Owner's deny reason; the server only honours it for a `deny` ticket. */
    val reason: String? = null,
    val biometricChallengeId: String? = null,
    /** Base64 DER ECDSA signature over the challenge's `signingPayload`, made by the hardware key after a strong biometric. */
    val biometricSignature: String? = null,
)

@Serializable
data class BiometricChallengeRequestDto(
    val ticketId: String,
)

@Serializable
data class BiometricChallengeResponseDto(
    val biometricChallengeId: String = "",
    val expiresAt: String = "",
    val signingPayload: String = "",
)

@Serializable
data class TicketDispatchResponseDto(
    val dispatched: Boolean = false,
    val ok: Boolean = false,
    val code: String? = null,
    val message: String? = null,
    val reworkInstructionRecorded: Boolean? = null,
)

@Serializable
data class EstopRequestDto(
    val active: Boolean,
    val reason: String,
    val biometricChallengeId: String? = null,
    val biometricSignature: String? = null,
)

@Serializable
data class EstopReleaseChallengeResponseDto(
    val biometricChallengeId: String = "",
    val expiresAt: String = "",
    val signingPayload: String = "",
)

@Serializable
data class BiometricKeyRequestDto(
    val publicKey: String,
)

@Serializable
data class EstopResponseDto(
    val estop: Boolean = false,
    val estopEpoch: Int = 0,
)

@Serializable
data class ProjectDto(
    val id: String,
    val name: String? = null,
    val path: String = "",
    val defaultProvider: String? = null,
    val defaultModel: String? = null,
    val archivedAt: String? = null,
    val pinned: Boolean = false,
    val defaultBranch: String? = null,
    val defaultEffort: String? = null,
    val autonomy: String? = null,
    val github: JsonObject? = null,
    val isGitRepo: Boolean? = null,
    val projectMode: String? = null,
    val codeScopeGlobs: List<String>? = null,
)

@Serializable
data class SessionForkedFromDto(
    val sessionId: String? = null,
    val kind: String? = null,
    val turnId: String? = null,
)

@Serializable
data class SideChatRequestDto(
    val question: String? = null,
    val turnId: String? = null,
)

@Serializable
data class SideChatResponseDto(
    val sessionId: String = "",
    val session: SessionDto? = null,
    val seq: Long? = null,
)

@Serializable
data class ContextHandoffHopDto(
    val provider: String = "",
    val model: String? = null,
    val accountId: String? = null,
    val accountDisplayName: String? = null,
    val switchedAt: String? = null,
)

@Serializable
data class ContextHandoffDto(
    val seqIndex: Int = 0,
    val sources: List<ContextHandoffHopDto> = emptyList(),
    val target: ContextHandoffHopDto = ContextHandoffHopDto(),
    val updatedAt: String? = null,
)

@Serializable
data class ContextHandoffRequestDto(
    val provider: String,
    val model: String? = null,
    val accountId: JsonElement? = null,
    val effort: String? = null,
    val note: String? = null,
)

@Serializable
data class ContextHandoffResponseDto(
    val session: SessionDto? = null,
    val contextHandoff: ContextHandoffDto? = null,
    val item: JsonElement? = null,
)

@Serializable
data class SessionDto(
    val id: String,
    val projectId: String? = null,
    val title: String? = null,
    val purpose: String? = null,
    val status: String = "idle",
    val role: String? = null,
    val provider: String? = null,
    val accountId: String? = null,
    val model: String? = null,
    val archivedAt: String? = null,
    val pinnedAt: String? = null,
    val updatedAt: String? = null,
    val createdAt: String? = null,
    @SerialName("af_run") val afRun: String? = null,
    @SerialName("afRun") val afRunCamel: String? = null,
    val effort: String? = null,
    val serviceTier: String? = null,
    val forkedFrom: SessionForkedFromDto? = null,
    val autonomy: String? = null,
    val effectiveAutonomy: String? = null,
    val limitResume: JsonElement? = null,
    val sessionMode: String? = null,
    val worktreeRemovedAt: String? = null,
    val parentSessionId: String? = null,
    val rootThreadId: String? = null,
    val hostLoginInUse: JsonElement? = null,
    val contextHandoff: ContextHandoffDto? = null,
)

@Serializable
data class SessionTurnDto(
    val id: String = "",
    val sessionId: String = "",
    val threadId: String = "",
    val status: String = "",
    val stopReason: String? = null,
    val kind: String? = null,
    val startedAt: String? = null,
    val error: JsonElement? = null,
)

@Serializable
data class QueuedMessageDto(
    val id: String = "",
    val sessionId: String = "",
    val input: JsonElement? = null,
    val sender: String? = null,
    val createdAt: String = "",
    val editable: Boolean? = null,
    val state: String? = null,
)

@Serializable
data class SessionQueueResponseDto(
    val ok: Boolean? = null,
    val messages: List<QueuedMessageDto> = emptyList(),
)

@Serializable
data class SendNowQueueResponseDto(
    val ok: Boolean? = null,
    val status: String? = null,
    val sent: QueuedMessageDto? = null,
    val messages: List<QueuedMessageDto> = emptyList(),
    val turn: JsonObject? = null,
)

@Serializable
data class SessionItemDto(
    val sessionId: String = "",
    val threadId: String = "",
    val turnId: String = "",
    val position: Int = 0,
    val item: JsonElement? = null,
    val createdAt: String? = null,
    val updatedAt: String? = null,
)

@Serializable
data class SessionThreadDto(
    val id: String = "",
    val sessionId: String = "",
    val parentThreadId: String? = null,
    val parentItemId: String? = null,
    val title: String? = null,
    val agentType: String? = null,
    val createdAt: String? = null,
)

@Serializable
data class SessionDetailResponseDto(
    val session: SessionDto? = null,
    val items: List<SessionItemDto> = emptyList(),
    val threads: List<SessionThreadDto> = emptyList(),
    val turns: List<SessionTurnDto> = emptyList(),
    val queuedMessages: List<QueuedMessageDto> = emptyList(),
    val activeTodoPlan: JsonElement? = null,
    val turnTiming: JsonElement? = null,
    val workTasks: JsonObject? = null,
)

@Serializable
data class SessionFocusedTurnDto(
    val items: List<SessionItemDto> = emptyList(),
    val threads: List<SessionThreadDto> = emptyList(),
    val turns: List<SessionTurnDto> = emptyList(),
)

@Serializable
data class SessionWindowResponseDto(
    val session: SessionDto? = null,
    val items: List<SessionItemDto> = emptyList(),
    val threads: List<SessionThreadDto> = emptyList(),
    val turns: List<SessionTurnDto> = emptyList(),
    val focused: SessionFocusedTurnDto? = null,
    val earlierTurns: Int = 0,
    val hasMoreTurns: Boolean = false,
    val activeTodoPlan: JsonElement? = null,
    val turnTiming: JsonElement? = null,
    val workTasks: JsonObject? = null,
)

@Serializable
data class StopSubagentRequestDto(
    val itemId: String,
    val controlId: String,
)

@Serializable
data class StopSubagentResponseDto(
    val status: String = "",
)

@Serializable
data class OrchestratorSessionResponseDto(
    val session: SessionDto? = null,
    val seq: Long = 0L,
)

@Serializable
data class DismissInboxRequestDto(
    val ids: List<String>,
)

@Serializable
data class DismissInboxResponseDto(
    val ok: Boolean = false,
    val updated: Int = 0,
    val skippedAfIds: List<String> = emptyList(),
)

@Serializable
data class InboxItemDto(
    val id: String,
    val kind: String = "approval",
    val status: String = "open",
    val notify: String = "needs_you",
    val title: String = "",
    val body: String? = null,
    val projectId: String? = null,
    val sessionId: String? = null,
    val requestId: String? = null,
    val createdAt: String? = null,
    val securityWarning: String? = null,
)

@Serializable
data class AfWaitingDto(
    val kind: String = "none",
    val since: Long? = null,
    @SerialName("retry_at") val retryAt: Long? = null,
    val retries: Int? = null,
)

@Serializable
data class AfBoardRunReviewSlotDto(
    val id: String? = null,
    @SerialName("slot_id") val slotId: String? = null,
    val reviewer: String = "",
    val provider: String? = null,
    @SerialName("account_id") val accountId: String? = null,
    @SerialName("model_requested") val modelRequested: String? = null,
    @SerialName("model_observed") val modelObserved: String? = null,
    val effort: String? = null,
    val status: String? = null,
    val verdict: String? = null,
    val sha: String? = null,
    @SerialName("head_sha") val headSha: String? = null,
    val reason: String? = null,
    @SerialName("retry_at") val retryAt: JsonPrimitive? = null,
    @SerialName("next_check_at") val nextCheckAt: String? = null,
    val invalidated: Boolean = false,
    val seq: Int? = null,
)

@Serializable
data class AfBoardRunReviewDto(
    val floor: String? = null,
    val required: Int? = null,
    @SerialName("max_parallel") val maxParallel: Int? = null,
    val independence: String? = null,
    val round: Int? = null,
    @SerialName("max_rounds") val maxRounds: Int? = null,
    val sha: String? = null,
    @SerialName("head_sha") val headSha: String? = null,
    val slots: List<AfBoardRunReviewSlotDto> = emptyList(),
)

@Serializable
data class AfRunDto(
    val run: String,
    val project: String? = null,
    val desired: String? = null,
    @SerialName("card_state") val cardState: String = "IDLE",
    val attempt: AfAttemptDto? = null,
    val actions: List<JsonElement> = emptyList(),
    val waiting: AfWaitingDto? = null,
    val review: AfBoardRunReviewDto? = null,
)

@Serializable
data class AfAttemptDto(
    val task: String = "",
    val n: Int = 0,
)

@Serializable
data class AfCardDto(
    val key: String,
    val title: String? = null,
    val provider: String? = null,
    val run: String? = null,
    @SerialName("card_state") val cardState: String = "IDLE",
    val project: String? = null,
    val refused: String? = null,
)

@Serializable
data class AfPrDto(
    val run: String,
    val sha: String = "",
    val url: String = "",
    val merged: Boolean = false,
)

@Serializable
data class AfProjectStateDto(
    val id: String,
    val cards: List<AfCardDto> = emptyList(),
    val runs: List<AfRunDto> = emptyList(),
    val prs: List<AfPrDto> = emptyList(),
)

@Serializable
data class AfAttachBlockedDto(
    val project: String? = null,
    val card: String? = null,
    val run: String? = null,
    val code: String? = null,
    val until: String? = null,
    val count: Int? = null,
)

@Serializable
data class AfAttachDto(
    val blocked: List<AfAttachBlockedDto> = emptyList(),
)

@Serializable
data class AfStateDto(
    val projects: List<AfProjectStateDto> = emptyList(),
    val runs: List<AfRunDto> = emptyList(),
    val attach: AfAttachDto? = null,
)

@Serializable
data class RoleSessionsDto(
    val orchestrator: String? = null,
)

@Serializable
data class ProviderAccountFailoverPolicyDto(
    val backupAccountIds: List<String> = emptyList(),
    val ownerAutoRotate: JsonElement? = null,
    val proactiveSwitchRemainingPct: JsonElement? = null,
)

@Serializable
data class ProvidersSettingsDto(
    val accountFailover: Map<String, ProviderAccountFailoverPolicyDto> = emptyMap(),
)

@Serializable
data class MobileSettingsDto(
    val allowConversationAccountSwitch: Boolean = false,
)

@Serializable
data class ResponseStyleSettingsDto(
    val preset: String? = null,
    val customText: String = "",
)

@Serializable
data class CompactionSettingsDto(
    val autoCompactThresholdPercent: Int? = null,
)

@Serializable
data class FollowupsSettingsDto(
    val enabled: Boolean = true,
    val sendOnClick: Boolean = false,
)

@Serializable
data class ModelsSettingsDto(
    val favorites: List<JsonObject> = emptyList(),
    val hidden: Map<String, List<String>> = emptyMap(),
)

@Serializable
data class AutonomySettingsDto(
    val ownerCap: String? = null,
    val unattendedCap: String? = null,
    val default: String? = null,
)

@Serializable
data class DeskSettingsDto(
    val providers: ProvidersSettingsDto = ProvidersSettingsDto(),
    val mobile: MobileSettingsDto = MobileSettingsDto(),
    val autonomy: AutonomySettingsDto? = null,
    val responseStyle: ResponseStyleSettingsDto? = null,
    val compaction: CompactionSettingsDto? = null,
    val autoCompactThresholdPercent: Int? = null,
    val followups: FollowupsSettingsDto = FollowupsSettingsDto(),
    val models: ModelsSettingsDto = ModelsSettingsDto(),
)

@Serializable
data class ProviderAccountDetailDto(
    val id: String = "",
    val providerKind: String = "",
    val label: String = "",
    val authMode: String = "subscription_cli",
    val profileIsolation: String? = null,
    val enabled: Boolean = true,
    val priority: Int = 0,
    val archivedAt: String? = null,
    val defaultDisplayNumber: Int? = null,
    val displayAlias: String? = null,
    val authGeneration: Long? = null,
)

@Serializable
data class ProviderAccountUsageMetaDto(
    val fetchedAt: String? = null,
    val validity: String? = null,
    val unavailableReason: String? = null,
)

@Serializable
data class ProviderAccountQuotaSnapshotDto(
    val windows: List<RateLimitWindowDto> = emptyList(),
    val worstRemainingPercent: Double? = null,
    val status: String = "unknown",
    val resetsAt: String? = null,
)

@Serializable
data class ProviderAccountStatusDto(
    val accountId: String = "",
    val authState: String = "unknown",
    val verificationState: String? = null,
    val isolationStatus: String? = null,
    val failureClass: String? = null,
    val lastCheckedAt: String? = null,
    val quotaSnapshot: ProviderAccountQuotaSnapshotDto? = null,
    val usage: ProviderAccountUsageMetaDto? = null,
)

@Serializable
data class ProviderAccountEnvelopeDto(
    val id: String = "",
    val account: ProviderAccountDetailDto = ProviderAccountDetailDto(),
    val status: ProviderAccountStatusDto? = null,
)

@Serializable
data class ProviderAccountsResponseDto(
    val accounts: List<ProviderAccountEnvelopeDto> = emptyList(),
    val mobileAllowAccountManagement: Boolean = false,
    val accountCapabilitiesByProvider: Map<String, ProviderAccountCapabilitiesDto> = emptyMap(),
)

@Serializable
data class CapabilityEntryDto(
    val state: String = "",
    val reason: String? = null,
)

@Serializable
data class ProjectMaterialKindsDto(val projectId: String, val items: List<ProjectMaterialKindDto>)

@Serializable
data class ProjectMaterialKindDto(
    val projectId: String,
    val kind: String,
    val title: String = "",
    val excerpt: String = "",
)

@Serializable
data class CapabilitiesSnapshotDto(
    val schema: Int = 0,
    val items: Map<String, CapabilityEntryDto> = emptyMap(),
)

@Serializable
data class ProviderDescriptorDto(
    val id: String = "",
    val displayName: String = "",
    val aliases: List<String> = emptyList(),
    val loginCommand: String? = null,
    val capabilities: ProviderAccountCapabilitiesDto = ProviderAccountCapabilitiesDto(),
)

@Serializable
data class SnapshotResponseDto(
    val seq: Long = 0L,
    val serverVersion: String = "",
    val generatedAt: String = "",
    val settings: DeskSettingsDto? = null,
    val projects: List<ProjectDto> = emptyList(),
    val sessions: List<SessionDto> = emptyList(),
    val inbox: List<InboxItemDto> = emptyList(),
    val roleSessions: RoleSessionsDto? = null,
    val af: AfStateDto? = null,
    val hostMode: String? = null,
    val capabilities: CapabilitiesSnapshotDto? = null,
    val providers: List<ProviderDescriptorDto> = emptyList(),
    val runner: SnapshotRunnerDto? = null,
)

@Serializable
data class SnapshotRunnerDto(
    val providers: List<RunnerProviderDto> = emptyList(),
)

@Serializable
data class OmittedModelReasonDto(
    val reason: String = "",
    val count: Int = 0,
    val samples: List<String>? = null,
)

@Serializable
data class RunnerProviderDto(
    val id: String = "",
    val capabilities: RunnerCapabilitiesDto? = null,
    val displayName: String? = null,
)

@Serializable
data class RunnerCapabilitiesDto(
    val compact: Boolean? = null,
    val liveTodoStream: Boolean? = null,
    val liveSubagentStream: Boolean? = null,
    val discoveryStatus: String? = null,
    val discoveryError: String? = null,
    val discoveryFailureKind: String? = null,
    val omittedModelCount: Int? = null,
    val omittedModelReasons: List<OmittedModelReasonDto>? = null,
    val fetchedAt: String? = null,
)

@Serializable
data class ProviderModelsResponseDto(
    val providers: List<RunnerProviderDto> = emptyList(),
)

@Serializable
data class RoomMemberDto(
    val botId: String = "",
    val ordinal: Int = 0,
    val displayName: String? = null,
    val role: String? = null,
    val provider: String? = null,
    val model: String? = null,
    val state: String? = null,
    val avatarSeed: String? = null,
)

@Serializable
data class BotToolEventDto(
    val kind: String? = null,
    val type: String? = null,
    val name: String? = null,
    val detail: String? = null,
    val tool: String? = null,
    val actionClass: String? = null,
    val summary: String? = null,
    val status: String? = null,
    val skill: String? = null,
) {
    fun toActivityInput(): BotToolEventInput = BotToolEventInput(
        kind = kind,
        type = type,
        name = name,
        detail = detail,
        tool = tool,
        actionClass = actionClass,
        summary = summary,
        status = status,
        skill = skill,
    )
}

object BotToolEventListSerializer : KSerializer<List<BotToolEventDto>> {
    private val delegate = ListSerializer(BotToolEventDto.serializer())
    override val descriptor: SerialDescriptor = delegate.descriptor

    override fun serialize(encoder: Encoder, value: List<BotToolEventDto>) {
        delegate.serialize(encoder, value)
    }

    override fun deserialize(decoder: Decoder): List<BotToolEventDto> {
        val jsonDecoder = decoder as? JsonDecoder ?: return delegate.deserialize(decoder)
        return decodeFromElement(jsonDecoder.decodeJsonElement())
    }

    fun decodeFromElement(element: JsonElement?): List<BotToolEventDto> {
        val array = element as? JsonArray ?: return emptyList()
        return array.mapNotNull { entry ->
            when (entry) {
                is JsonObject -> BotToolEventDto(
                    kind = entry.safeString("kind"),
                    type = entry.safeString("type"),
                    name = entry.safeString("name"),
                    detail = entry.safeString("detail"),
                    tool = entry.safeString("tool"),
                    actionClass = entry.safeString("actionClass"),
                    summary = entry.safeString("summary"),
                    status = entry.safeString("status"),
                    skill = entry.safeString("skill"),
                )
                is JsonPrimitive -> entry.takeIf { it.isString }?.contentOrNull
                    ?.trim()
                    ?.takeIf { it.isNotEmpty() }
                    ?.let { toolName -> BotToolEventDto(tool = toolName, name = toolName) }
                else -> null
            }
        }
    }

    private fun JsonObject.safeString(key: String): String? {
        val prim = this[key] as? JsonPrimitive ?: return null
        if (prim is JsonNull) return null
        return prim.contentOrNull
    }
}

@Serializable
data class ExecutionHoldDto(val reason: String? = null, val clientMessageId: String? = null)

@Serializable
data class RoomMessageDto(
    val messageId: String = "",
    val msgId: String = "",
    val roomId: String = "",
    val senderRole: String = "",
    val originClass: String = "",
    val senderBotId: String? = null,
    val authorRef: String? = null,
    val content: String = "",
    val bodyText: String = "",
    val hop: Int? = null,
    val turnSeq: Int? = null,
    val seqOrder: Int? = null,
    val handoffTo: String? = null,
    val handoffSummary: String? = null,
    val inRoomHandoff: Boolean? = null,
    val qaRequestId: String? = null,
    val provider: String? = null,
    val model: String? = null,
    val status: String? = null,
    val createdAt: Long? = null,
    val contentRevision: Long? = null,
    val durationMs: Long? = null,
    val elapsedMs: Long? = null,
    @Serializable(with = BotToolEventListSerializer::class)
    val toolEvents: List<BotToolEventDto> = emptyList(),
    @Serializable(with = BotToolEventListSerializer::class)
    val toolCalls: List<BotToolEventDto> = emptyList(),
    val executionHold: ExecutionHoldDto? = null,
)

@Serializable
data class RoomDto(
    val roomId: String,
    val name: String = "",
    val mode: String = "",
    val coordinatorBotId: String? = null,
    val state: String = "",
    val turnOwner: String? = null,
    val turnSeq: Int = 0,
    val hopCount: Int? = null,
    val hops: Int = 0,
    val maxHops: Int = 0,
    val standupNextIndex: Int = 0,
    val policyEpoch: Int = 1,
    val taint: Int = 0,
    val starterPrompt: String? = null,
    val haltReason: String? = null,
    val haltedReason: String? = null,
    val activeChainId: String? = null,
    val activeChainStatus: String = "",
    val activeChainTokensUsed: Long? = null,
    val activeChainTokenBudget: Long? = null,
    val chainTokenBudget: Long? = null,
    val interruptRequested: Boolean = false,
    val inRoomHandoff: Boolean = false,
    val memberCount: Int = 0,
    val members: List<String> = emptyList(),
    val memberDetails: List<RoomMemberDto> = emptyList(),
    val messages: List<RoomMessageDto> = emptyList(),
    val qaRequests: List<JsonElement> = emptyList(),
    val handoffs: List<JsonElement> = emptyList(),
    val ownerCards: List<JsonElement> = emptyList(),
    val workspacePath: String? = null,
    val workspaceLabel: String? = null,
)

@Serializable
data class RoomsResponseDto(
    val rooms: List<RoomDto> = emptyList(),
    val items: List<RoomDto> = emptyList(),
)

@Serializable
data class RoomMessagesPageResponseDto(
    val roomId: String = "",
    val messages: List<RoomMessageDto> = emptyList(),
    val items: List<RoomMessageDto> = emptyList(),
    val hasMore: Boolean = false,
    val nextBeforeSeq: JsonElement? = null,
    val totalCount: Int? = null,
)

@Serializable
data class CreateRoomRequestDto(
    val name: String,
    val mode: String = "coordinator",
    val botIds: List<String>,
    val memberBotIds: List<String> = botIds,
    val members: List<String> = botIds,
    val maxHops: Int? = null,
    val coordinatorBotId: String? = null,
    val starterPrompt: String? = null,
)

@Serializable
data class PatchRoomRequestDto(
    val name: String? = null,
    val botIds: List<String>? = null,
    val memberBotIds: List<String>? = botIds,
    val members: List<String>? = botIds,
    val mode: String? = null,
    val maxHops: Int? = null,
    val coordinatorBotId: String? = null,
    val turnSeq: Int? = null,
)

@Serializable
data class RoomReplyTargetDto(
    val mode: String,
    val botId: String? = null,
)

@Serializable
data class SendRoomMessageRequestDto(
    val clientMessageId: String,
    val roomSendScope: String,
    val content: String,
    val turnSeq: Int? = null,
    val attachments: List<ChatAttachmentUploadDto>? = null,
    val sendMode: String? = null,
    val resume: Boolean? = null,
    val deepDrill: Boolean? = null,
    val replyTarget: RoomReplyTargetDto? = null,
)

@Serializable
data class StopRoomRequestDto(
    val reason: String? = null,
    val botId: String? = null,
)

@Serializable
data class CommitRoomCardRequestDto(
    val actionKind: String,
    val optionId: String? = null,
    val params: JsonObject? = null,
)

@Serializable
data class DiffFileDto(
    val path: String,
    val change: String = "modify",
    val additions: Int = 0,
    val deletions: Int = 0,
    val binary: Boolean = false,
    val patch: String = "",
)

@Serializable
data class DiffRequestDto(
    val kind: String = "session",
)

@Serializable
data class DiffResultDto(
    val files: List<DiffFileDto> = emptyList(),
    val riskBriefing: JsonElement? = null,
)

@Serializable
data class WorktreeConflictSessionDto(
    val id: String = "",
    val title: String = "",
)

@Serializable
data class WorktreeConflictPairDto(
    val sessionA: WorktreeConflictSessionDto = WorktreeConflictSessionDto(),
    val sessionB: WorktreeConflictSessionDto = WorktreeConflictSessionDto(),
    val sameWorktree: Boolean = false,
    val overlappingPaths: List<String> = emptyList(),
    val overlappingCount: Int = 0,
)

@Serializable
data class WorktreeConflictsResponseDto(
    val conflicts: List<WorktreeConflictPairDto> = emptyList(),
)

@Serializable
data class ManagedRunDto(
    val runId: String = "",
    val cardState: String = "",
    val runDoneVerified: Boolean = false,
)

@Serializable
data class HarnessRunProgressDto(
    val runId: String = "",
    val managedRun: ManagedRunDto = ManagedRunDto(),
)

@Serializable
data class QaArtifactDto(
    val artifactId: String,
    val kind: String = "",
    val mimeType: String = "",
    val sha256: String = "",
    val capturedAt: String = "",
)

@Serializable
data class QaEvidenceRecordDto(
    val evidenceId: String = "",
    val runId: String? = null,
    val artifacts: List<QaArtifactDto> = emptyList(),
)

@Serializable
data class QaEvidenceListDto(
    val records: List<QaEvidenceRecordDto> = emptyList(),
)

@Serializable(with = ChatModelsResponseDtoSerializer::class)
data class ChatModelsResponseDto(
    val models: List<ChatModelOption> = emptyList(),
    val dropped: DroppedModelsSummary = DroppedModelsSummary.EMPTY,
)

@Serializable
private data class ChatModelsWireSurrogate(
    val models: List<ChatModelOption> = emptyList(),
)

object ChatModelsResponseDtoSerializer : KSerializer<ChatModelsResponseDto> {
    private val surrogate = ChatModelsWireSurrogate.serializer()
    override val descriptor: SerialDescriptor = surrogate.descriptor

    override fun serialize(encoder: Encoder, value: ChatModelsResponseDto) {
        encoder.encodeSerializableValue(surrogate, ChatModelsWireSurrogate(models = value.models))
    }

    override fun deserialize(decoder: Decoder): ChatModelsResponseDto {
        val jsonDecoder = decoder as? JsonDecoder ?: run {
            val decoded = decoder.decodeSerializableValue(surrogate)
            val list = ArrayList(decoded.models)
            ChatModelDroppedRegistry.record(list, DroppedModelsSummary.EMPTY)
            return ChatModelsResponseDto(models = list)
        }
        val root = jsonDecoder.decodeJsonElement() as? JsonObject
            ?: throw SerializationException("Expected JSON object for ChatModelsResponseDto")
        val modelsArray = root["models"] as? JsonArray
            ?: throw SerializationException("Expected 'models' JSON array in ChatModelsResponseDto")
        val validModels = ArrayList<ChatModelOption>()
        val droppedEntries = ArrayList<DroppedModelEntry>()
        val seenDroppedKeys = HashSet<String>()

        fun addDropped(accountId: String?, provider: String?, model: String?) {
            val cleanAccountId = accountId?.trim()?.takeIf { it.isNotEmpty() }
            val cleanProvider = provider?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
            val cleanModel = model?.trim().orEmpty()
            val dedupeKey = if (cleanModel.isNotEmpty()) {
                "${cleanAccountId.orEmpty()}:${cleanProvider.orEmpty()}:$cleanModel"
            } else {
                ""
            }
            if (dedupeKey.isNotEmpty() && !seenDroppedKeys.add(dedupeKey)) {
                return
            }
            droppedEntries.add(
                DroppedModelEntry(
                    id = cleanModel,
                    provider = cleanProvider,
                    accountId = cleanAccountId,
                    reason = DroppedModelsSummary.UNREADABLE_REASON_KO,
                ),
            )
        }

        modelsArray.forEach { element ->
            val decoded = runCatching {
                jsonDecoder.json.decodeFromJsonElement(ChatModelOption.serializer(), element)
            }.getOrNull()
            if (decoded != null && decoded.provider.isNotBlank() && decoded.model.isNotBlank()) {
                validModels.add(decoded)
            } else {
                val obj = element as? JsonObject
                addDropped(
                    accountId = stringField(obj, "accountId"),
                    provider = stringField(obj, "provider"),
                    model = stringField(obj, "model"),
                )
            }
        }

        val totalCount = droppedEntries.size
        val byProvider = LinkedHashMap<String, Int>()
        droppedEntries.forEach { entry ->
            val key = entry.provider ?: return@forEach
            byProvider[key] = (byProvider[key] ?: 0) + 1
        }
        val summary = if (totalCount > 0) {
            DroppedModelsSummary(
                count = totalCount,
                entries = droppedEntries.toList(),
                byProvider = byProvider.toMap(),
                fallbackReason = DroppedModelsSummary.UNREADABLE_REASON_KO,
            )
        } else {
            DroppedModelsSummary.EMPTY
        }
        ChatModelDroppedRegistry.record(validModels, summary)
        return ChatModelsResponseDto(models = validModels, dropped = summary)
    }

    private fun stringField(obj: JsonObject?, key: String): String? {
        val primitive = obj?.get(key) as? JsonPrimitive ?: return null
        if (!primitive.isString) return null
        return primitive.content.trim().takeIf { it.isNotEmpty() }
    }
}

@Serializable
data class ChatModelSelectionDto(
    val accountId: String,
    val model: String,
    val effort: JsonElement? = null,
    val serviceTier: JsonElement? = null,
)

@Serializable
data class ChatAttachmentUploadDto(
    val name: String,
    val mimeType: String,
    val dataBase64: String,
)

@Serializable
data class SendMessageInputDto(
    val text: String,
    val attachments: List<ChatAttachmentUploadDto>? = null,
)

@Serializable
data class QuoteRefDto(
    val sessionId: String,
    val itemId: String,
    val contentRevision: Long,
    val contentSha256: String,
)

@Serializable
data class SendMessageRequestDto(
    val input: SendMessageInputDto,
    val whenBusy: String = "queue",
    val modelSelection: ChatModelSelectionDto? = null,
    val quoteRefs: List<QuoteRefDto>? = null,
    val excludeMemoryIds: List<String>? = null,
    val clientMessageId: String? = null,
    val serviceTier: String? = null,
)

@Serializable
data class SendMessageResponseDto(
    val status: String = "sent",
    val sessionId: String? = null,
    val plannedMemoryIds: List<String>? = null,
    val duplicate: Boolean? = null,
)

@Serializable
data class HomeProjectRequestDto(
    val content: String,
    val targetProjectId: String? = null,
    val projectName: String? = null,
    val targetEpoch: String? = null,
    val homeMessageId: String? = null,
    val requestId: String? = null,
    val whenBusy: String? = null,
)

@Serializable
data class ConfirmHomeProjectRequestDto(
    val content: String,
    val targetProjectId: String,
    val targetEpoch: String,
)

@Serializable
data class HomeProjectCandidateDto(
    val projectId: String = "",
    val projectName: String? = null,
    val name: String? = null,
    val targetEpoch: String = "",
)

@Serializable
data class HomeProjectRequestResponseDto(
    val kind: String = "",
    val bindingId: String = "",
    val homeMessageId: String = "",
    val projectId: String? = null,
    val sessionId: String? = null,
    val reason: String? = null,
    val candidates: List<HomeProjectCandidateDto> = emptyList(),
    val wakes: Int = 0,
)

@Serializable
data class UsageTotalsDto(
    val inputTokens: Long = 0L,
    val outputTokens: Long = 0L,
    val cacheReadTokens: Long = 0L,
    val cacheWriteTokens: Long = 0L,
    val reasoningTokens: Long = 0L,
    val totalTokens: Long = 0L,
    val costUsd: Double? = null,
    val resolvedCostUsd: Double? = null,
    val costStatus: String = "",
    val estimatedCostUsd: Double? = null,
    val turns: Int = 0,
    val unpricedTurns: Int = 0,
)

@Serializable
data class SessionUsageDto(
    val sessionId: String,
    val contextUsage: SessionContextDto? = null,
    val completionChecks: JsonElement? = null,
)

@Serializable
data class ComposerSlashCommandDto(
    val name: String,
    val kind: String,
    val description: String = "",
    val provider: String? = null,
    val argumentHint: String? = null,
)

@Serializable
data class ComposerFolderEntryDto(
    val path: String,
    val kind: String,
)

@Serializable
data class ComposerFolderFilesDto(
    val entries: List<ComposerFolderEntryDto>,
)

@Serializable
data class BotPinnedSkillDto(
    val skillId: String,
    val name: String? = null,
)

@Serializable
data class BotPinnedSkillsDto(
    val botId: String,
    val skills: List<BotPinnedSkillDto>,
)

@Serializable
data class SessionContextDto(
    val usageStatus: String,
    val usedTokens: Long? = null,
    val remainingTokens: Long? = null,
    val contextWindowTokens: Long? = null,
    val usedPercent: Double? = null,
    val model: String? = null,
    val compaction: SessionCompactionDto? = null,
)

@Serializable
data class SessionIdleCompactionDto(
    val owner: String? = null,
    val source: String? = null,
    val minUsedPercent: Int? = null,
    val minUsedTokens: Long? = null,
    val cacheLifetimeMs: Long? = null,
    val wouldTrigger: Boolean? = null,
    val blockedReason: String? = null,
    val idleCompactCount: Long = 0L,
)

@Serializable
data class SessionCompactionDto(
    val owner: String? = null,
    val source: String? = null,
    val inheritedFrom: String? = null,
    val thresholdPercent: Int? = null,
    val thresholdTokens: Long? = null,
    val wouldTrigger: Boolean? = null,
    val recentMessagesWindow: Int? = null,
    val scope: String? = null,
    val conversationId: String? = null,
    val autoCompactCount: Long = 0L,
    val manualCompactCount: Long = 0L,
    val totalCompactCount: Long = 0L,
    val deskCompactCount: Long = 0L,
    val providerCompactCount: Long = 0L,
    val countStatus: String? = null,
    val idle: SessionIdleCompactionDto? = null,
)

@Serializable
data class UsageReportDto(
    val from: String = "",
    val to: String = "",
    val timezone: String = "UTC",
    val days: List<String> = emptyList(),
    val totals: UsageTotalsDto = UsageTotalsDto(),
    val previousTotals: UsageTotalsDto? = null,
    val series: Map<String, List<UsageSeriesDto>> = emptyMap(),
    val topSessions: List<UsageSessionRowRefDto> = emptyList(),
    val billing: Map<String, String> = emptyMap(),
    val byDay: List<UsageBucketDto> = emptyList(),
    val byAccount: List<UsageAccountBucketDto>? = null,
    val dailyByAccount: List<UsageDailyAccountRowDto>? = null,
)

@Serializable
data class UsageAccountBucketDto(
    val key: String = "",
    val hostId: String? = null,
    val provider: String = "",
    val accountId: String = "",
    val label: String = "",
    val accountSource: String? = null,
    val totals: UsageTotalsDto = UsageTotalsDto(),
)

@Serializable
data class UsageDailyAccountRowDto(
    val date: String = "",
    val hostId: String? = null,
    val provider: String = "",
    val accountId: String = "",
    val label: String = "",
    val accountSource: String? = null,
    val totals: UsageTotalsDto = UsageTotalsDto(),
)

@Serializable
data class UsageBucketDto(
    val key: String = "",
    val label: String = "",
    val totals: UsageTotalsDto = UsageTotalsDto(),
)

@Serializable
data class UsageSessionRowRefDto(
    val provider: String = "",
    val model: String = "",
)

@Serializable
data class UsageSeriesDto(
    val key: String = "",
    val label: String = "",
    val costUsd: Double = 0.0,
    val resolvedCostUsd: Double? = null,
    val costStatus: String = "",
    val unpricedTurns: Int = 0,
    val tokens: Long = 0L,
    val turns: Int = 0,
    val dailyCostUsd: List<Double> = emptyList(),
    val dailyResolvedCostUsd: List<Double?> = emptyList(),
    val dailyTokens: List<Long> = emptyList(),
)

@Serializable
data class RateLimitWindowDto(
    val provider: String = "",
    val accountId: String? = null,
    val accountLabel: String? = null,
    val windowId: String = "",
    val label: String = "",
    val status: String = "ok",
    val usedPercent: Double? = null,
    val usedPercentAt: String? = null,
    val resetsAt: String? = null,
    val windowMinutes: Int? = null,
    val observedAt: String? = null,
    val stale: Boolean = false,
)

@Serializable
data class RateLimitsDto(
    val windows: List<RateLimitWindowDto> = emptyList(),
    val warnPercent: Int? = null,
    val summary: SubscriptionSummaryDto? = null,
)

@Serializable
data class SubscriptionSummaryDto(
    val refreshAfterSeconds: Int,
    val entries: List<SubscriptionLimitDto>,
)

@Serializable
data class SubscriptionLimitDto(
    val provider: String,
    val accountId: String,
    val displayName: String,
    val accountLabel: String? = null,
    val source: String,
    val state: String,
    val remainingPercent: Int? = null,
    val observedAt: String? = null,
    val resetsAt: String? = null,
    val windowId: String? = null,
    val unavailableReason: String? = null,
    val nextFetchAllowedAt: String? = null,
    val minIntervalSeconds: Int? = null,
    val manualRefreshAllowed: Boolean = false,
)

@Serializable
data class UsageBudgetDto(
    val id: String = "",
    val projectId: String? = null,
    val period: String = "daily",
    val limitUsd: Double = 0.0,
    val warnAtPercent: Int = 80,
    val enabled: Boolean = true,
)

@Serializable
data class BudgetStatusDto(
    val budget: UsageBudgetDto = UsageBudgetDto(),
    val spentUsd: Double = 0.0,
    val percent: Double = 0.0,
    val state: String = "ok",
)

@Serializable
data class BudgetsDto(
    val budgets: List<BudgetStatusDto> = emptyList(),
)

@Serializable
data class IncidentsOverviewDto(
    val drafts: JsonElement? = null,
    val incidents: JsonElement? = null,
    val privateDrafts: JsonElement? = null,
    val unobserved: JsonElement? = null,
    val envOnly: JsonElement? = null,
    val publishSupported: JsonElement? = null,
)

@Serializable
data class SignOutResponseDto(
    val ok: Boolean = false,
)

@Serializable
data class AfActRequestDto(
    val project: String,
    val run: String,
    val op: String,
    val index: Int,
    @SerialName("action_key") val actionKey: String,
    val choice: String? = null,
    @SerialName("choice_key") val choiceKey: String? = null,
    val text: String? = null,
)

@Serializable
data class ResolveInboxRequestDto(
    val status: String = "resolved",
    val note: String? = null,
)

@Serializable
data class AfOperationRequestDto(
    val mode: String? = null,
    val project: String? = null,
    val run: String? = null,
)

@Serializable
data class AfOperationResponseDto(
    val code: Int? = null,
    val stdout: String = "",
    val stderr: String = "",
    val timedOut: Boolean = false,
)

@Serializable
data class BotGenUiBlocksResponseDto(
    val blocks: List<JsonObject>? = null,
)

@Serializable
data class GenUiSubmitRequestDto(
    val values: Map<String, String>,
)

@Serializable
data class GenUiSubmitResponseDto(
    val blockId: String = "",
    val approvalId: String = "",
    val cardId: String = "",
    val runId: String? = null,
    val actionClass: String = "",
    val payloadSha256: String = "",
    val policyEpoch: Long = 0L,
    val expiresAt: JsonPrimitive? = null,
)

@Serializable
data class MobileDeviceDto(
    val id: String,
    val label: String = "",
    val scope: String = "",
    @SerialName("last_seen_at") val lastSeenAt: String = "",
    @SerialName("is_current") val isCurrent: Boolean = false,
    val biometricKeyRegistered: Boolean = false,
)

@Serializable
data class PushEnabledDto(
    val apns: Boolean = false,
    val fcm: Boolean = false,
)

@Serializable
data class MobileDevicesResponseDto(
    val devices: List<MobileDeviceDto> = emptyList(),
    val push: PushEnabledDto = PushEnabledDto(),
)

@Serializable
data class RevokeDeviceResponseDto(
    val revoked: Boolean = false,
    val id: String = "",
)

@Serializable
data class PushQuietHoursDto(
    val enabled: Boolean,
    val start: String,
    val end: String,
    val timezone: String,
)

@Serializable
data class PushTokenRequestDto(
    val platform: String,
    val token: String,
    val quietHours: PushQuietHoursDto? = null,
)

@Serializable
data class PushTokenResponseDto(
    val registered: Boolean = false,
    val platform: String = "",
    val serverPushEnabled: Boolean = false,
)

@Serializable
data class PushTokenRemovedDto(
    val removed: Boolean = false,
)

@Serializable
data class BotChatMessageDto(
    val messageId: String = "",
    val conversationId: String = "",
    val botId: String = "",
    val seq: Int = 0,
    val role: String = "assistant",
    val content: String = "",
    val linkedRunId: String? = null,
    val linkedApprovalId: String? = null,
    val createdAt: Long = 0L,
    val contentRevision: Long? = null,
    val phase: String? = null,
    val isFinal: Boolean? = null,
    @Serializable(with = BotToolEventListSerializer::class)
    val toolEvents: List<BotToolEventDto> = emptyList(),
    @Serializable(with = BotToolEventListSerializer::class)
    val toolCalls: List<BotToolEventDto> = emptyList(),
)

@Serializable
data class BotChatMessagesResponseDto(
    val ok: Boolean = false,
    val conversationId: String? = null,
    val botId: String = "",
    val messages: List<BotChatMessageDto> = emptyList(),
)

@Serializable
data class BotChatSendRequestDto(
    val prompt: String,
    val content: String = prompt,
    val conversationId: String? = null,
    val clientMessageId: String? = null,
    val modelSelection: ChatModelSelectionDto? = null,
    val attachments: List<ChatAttachmentUploadDto>? = null,
    val deepDrill: Boolean? = null,
)

@Serializable
data class BotChatSendResponseDto(
    val ok: Boolean = false,
    val conversationId: String = "",
    val userMessage: BotChatMessageDto? = null,
    val assistantMessage: BotChatMessageDto? = null,
    val pendingApproval: JsonElement? = null,
    val pendingApprovals: List<JsonElement> = emptyList(),
)

@Serializable
data class BotConversationStopResponseDto(
    val ok: Boolean,
    val botId: String,
    val conversationId: String,
)

@Serializable
data class BotRunPromptRequestDto(
    val prompt: String,
)

@Serializable
data class BotRunCreatedDto(
    val runId: String = "",
)

@Serializable
data class BotRunPromptResponseDto(
    val runId: String? = null,
    val run: BotRunCreatedDto? = null,
) {
    val resolvedRunId: String?
        get() = runId?.takeIf { it.isNotBlank() } ?: run?.runId?.takeIf { it.isNotBlank() }
}

@Serializable
class EmptyJsonBodyDto

@Serializable
data class HostStatusDto(
    val mode: String = "normal",
    val headlessHost: Boolean = false,
    val canResume: Boolean = false,
    val instanceId: String = "",
    val desktopConnected: Boolean? = null,
    val hostResources: HostResourcesSnapshotDto? = null,
    val servers: List<HostLocalServerDto>? = null,
)

@Serializable
data class HostResumeResponseDto(
    val ok: Boolean = false,
    val mode: String = "normal",
    val restarting: Boolean = false,
)

@Serializable
data class QaJobArtifactDto(
    val artifactId: String = "",
    val kind: String = "",
    val relPath: String = "",
    val sha256: String = "",
    val bytes: Long = 0L,
    val mimeType: String? = null,
)

@Serializable
data class QaTestResultDto(
    val id: String = "",
    val testId: String = "",
    val name: String = "",
    val status: String = "unknown",
    val durationMs: Long = 0L,
    val message: String? = null,
)

@Serializable
data class QaJobResultDto(
    val status: String = "unknown",
    val code: String? = null,
    val builtCommitSha: String = "",
    val artifactSha256: String? = null,
    val installedSha256: String? = null,
    val appQaRunId: String? = null,
    val deviceId: String? = null,
    val deviceName: String? = null,
    val osVersion: String? = null,
    val requiredTestIds: List<String> = emptyList(),
    val tests: List<QaTestResultDto> = emptyList(),
    val failedStep: String? = null,
    val resultSha256: String = "",
    val isAfRunDone: Boolean = false,
)

@Serializable
data class QaBindingChainDto(
    val approvedSha: String = "",
    val checkoutSha: String = "",
    val builtSha: String = "",
    val installedSha: String = "",
    val runId: String = "",
    val matched: Boolean = false,
)

@Serializable
data class QaAttemptDto(
    val requestId: String = "",
    val platform: String = "android",
    val attempt: Int = 1,
    val state: String = "queued",
    val cause: String = "initial",
    val cancelRequestedAt: String? = null,
    val result: QaJobResultDto? = null,
    val artifacts: List<QaJobArtifactDto> = emptyList(),
    val reasonCode: String? = null,
    val bindingChain: QaBindingChainDto? = null,
)

@Serializable
data class QaRequestDto(
    val requestId: String = "",
    val projectId: String = "",
    val afRun: String = "",
    val cardKey: String = "",
    val afRequestId: String? = null,
    val commitSha: String = "",
    val suiteId: String = "",
    val suiteVersion: String = "",
    val requiredPlatforms: List<String> = emptyList(),
    val payloadSha256: String = "",
    val state: String = "draft",
    val approvedBy: String? = null,
    val approvedAt: String? = null,
    val attempts: List<QaAttemptDto> = emptyList(),
    val botProseNote: String? = null,
    val participants: List<String> = emptyList(),
    val requestedByBotId: String? = null,
    val botNote: String? = null,
    val discardedAt: String? = null,
    val nodeOnline: Boolean? = null,
)

@Serializable
data class QaRequestsResponseDto(
    val requests: List<QaRequestDto> = emptyList(),
)

@Serializable
data class QaApproveRequestDto(
    val expectedPayloadSha256: String,
)

@Serializable
data class McpInstallDto(
    val installId: String,
    val catalogId: String = "",
    val titleKo: String = "",
    val name: String = "",
    val transport: String = "stdio",
    val riskTier: String = "read_only",
    val pinnedVersion: String = "",
    val enabled: Boolean = false,
    val targetBotIds: List<String> = emptyList(),
    val lastTestOk: Boolean? = null,
    val lastToolCount: Int? = null,
    val authKind: String = "none",
)

@Serializable
data class McpInstallsResponseDto(
    val installs: List<McpInstallDto> = emptyList(),
)

@Serializable
data class McpInstallEnvelopeDto(
    val install: McpInstallDto,
)

@Serializable
data class McpInstallToggleRequestDto(
    val enabled: Boolean,
    val botId: String,
)

@Serializable
data class OutboundSendPreviewDto(
    val connectorId: String = "",
    val kind: String = "slack",
    val accountLabel: String = "",
    val recipientsOrTarget: List<String> = emptyList(),
    val subject: String? = null,
    val bodyPreview: String = "",
    val attachmentCount: Int = 0,
    val attachmentSha256s: List<String> = emptyList(),
    val threadId: String? = null,
    val payloadSha256: String = "",
    @SerialName(OUTBOUND_SEND_PREVIEW_WIRE_KEY)
    val wire: JsonObject? = null,
)

@Serializable
data class BotCapabilityDto(
    val botId: String = "",
    val capability: String = "",
    val scopeJson: String = "{}",
)

@Serializable
data class BotRoutineMetaDto(
    val title: String? = null,
    val name: String? = null,
    val promptMd: String? = null,
    val cron: String? = null,
    val scheduleExpr: String? = null,
    val scheduleMode: String? = null,
    val scheduleKind: String? = null,
    val timeOfDay: String? = null,
    @Serializable(with = FlexibleDaysOfWeekListSerializer::class)
    val daysOfWeek: List<Int>? = null,
    val dayOfMonth: Int? = null,
    val intervalMinutes: Int? = null,
    val intervalHours: Int? = null,
    val timezone: String? = null,
    val timezoneRule: String? = null,
    val deepDrill: Boolean? = null,
    val executionMode: String? = null,
)

@Serializable
data class BotRoutineDto(
    val routineId: String,
    val botId: String? = null,
    val botName: String? = null,
    val triggerKind: String = "schedule",
    val state: String = "enabled",
    val paused: Boolean? = null,
    val watchDisabled: Boolean = false,
    val consecutiveErrors: Int = 0,
    val lastTickResult: String? = null,
    val lastTickAt: Long? = null,
    val needsYouCardId: String? = null,
    val title: String? = null,
    val promptMd: String? = null,
    val cron: String? = null,
    val timeOfDay: String? = null,
    @Serializable(with = FlexibleDaysOfWeekListSerializer::class)
    val daysOfWeek: List<Int>? = null,
    val dayOfMonth: Int? = null,
    val intervalMinutes: Int? = null,
    val intervalHours: Int? = null,
    val timezone: String? = null,
    val timezoneRule: String? = null,
    val scheduleMode: String? = null,
    val scheduleSummary: String? = null,
    val deepDrill: Boolean? = null,
    val botExecutionMode: String? = null,
    val nextRunAtMs: Long? = null,
    val workflowId: String? = null,
    val meta: BotRoutineMetaDto? = null,
)

@Serializable
data class BotDetailResponseDto(
    val bot: BotDto,
    val estopActive: Boolean = false,
    val capabilities: List<BotCapabilityDto> = emptyList(),
    val routines: List<BotRoutineDto> = emptyList(),
    val executionMode: String? = null,
)

@Serializable
data class PatchBotRequestDto(
    val state: String? = null,
    val executionMode: String? = null,
)

@Serializable
data class PatchBotResponseDto(
    val bot: BotDto? = null,
)

@Serializable
data class CreateBotRoutineRequestDto(
    val title: String,
    val promptMd: String,
    val scheduleMode: String = "daily",
    val timeOfDay: String? = null,
    val daysOfWeek: List<Int>? = null,
    val dayOfMonth: Int? = null,
    val intervalMinutes: Int? = null,
    val intervalHours: Int? = null,
    val cron: String? = null,
    val timezone: String = "Asia/Seoul",
    val timezoneRule: String = "local",
    val deepDrill: Boolean = false,
    val paused: Boolean = true,
)

@Serializable
data class CreateBotRoutineResponseDto(
    val routine: BotRoutineDto? = null,
    val routineId: String = "",
    val botId: String = "",
)

@Serializable
data class PatchBotRoutineRequestDto(
    val paused: Boolean? = null,
    val title: String? = null,
    val promptMd: String? = null,
    val scheduleMode: String? = null,
    val timeOfDay: String? = null,
    val daysOfWeek: List<Int>? = null,
    val dayOfMonth: Int? = null,
    val intervalMinutes: Int? = null,
    val intervalHours: Int? = null,
    val cron: String? = null,
    val timezone: String? = null,
    val timezoneRule: String? = null,
    val deepDrill: Boolean? = null,
)

@Serializable
data class PatchBotRoutineResponseDto(
    val routine: BotRoutineDto? = null,
    val routineId: String = "",
    val botId: String = "",
    val paused: Boolean = false,
    val state: String = "",
)

@Serializable
data class DeleteBotRoutineResponseDto(
    val ok: Boolean = true,
    val deleted: Boolean = true,
)

@Serializable
data class RunBotRoutineRequestDto(
    val prompt: String? = null,
)

@Serializable
data class RunBotRoutineResponseDto(
    val runId: String = "",
    val state: String = "",
)

@Serializable
data class ScheduleUpcomingDto(
    val routineId: String,
    val botId: String,
    val botName: String = "",
    val title: String = "",
    val scheduledAtMs: Long = 0L,
    val status: String = "upcoming",
    val scheduleSummary: String = "",
)

@Serializable
data class ScheduleCalendarResponseDto(
    val timezone: String = "Asia/Seoul",
    val routines: List<BotRoutineDto> = emptyList(),
    val upcoming: List<ScheduleUpcomingDto> = emptyList(),
)

@Serializable
data class ParseScheduleRequestDto(
    val text: String,
    val tzOffsetMinutes: Int = 540,
)

@Serializable
data class ParseScheduleResponseDto(
    val title: String = "",
    val promptMd: String = "",
    val scheduleMode: String = "daily",
    val timeOfDay: String? = null,
    @Serializable(with = FlexibleDaysOfWeekListSerializer::class)
    val daysOfWeek: List<Int>? = null,
    val dayOfMonth: Int? = null,
    val intervalMinutes: Int? = null,
    val intervalHours: Int? = null,
    val cron: String? = null,
    val timezone: String? = null,
    val deepDrill: Boolean = false,
    val scheduleSummary: String = "",
)

@Serializable
data class SchedulePreviewRequestDto(
    val timezoneRule: String = "local",
    val timezone: String,
    val scheduleMode: String,
    val timeOfDay: String? = null,
    val daysOfWeek: List<String>? = null,
    val dayOfMonth: Int? = null,
    val intervalMinutes: Int? = null,
    val intervalHours: Int? = null,
    val cron: String? = null,
)

@Serializable
data class SchedulePreviewResponseDto(
    val timezoneRule: String = "",
    val timezone: String = "",
    val nextRunsMs: List<Long> = emptyList(),
)

@Serializable
data class ResolveBrowserWallRequestDto(
    val action: String,
    val runId: String? = null,
)

@Serializable
data class ResolveBrowserWallResponseDto(
    val ok: Boolean = false,
    val botId: String = "",
    val action: String = "",
    val runId: String? = null,
    val runState: String? = null,
)

@Serializable
data class WorkflowDelegationProgressDto(
    val stepIndex: Int? = null,
    val generation: Int? = null,
    val delegationStatus: String? = null,
    val afRunId: String? = null,
    val verificationPending: Boolean = false,
    val reason: String? = null,
)

@Serializable
data class WorkflowRunDto(
    val workflowRunId: String,
    val workflowId: String = "",
    val definitionVersion: Int = 1,
    val definitionSha256: String = "",
    val behaviorSha256: String? = null,
    val botId: String = "",
    val status: String = "PENDING",
    val stepCount: Int = 1,
    val completedSteps: Int = 0,
    val currentStepIndex: Int = 0,
    val createdAt: Long = 0L,
    val updatedAt: Long = 0L,
    val runNumber: Int? = null,
    val delegation: WorkflowDelegationProgressDto? = null,
    val verifiedStepIndexes: List<Int>? = null,
)

@Serializable
data class WorkflowRunsResponseDto(
    val workflows: List<WorkflowRunDto> = emptyList(),
)

@Serializable
data class WorkflowDefinitionDto(
    val workflowId: String,
    val botId: String = "",
    val version: Int = 1,
    val behaviorSha256: String? = null,
    val name: String = "",
    val description: String = "",
    val enabled: Boolean = false,
)

@Serializable
data class WorkflowDefinitionsResponseDto(
    val workflows: List<WorkflowDefinitionDto> = emptyList(),
)

@Serializable
data class WorkflowHandoffDto(
    val handoffId: String,
    val workflowRunId: String = "",
    val stepIndex: Int = 0,
    val kind: String = "ask_owner",
    val goalJson: String = "{}",
    val deadlineAt: Long = 0L,
    val state: String = "queued",
    val escalationCardId: String? = null,
    val resultJson: String? = null,
    val createdAt: Long = 0L,
    val updatedAt: Long = 0L,
)

@Serializable
data class WorkflowRunSnapshotNodeDto(
    val nodeId: String = "",
    val stepIndex: Int = 0,
    val stepName: String = "",
    val kind: String = "",
    val outputKey: String? = null,
    val branchCount: Int = 0,
    val displayState: String? = null,
    val thenNextIndex: Int? = null,
    val elseNextIndex: Int? = null,
)

@Serializable
data class WorkflowRunSnapshotDto(
    val version: Int = 1,
    val definitionSha256: String = "",
    val behaviorSha256: String = "",
    val nodes: List<WorkflowRunSnapshotNodeDto> = emptyList(),
)

@Serializable
data class WorkflowStepExecutionDto(
    val workflowRunId: String? = null,
    val stepIndex: Int = 0,
    val nodeId: String? = null,
    val attempt: Int = 1,
    val stepName: String? = null,
    val kind: String = "",
    val status: String = "",
    val displayState: String? = null,
    val outputKey: String? = null,
    val inputSummary: String? = null,
    val outputSummary: String? = null,
    val reasonCode: String? = null,
    val branchCount: Int? = null,
    val llmCalls: Int = 0,
    val outputJson: String = "",
    val startedAt: Long = 0L,
    val endedAt: Long = 0L,
)

@Serializable
data class WorkflowRunStepsResponseDto(
    val workflowRun: WorkflowRunDto? = null,
    val handoffs: List<WorkflowHandoffDto> = emptyList(),
    val steps: List<WorkflowStepExecutionDto> = emptyList(),
    val snapshot: WorkflowRunSnapshotDto? = null,
)

@Serializable
data class CompleteWorkflowHandoffRequestDto(
    val output: JsonObject,
)

@Serializable
data class CompleteWorkflowHandoffResponseDto(
    val workflowRun: WorkflowRunDto? = null,
)

@Serializable
data class ExternalConnectorStatusDto(
    val id: String,
    val kind: String = "slack",
    val label: String = "",
    val transportMode: String = "socket",
    val state: String = "disconnected",
    val hasCredentials: Boolean = false,
    val credentialFingerprint: String? = null,
    val accountLabel: String? = null,
    val scopes: List<String> = emptyList(),
    val boundBotCount: Int = 0,
    val lastInboundAt: String? = null,
    val lastOutboundAt: String? = null,
    val lastError: String? = null,
    val updatedAt: String = "",
)

@Serializable
data class ConnectorsResponseDto(
    val connectors: List<ExternalConnectorStatusDto> = emptyList(),
)

@Serializable
data class BotTemplateCategoryDto(
    val id: String,
    val labelKo: String = "",
)

@Serializable
data class TemplateConnectorSlotDto(
    val slot: String,
    val displayName: String = "",
    val requirement: String = "optional",
    val groupId: String? = null,
    val state: String? = null,
)

@Serializable
data class TemplateBundledSkillRefDto(
    val skillId: String,
    val nameKo: String = "",
)

@Serializable
data class TemplateDefaultTriggerDto(
    val label: String = "off",
    val whenKo: String = "",
    val routineId: String? = null,
)

@Serializable
data class BotTemplateListingDto(
    val templateId: String,
    val packId: String = "",
    val packVersion: Int = 1,
    val galleryCategory: String = "coding",
    val titleKo: String = "",
    val summaryKo: String = "",
    val source: String = "builtin",
    val sampleChatMd: String = "",
    val firstStepsKo: List<String> = emptyList(),
    val bundledSkills: List<TemplateBundledSkillRefDto> = emptyList(),
    val defaultTriggers: List<TemplateDefaultTriggerDto> = emptyList(),
    val integrations: List<TemplateConnectorSlotDto> = emptyList(),
    val needsSetup: Boolean = false,
    val executionMode: String? = null,
)

@Serializable
data class BotTemplatesResponseDto(
    val asOf: Long = 0L,
    val categories: List<BotTemplateCategoryDto> = emptyList(),
    val templates: List<BotTemplateListingDto> = emptyList(),
)

@Serializable
data class ResumableSessionDto(
    val id: String = "",
    val projectId: String? = null,
    val title: String = "",
    val role: String? = null,
    val status: String = "",
    val provider: String? = null,
    val accountId: String? = null,
    val updatedAt: JsonPrimitive? = null,
    val reason: String? = null,
)

@Serializable
data class ResumableSessionsResponseDto(
    val sessions: List<ResumableSessionDto> = emptyList(),
)

@Serializable
data class ResumeRecoveryResponseDto(
    val ok: Boolean = false,
    val sessionId: String = "",
    val alreadyQueued: Boolean = false,
    val turnId: String? = null,
)

@Serializable
data class McpPreviewServerDto(
    val id: String = "",
    val name: String = "",
    val transport: String = "stdio",
    val status: String = "connect_on_send",
    val scope: String = "",
)

@Serializable
data class McpPreviewResponseDto(
    val servers: List<McpPreviewServerDto> = emptyList(),
)

@Serializable
data class BotIntegrationDto(
    val id: String = "",
    val installId: String? = null,
    val kind: String = "",
    val name: String = "",
    val label: String = "",
    val titleKo: String? = null,
    val transport: String? = null,
    val transportMode: String? = null,
    val authKind: String = "none",
    val state: String = "connected",
    val enabled: Boolean? = null,
    val hasCredentials: Boolean = false,
    val source: String? = null,
)

@Serializable
data class BotIntegrationsResponseDto(
    val botId: String = "",
    val integrations: List<BotIntegrationDto> = emptyList(),
    val connectors: List<BotIntegrationDto> = emptyList(),
    val mcpServers: List<BotIntegrationDto> = emptyList(),
)

@Serializable
data class AutomationDto(
    val id: String = "",
    val name: String = "",
    val description: String? = null,
    val enabled: Boolean = false,
    val source: String = "database",
    val trigger: JsonElement? = null,
    val action: JsonElement? = null,
    val target: JsonElement? = null,
    val botId: String? = null,
)

@Serializable
data class QaNodeSimulatorDto(
    val name: String = "",
    val platform: String = "",
    val udidOrAvd: String = "",
    val state: String = "",
)

@Serializable
data class QaNodeDto(
    val nodeId: String = "",
    val sessionId: String = "",
    val label: String = "",
    val platforms: List<String> = emptyList(),
    val projectIds: List<String> = emptyList(),
    val state: String = "offline",
    val online: Boolean = false,
    val lastSeenAt: String? = null,
    val createdAt: String = "",
    val updatedAt: String = "",
    val simulators: List<QaNodeSimulatorDto> = emptyList(),
)

@Serializable
data class QaNodesResponseDto(
    val nodes: List<QaNodeDto> = emptyList(),
    val anyOnline: Boolean = false,
)

object FlexibleDaysOfWeekListSerializer : KSerializer<List<Int>?> {
    private val delegate = ListSerializer(Int.serializer())
    override val descriptor: SerialDescriptor = delegate.descriptor

    override fun deserialize(decoder: Decoder): List<Int>? {
        val jsonDecoder = decoder as? JsonDecoder ?: return decoder.decodeSerializableValue(delegate)
        val element = jsonDecoder.decodeJsonElement()
        if (element is JsonNull) return null
        val arr = element as? JsonArray ?: return emptyList()
        val out = LinkedHashSet<Int>()
        for (item in arr) {
            val primitive = item as? JsonPrimitive ?: continue
            val day = parseWeekdayElement(primitive) ?: continue
            out.add(if (day == 7) 0 else day)
        }
        return out.sorted()
    }

    override fun serialize(encoder: Encoder, value: List<Int>?) {
        if (value == null) {
            encoder.encodeNull()
            return
        }
        val normalized = value
            .filter { it in 0..7 }
            .map { if (it == 7) 0 else it }
            .distinct()
            .sorted()
        encoder.encodeSerializableValue(delegate, normalized)
    }

    private fun parseWeekdayElement(primitive: JsonPrimitive): Int? {
        if (!primitive.isString) {
            return primitive.intOrNull?.takeIf { it in 0..7 }
        }
        val upper = primitive.content.trim().uppercase()
        return when (upper) {
            "SUN", "SUNDAY", "일" -> 0
            "MON", "MONDAY", "월" -> 1
            "TUE", "TUESDAY", "화" -> 2
            "WED", "WEDNESDAY", "수" -> 3
            "THU", "THURSDAY", "목" -> 4
            "FRI", "FRIDAY", "금" -> 5
            "SAT", "SATURDAY", "토" -> 6
            else -> upper.toIntOrNull()?.takeIf { it in 0..7 }
        }
    }
}
