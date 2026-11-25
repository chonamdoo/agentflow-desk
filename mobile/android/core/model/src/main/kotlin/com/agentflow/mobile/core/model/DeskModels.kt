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
    val amountDisplay: String? = null,
    val afVerb: String? = null,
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
    val biometricVerified: Boolean = false,
    val cardId: String? = null,
    val payloadSha256: String = "",
    val policyEpoch: Int = 0,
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
data class ProjectSummary(
    val projectId: String,
    val name: String,
    val path: String,
    val branch: String,
    val cardState: CardState,
    val activeRunCount: Int,
    val needsYouCount: Int,
    val issues: List<ProjectIssueSummary> = emptyList(),
)

@Serializable
data class ProjectIssueSummary(
    val issueId: String,
    val title: String,
    val cardState: CardState,
    val runId: String? = null,
    val delegatedBotName: String? = null,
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
data class SessionSummary(
    val sessionId: String,
    val projectId: String,
    val title: String,
    val cardState: CardState,
    val gitSha: String,
    val sealedSha256: String? = null,
    val verifiedScope: List<String> = emptyList(),
    val unverifiedScope: List<String> = emptyList(),
    val botSummaryProse: String = "",
    val attachmentUrls: List<String> = emptyList(),
    val diffs: List<RunDiffFile> = emptyList(),
)

@Serializable
data class EstopState(
    val active: Boolean,
    val containmentGrade: String = "D · seatbelt",
    val updatedAtEpochMs: Long = 0L,
)

@Serializable
data class DeskSnapshot(
    val serverVersion: String,
    val generatedAt: String,
    val estop: EstopState,
    val bots: List<BotSummary>,
    val approvals: List<BotApprovalItem>,
    val projects: List<ProjectSummary>,
    val sessions: List<SessionSummary>,
)
