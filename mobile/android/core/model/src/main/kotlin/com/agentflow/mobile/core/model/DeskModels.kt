package com.agentflow.mobile.core.model

import kotlinx.serialization.Serializable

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
)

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

@Serializable
data class ApprovalAmount(
    val minor: Long,
    val currency: String,
    /** Built by the server (ko-KR), e.g. `₩420,000`. The phone never formats money itself. */
    val display: String,
)

/** What the server recorded and verified for an approval. `tool`, `target` and `amount` are present only if the creating code recorded them. */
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
)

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
)

@Serializable
data class ApprovalOutcome(
    val approvalId: String,
    val accepted: Boolean,
    val exitCode: AfExitCode,
    val awaitingSnapshot: Boolean,
    val detail: String,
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
    val containmentGrade: String = "D · seatbelt",
    val updatedAtEpochMs: Long = 0L,
)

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
)
