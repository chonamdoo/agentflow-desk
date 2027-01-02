package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject

@Serializable
data class ToneFileDto(
    val fileName: String? = null,
    val content: String? = null,
    val sha256: String? = null,
    val bytes: Long? = null,
    val updatedAt: Long? = null,
)

@Serializable
data class ToneResponseDto(
    val botId: String? = null,
    val tone: ToneFileDto? = null,
)

@Serializable
data class BotPageDto(
    val pageId: String? = null,
    val botId: String? = null,
    val ownerId: String? = null,
    val title: String? = null,
    val sourceKind: String? = null,
    val currentVersion: Long? = null,
    val approvedVersion: Long? = null,
    val visibility: String? = null,
    val expiresAt: Long? = null,
    val revokedAt: Long? = null,
    val createdAt: Long? = null,
    val updatedAt: Long? = null,
)

@Serializable
data class BotPagesResponseDto(
    val botId: String? = null,
    val pages: List<BotPageDto>? = null,
    val items: List<BotPageDto>? = null,
)

@Serializable
data class BotPageBundleResponseDto(
    val page: BotPageDto? = null,
    val bundle: JsonObject? = null,
    val htmlPreview: JsonObject? = null,
)

@Serializable
data class BotPageRevokeResponseDto(
    val ok: Boolean? = null,
    val revoked: Boolean? = null,
    val page: BotPageDto? = null,
)

@Serializable
data class ChecklistPatchRequestDto(
    val checked: Boolean,
    val conversationId: String? = null,
)

@Serializable
data class ChecklistItemDto(
    val itemId: String? = null,
    val checked: Boolean? = null,
    val updatedAt: String? = null,
)

@Serializable
data class ChecklistResponseDto(
    val botId: String? = null,
    val blockId: String? = null,
    val conversationId: String? = null,
    val items: List<ChecklistItemDto>? = null,
    val isRunDoneTruth: Boolean? = null,
    val createsApproval: Boolean? = null,
)

@Serializable
data class DashboardEvidenceDto(
    val kind: String? = null,
    val targetId: String? = null,
    val label: String? = null,
    val verified: Boolean? = null,
)

@Serializable
data class DashboardStarterDto(
    val questionId: String? = null,
    val label: String? = null,
    val prompt: String? = null,
    val autoSend: Boolean? = null,
)

@Serializable
data class DashboardMilestoneDto(
    val milestoneId: String? = null,
    val title: String? = null,
    val status: String? = null,
    val evidenceLinks: List<DashboardEvidenceDto>? = null,
    val codingComplete: Boolean? = null,
    val completionTruth: String? = null,
)

@Serializable
data class DashboardPreviewDto(
    val goal: String? = null,
    val milestones: List<DashboardMilestoneDto>? = null,
    val widgets: List<String>? = null,
    val staleAfterSec: Long? = null,
    val starterQuestions: List<DashboardStarterDto>? = null,
    val previewSha256: String? = null,
    val generatedAt: Long? = null,
    val previewOnly: Boolean? = null,
    val confirmed: Boolean? = null,
    val countsAsApproval: Boolean? = null,
)

@Serializable
data class DashboardConfirmedDto(
    val goal: String? = null,
    val milestones: List<DashboardMilestoneDto>? = null,
    val widgets: List<String>? = null,
    val staleAfterSec: Long? = null,
    val starterQuestions: List<DashboardStarterDto>? = null,
    val layoutSha256: String? = null,
    val version: Long? = null,
    val confirmedAt: Long? = null,
    val confirmedBy: String? = null,
    val requestId: String? = null,
    val codingComplete: Boolean? = null,
    val completionTruth: String? = null,
)

@Serializable
data class DashboardMetricDto(
    val metricId: String? = null,
    val label: String? = null,
    val value: Double? = null,
    val valueState: String? = null,
    val isZero: Boolean? = null,
    val unit: String? = null,
    val updatedAt: Long? = null,
    val staleAfterSec: Long? = null,
    val diagnostic: String? = null,
    val freshness: String? = null,
    val stale: Boolean? = null,
)

@Serializable
data class DashboardDecisionDto(
    val itemId: String? = null,
    val title: String? = null,
    val reason: String? = null,
    val status: String? = null,
    val evidenceLinks: List<DashboardEvidenceDto>? = null,
    val updatedAt: Long? = null,
)

@Serializable
data class DashboardResponseDto(
    val botId: String? = null,
    val state: String? = null,
    val starterQuestions: List<DashboardStarterDto>? = null,
    val confirmedVersion: Long? = null,
    val codingComplete: Boolean? = null,
    val deletedAt: Long? = null,
    val canRestore: Boolean? = null,
    val goal: String? = null,
    val milestones: List<DashboardMilestoneDto>? = null,
    val preview: DashboardPreviewDto? = null,
    val confirmed: DashboardConfirmedDto? = null,
    val confirmedAt: Long? = null,
    val confirmedBy: String? = null,
    val metrics: List<DashboardMetricDto>? = null,
    val decisionItems: List<DashboardDecisionDto>? = null,
    val decisionsVersion: String? = null,
    val pendingApprovalsCount: Long? = null,
    val staleAfterSec: Long? = null,
    val lastDataUpdatedAt: Long? = null,
    val freshness: String? = null,
    val stale: Boolean? = null,
    val completionTruth: String? = null,
)

@Serializable
data class DashboardMilestoneInputDto(
    val milestoneId: String,
    val title: String,
    val status: String,
    val evidenceLinks: List<DashboardEvidenceInputDto>? = null,
)

@Serializable
data class DashboardPreviewRequestDto(
    val goal: String,
    val milestones: List<DashboardMilestoneInputDto>,
    val widgets: List<String>? = null,
    val staleAfterSec: Long? = null,
)

@Serializable
data class DashboardConfirmRequestDto(
    val confirm: Boolean,
    val previewSha256: String,
    val requestId: String? = null,
    val milestones: List<DashboardMilestoneInputDto>? = null,
)

@Serializable
data class DashboardPreviewResponseDto(
    val botId: String? = null,
    val preview: DashboardPreviewDto? = null,
    val confirmedVersion: Long? = null,
    val requiresExplicitConfirm: Boolean? = null,
    val runCreated: Boolean? = null,
)

@Serializable
data class DashboardConfirmReceiptDto(
    val botId: String? = null,
    val confirmed: DashboardConfirmedDto? = null,
    val confirmedVersion: Long? = null,
    val confirmedAt: Long? = null,
    val requestId: String? = null,
    val idempotentReplay: Boolean? = null,
    val codingComplete: Boolean? = null,
    val completionTruth: String? = null,
)

@Serializable
data class DashboardDecisionInputDto(
    val itemId: String? = null,
    val title: String,
    val reason: String? = null,
    val status: String? = null,
    val evidenceLinks: List<DashboardEvidenceInputDto>? = null,
)

@Serializable
data class DashboardEvidenceInputDto(
    val kind: String,
    val targetId: String,
    val label: String,
)

@Serializable
data class DashboardDecisionsRequestDto(
    val decisionItems: List<DashboardDecisionInputDto>,
    val expectedDecisionsVersion: String? = null,
)

@Serializable
data class DashboardDecisionsResponseDto(
    val botId: String? = null,
    val decisionItems: List<DashboardDecisionDto>? = null,
    val decisionsVersion: String? = null,
)

@Serializable
data class DashboardMetricsResponseDto(
    val botId: String? = null,
    val metrics: List<DashboardMetricDto>? = null,
    val deduplicatedEvents: Long? = null,
    val freshness: String? = null,
    val stale: Boolean? = null,
)

@Serializable
data class DashboardDeleteResponseDto(
    val ok: Boolean? = null,
    val botId: String? = null,
    val state: String? = null,
    val deletedAt: Long? = null,
    val canRestore: Boolean? = null,
)

@Serializable
data class DashboardRestoreResponseDto(
    val ok: Boolean? = null,
    val botId: String? = null,
    val restored: Boolean? = null,
    val confirmedVersion: Long? = null,
)

@Serializable
data class MemoryNoteDto(
    val botId: String? = null,
    val noteId: String? = null,
    val rev: Long? = null,
    val title: String? = null,
    val body: String? = null,
    val bodySha256: String? = null,
    val provenance: String? = null,
    val status: String? = null,
    val sourceRunId: String? = null,
    val sourceTaint: Long? = null,
    val sourceRef: String? = null,
    val scopeRef: String? = null,
    val pinned: Boolean? = null,
    val priority: Long? = null,
    val expiresAt: Long? = null,
    val createdAt: Long? = null,
    val updatedAt: Long? = null,
    val expiryNoticeEmitted: Boolean? = null,
)

@Serializable
data class MemoryListResponseDto(
    val botId: String? = null,
    val notes: List<MemoryNoteDto>? = null,
    val items: List<MemoryNoteDto>? = null,
)

@Serializable
data class MemoryCreateRequestDto(
    val noteId: String? = null,
    val title: String,
    val body: String,
    val pinned: Boolean,
    val priority: Long,
    val expiresAt: Long? = null,
    val sourceRef: String? = null,
    val scopeRef: String? = null,
)

@Serializable
data class MemoryUpdateRequestDto(
    val expectedRev: Long,
    val title: String,
    val body: String,
    val pinned: Boolean,
    val priority: Long,
    val expiresAt: Long? = null,
    val sourceRef: String? = null,
    val scopeRef: String? = null,
)

@Serializable
data class MemoryApproveRequestDto(
    val expectedRev: Long,
    val expectedBodySha256: String,
    val editedTitle: String? = null,
    val editedBody: String? = null,
    val pinned: Boolean,
    val priority: Long,
    val scopeRef: String? = null,
)

@Serializable
data class MemoryReceiptDto(
    val note: MemoryNoteDto? = null,
    val memoryGeneration: Long? = null,
)

@Serializable
data class MemoryForgetReceiptDto(
    val ok: Boolean? = null,
    val botId: String? = null,
    val noteId: String? = null,
    val tombstoneRev: Long? = null,
    val forgottenAt: Long? = null,
    val memoryGeneration: Long? = null,
)

@Serializable
data class CompactReceiptDto(
    val ok: Boolean? = null,
    val seq: Long? = null,
    val sessionId: String? = null,
    val threadId: String? = null,
    val turnId: String? = null,
    val itemId: String? = null,
    val status: String? = null,
)

@Serializable
data class SessionToolApprovalDto(
    val approvalId: String? = null,
    val sessionId: String? = null,
    val turnId: String? = null,
    val provider: String? = null,
    val requestId: String? = null,
    val toolName: String? = null,
    val toolInput: JsonElement? = null,
    val riskLevel: String? = null,
    val mobileApprovable: Boolean? = null,
    val actionHash: String? = null,
    val status: String? = null,
    val decision: String? = null,
    val decisionReason: String? = null,
    val decidedBy: String? = null,
    val createdAt: String? = null,
    val expiresAt: String? = null,
    val decidedAt: String? = null,
    val consumedAt: String? = null,
    val securityWarning: String? = null,
    val toolKind: String? = null,
)

@Serializable
data class SessionToolApprovalsListDto(
    val approvals: List<SessionToolApprovalDto>? = null,
    val items: List<SessionToolApprovalDto>? = null,
)

@Serializable
data class ToolDecisionRequestDto(
    val decision: String,
    val actionHash: String,
    val reason: String? = null,
)

@Serializable
data class ToolDecisionResponseDto(
    val approval: SessionToolApprovalDto? = null,
)

@Serializable
data class SessionQuestionResponseRequestDto(
    val requestId: String,
    val response: SessionQuestionAnswerDto,
)

@Serializable
data class SessionQuestionAnswerDto(
    val kind: String = "answer",
    val answers: Map<String, List<String>>,
)

@Serializable
data class SessionQuestionReceiptDto(
    val ok: Boolean? = null,
    val requestId: String? = null,
    val idempotentReplay: Boolean? = null,
)

@Serializable
data class SessionApprovalResponseRequestDto(
    val requestId: String,
    val response: SessionApprovalDecisionDto,
)

@Serializable
data class SessionApprovalDecisionDto(
    val kind: String = "approval",
    val decision: String,
    val message: String? = null,
)

@Serializable
data class ReviewFloorRequestDto(
    val projectId: String,
    val floor: String,
    val confirm: Boolean,
)

@Serializable
data class ReviewFloorReceiptDto(
    val ok: Boolean? = null,
    val status: JsonObject? = null,
)

@Serializable
data class ProjectAddRequestDto(
    val path: String,
)

@Serializable
data class EmptyProjectRequestDto(
    val name: String,
    val parentDir: String? = null,
    val projectMode: String? = null,
)

@Serializable
data class ProjectAddReceiptDto(
    val code: Int? = null,
    val stdout: String? = null,
    val stderr: String? = null,
    val timedOut: Boolean? = null,
    val registration: JsonObject? = null,
    val project: ProjectDto? = null,
    val created: Boolean? = null,
)
