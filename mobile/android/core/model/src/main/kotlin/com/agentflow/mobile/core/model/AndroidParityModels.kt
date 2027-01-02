package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.time.Instant
import kotlinx.serialization.json.JsonElement

@Immutable
data class BotToneFile(
    val fileName: String,
    val content: String,
    val sha256: String,
    val bytes: Long,
    val updatedAt: Long,
)

@Immutable
data class BotToneSnapshot(
    val botId: String,
    val tone: BotToneFile?,
    val canMutateOnMobile: Boolean = false,
    val mutationBlockedCode: String = "owner_approval_required",
    val mutationBlockedReason: String = "말투 파일 변경은 데스크톱 소유자 또는 SSH 연결에서만 가능합니다.",
)

@Immutable
data class BotPageSummary(
    val pageId: String,
    val botId: String,
    val title: String,
    val sourceKind: String,
    val currentVersion: Long,
    val visibility: String,
    val expiresAt: Long?,
    val revokedAt: Long?,
    val createdAt: Long,
    val updatedAt: Long,
) {
    val isRevoked: Boolean
        get() = revokedAt != null

    fun isExpired(nowEpochMs: Long): Boolean =
        expiresAt != null && expiresAt <= nowEpochMs
}

sealed interface BotPageBlock {
    data class Heading(val text: String, val level: Int) : BotPageBlock
    data class Text(val text: String) : BotPageBlock
    data class Metric(val label: String, val value: String) : BotPageBlock
    data class BulletList(val items: List<String>) : BotPageBlock
    data class Code(val language: String?, val content: String) : BotPageBlock
    data class Unsupported(val kind: String) : BotPageBlock
}

sealed interface HtmlPreviewNode {
    data class Heading(val level: Int, val text: String) : HtmlPreviewNode
    data class Paragraph(val text: String) : HtmlPreviewNode
    data class Quote(val text: String) : HtmlPreviewNode
    data class Code(val text: String) : HtmlPreviewNode
    data class ListBlock(val ordered: Boolean, val items: List<String>) : HtmlPreviewNode
    data class Table(
        val caption: String?,
        val headers: List<String>,
        val rows: List<List<String>>,
    ) : HtmlPreviewNode
    data object Divider : HtmlPreviewNode
}

@Immutable
data class HtmlResultPreview(
    val schema: String,
    val supported: Boolean,
    val nodes: List<HtmlPreviewNode>,
    val strippedCount: Int,
    val truncated: Boolean = false,
    val unsupportedReason: String? = null,
)

@Immutable
data class BotPageBundle(
    val page: BotPageSummary,
    val sourceKind: String,
    val blocks: List<BotPageBlock>,
    val safeTextPreview: String?,
    val serverLifetimeMs: Long? = null,
    val deadline: BotPageDeadline? = null,
    val htmlPreview: HtmlResultPreview? = null,
)

@Immutable
data class BotPageDeadline(
    val endsAtMs: Long,
    val markedWallMs: Long,
    val markedMonotonicMs: Long,
)

@Immutable
data class BotChecklistItem(
    val itemId: String,
    val checked: Boolean,
    val updatedAt: String,
)

@Immutable
data class BotChecklistSnapshot(
    val botId: String,
    val blockId: String,
    val conversationId: String?,
    val items: List<BotChecklistItem>,
    val isRunDoneTruth: Boolean,
    val createsApproval: Boolean,
)

enum class BotDashboardFreshness(val wire: String) {
    UNKNOWN("unknown"),
    FRESH("fresh"),
    STALE("stale");

    companion object {
        fun fromWire(raw: String?): BotDashboardFreshness? =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() }
    }
}

enum class BotDashboardStateKind(val wire: String) {
    EMPTY("empty"),
    PREVIEW("preview"),
    CONFIRMED("confirmed"),
    DELETED("deleted");

    companion object {
        fun fromWire(raw: String?): BotDashboardStateKind? =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() }
    }
}

@Immutable
data class BotDashboardEvidence(
    val kind: String,
    val targetId: String,
    val label: String,
    val verified: Boolean,
)

@Immutable
data class BotDashboardStarterQuestion(
    val questionId: String,
    val label: String,
    val prompt: String,
    val autoSend: Boolean,
)

@Immutable
data class BotDashboardMilestone(
    val milestoneId: String,
    val title: String,
    val status: String,
    val evidenceLinks: List<BotDashboardEvidence>,
    val codingComplete: Boolean,
    val completionTruth: String,
)

@Immutable
data class BotDashboardLayout(
    val goal: String,
    val milestones: List<BotDashboardMilestone>,
    val widgets: List<String>,
    val staleAfterSec: Long,
    val starterQuestions: List<BotDashboardStarterQuestion>,
)

@Immutable
data class BotDashboardPreview(
    val layout: BotDashboardLayout,
    val previewSha256: String,
    val generatedAt: Long,
    val previewOnly: Boolean,
    val confirmed: Boolean,
    val countsAsApproval: Boolean,
)

@Immutable
data class BotDashboardConfirmed(
    val layout: BotDashboardLayout,
    val layoutSha256: String,
    val version: Long,
    val confirmedAt: Long,
    val confirmedBy: String,
    val requestId: String,
    val codingComplete: Boolean,
    val completionTruth: String,
)

@Immutable
data class BotDashboardMetric(
    val metricId: String,
    val label: String,
    val value: Double?,
    val valueState: String,
    val isZero: Boolean,
    val unit: String,
    val updatedAt: Long?,
    val staleAfterSec: Long,
    val diagnostic: String?,
    val freshness: BotDashboardFreshness,
    val stale: Boolean,
) {
    val isKnownZero: Boolean
        get() = valueState == "known" && value == 0.0 && isZero
}

@Immutable
data class BotDashboardDecisionItem(
    val itemId: String,
    val title: String,
    val reason: String,
    val status: String,
    val evidenceLinks: List<BotDashboardEvidence>,
    val updatedAt: Long,
)

@Immutable
data class BotDashboardMilestoneDraft(
    val milestoneId: String,
    val title: String,
    val status: String = "planned",
    val evidenceLinks: List<BotDashboardEvidence> = emptyList(),
)

@Immutable
data class BotDashboardDecisionDraft(
    val itemId: String? = null,
    val title: String,
    val reason: String = "",
    val status: String = "open",
    val evidenceLinks: List<BotDashboardEvidence> = emptyList(),
)

@Immutable
data class BotDashboardMetricDraft(
    val metricId: String,
    val label: String,
    val value: Double? = null,
    val unit: String = "",
)

@Immutable
data class BotDashboardDeleteReceipt(
    val ok: Boolean,
    val botId: String,
    val deletedAt: Long,
    val canRestore: Boolean,
)

@Immutable
data class BotDashboardRestoreReceipt(
    val ok: Boolean,
    val botId: String,
    val restored: Boolean,
    val confirmedVersion: Long,
)

sealed interface BotDashboardSnapshot {
    val botId: String
    val starterQuestions: List<BotDashboardStarterQuestion>
    val confirmedVersion: Long
    val codingComplete: Boolean
    val decisionsVersion: String?

    @Immutable
    data class Deleted(
        override val botId: String,
        override val starterQuestions: List<BotDashboardStarterQuestion>,
        override val confirmedVersion: Long,
        override val codingComplete: Boolean,
        val deletedAt: Long,
        val canRestore: Boolean,
        override val decisionsVersion: String? = null,
    ) : BotDashboardSnapshot

    @Immutable
    data class Active(
        override val botId: String,
        override val starterQuestions: List<BotDashboardStarterQuestion>,
        override val confirmedVersion: Long,
        override val codingComplete: Boolean,
        val state: BotDashboardStateKind,
        val goal: String,
        val milestones: List<BotDashboardMilestone>,
        val preview: BotDashboardPreview?,
        val confirmed: BotDashboardConfirmed?,
        val confirmedAt: Long?,
        val confirmedBy: String?,
        val metrics: List<BotDashboardMetric>,
        val decisionItems: List<BotDashboardDecisionItem>,
        val pendingApprovalsCount: Long,
        val staleAfterSec: Long,
        val lastDataUpdatedAt: Long?,
        val freshness: BotDashboardFreshness,
        val stale: Boolean,
        val completionTruth: String,
        override val decisionsVersion: String? = null,
    ) : BotDashboardSnapshot
}

@Immutable
data class BotDashboardPreviewReceipt(
    val botId: String,
    val preview: BotDashboardPreview,
    val confirmedVersion: Long,
    val requiresExplicitConfirm: Boolean,
    val runCreated: Boolean,
)

@Immutable
data class BotDashboardConfirmReceipt(
    val botId: String,
    val confirmed: BotDashboardConfirmed,
    val confirmedVersion: Long,
    val confirmedAt: Long,
    val requestId: String,
    val idempotentReplay: Boolean,
    val codingComplete: Boolean,
    val completionTruth: String,
)

@Immutable
data class BotMemoryNote(
    val botId: String,
    val noteId: String,
    val rev: Long,
    val title: String,
    val body: String,
    val bodySha256: String,
    val provenance: String,
    val status: String,
    val sourceRunId: String?,
    val sourceTaint: Long,
    val sourceRef: String?,
    val scopeRef: String?,
    val pinned: Boolean,
    val priority: Long,
    val expiresAt: Long?,
    val createdAt: Long,
    val updatedAt: Long,
    val expiryNoticeEmitted: Boolean,
)

@Immutable
data class BotMemoryDraft(
    val noteId: String? = null,
    val title: String,
    val body: String,
    val pinned: Boolean = false,
    val priority: Long = 0L,
    val expiresAt: Long? = null,
    val sourceRef: String? = null,
    val scopeRef: String? = null,
    val expectedRev: Long? = null,
    val expectedBodySha256: String? = null,
    val editedTitle: String? = null,
    val editedBody: String? = null,
)

@Immutable
data class BotMemoryReceipt(
    val note: BotMemoryNote,
    val memoryGeneration: Long,
)

@Immutable
data class BotMemoryForgetReceipt(
    val ok: Boolean,
    val botId: String,
    val noteId: String,
    val tombstoneRev: Long,
    val forgottenAt: Long,
    val memoryGeneration: Long,
)

@Immutable
data class SessionCompactReceipt(
    val ok: Boolean,
    val seq: Long,
    val sessionId: String,
    val threadId: String,
    val turnId: String?,
    val itemId: String?,
    val status: String,
)

enum class ToolApprovalRiskLevel(val wire: String) {
    LOW("low"),
    MEDIUM("medium"),
    HIGH("high"),
    CRITICAL("critical"),
    UNKNOWN("unknown");

    val isMobileApprovableRisk: Boolean
        get() = this == LOW || this == MEDIUM

    companion object {
        fun fromWire(raw: String?): ToolApprovalRiskLevel =
            when (raw?.trim()?.lowercase()) {
                "low" -> LOW
                "medium" -> MEDIUM
                "high" -> HIGH
                "critical" -> CRITICAL
                else -> UNKNOWN
            }
    }
}

@Immutable
data class SessionToolApproval(
    val approvalId: String,
    val sessionId: String,
    val turnId: String,
    val provider: String,
    val requestId: String,
    val toolName: String,
    val toolInput: JsonElement?,
    val riskLevel: ToolApprovalRiskLevel,
    val mobileApprovable: Boolean,
    val actionHash: String,
    val status: String,
    val decision: String?,
    val decisionReason: String?,
    val decidedBy: String?,
    val createdAt: String,
    val expiresAt: String,
    val decidedAt: String?,
    val consumedAt: String?,
    val securityWarning: String? = null,
    val toolKind: String? = null,
)

enum class ReviewFloorValue(val wire: String, val labelKo: String) {
    SINGLE("single", "단일 리뷰"),
    CROSS_PROVIDER("cross_provider", "교차 모델 리뷰");

    companion object {
        fun fromWire(raw: String?): ReviewFloorValue? =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() }
    }
}

sealed interface ReviewFloorOutcome {
    data class Saved(val status: ReviewConfigStatus) : ReviewFloorOutcome
    data class Rejected(val code: String, val message: String) : ReviewFloorOutcome
}

@Immutable
data class ProjectAddReceipt(
    val code: Int,
    val stdout: String,
    val stderr: String,
    val timedOut: Boolean,
    val projectId: String,
    val projectPath: String,
    val projectName: String?,
    val verifiedInSnapshot: Boolean,
    val projectMode: ProjectMode? = null,
)

sealed interface EmptyProjectOutcome {
    data class Created(val receipt: ProjectAddReceipt) : EmptyProjectOutcome
    data class AlreadyExists(
        val message: String,
        val existingProjectId: String? = null,
        val existingProjectName: String? = null,
        val existingProjectPath: String? = null,
        val snapshotChecked: Boolean = false,
    ) : EmptyProjectOutcome
}

enum class ParityCapabilityState {
    AVAILABLE,
    UNAVAILABLE,
    UNKNOWN,
}

object ParityPermissionPolicy {
    const val CAPABILITY_RESULT_CHECKLISTS = "bots.result_checklists"
    val SUPPORTED_REVIEW_FLOOR_KITS = setOf("afdesk/6", "afdesk/9")
    private val CHECKLIST_ID_PATTERN = Regex("^[A-Za-z0-9._:-]{1,128}$")
    private val HEX_64_PATTERN = Regex("^[0-9a-fA-F]{64}$")

    fun isWritable(scope: String?): Boolean =
        MobileScope.fromWire(scope) == MobileScope.MOBILE_STANDARD

    fun canRead(scope: String?): Boolean =
        when (MobileScope.fromWire(scope)) {
            MobileScope.MOBILE_STANDARD,
            MobileScope.MOBILE_READONLY,
            MobileScope.DESKTOP_ATTACH,
            -> true
            MobileScope.QA_NODE, null -> false
        }

    fun capabilityState(schema: Int?, state: String?): ParityCapabilityState =
        when {
            schema != 1 -> ParityCapabilityState.UNKNOWN
            state == "available" -> ParityCapabilityState.AVAILABLE
            state == "unavailable" || state == "disabled" -> ParityCapabilityState.UNAVAILABLE
            else -> ParityCapabilityState.UNKNOWN
        }

    fun isChecklistAvailable(schema: Int?, state: String?): Boolean =
        capabilityState(schema, state) == ParityCapabilityState.AVAILABLE

    fun isValidChecklistId(raw: String): Boolean =
        CHECKLIST_ID_PATTERN.matches(raw)

    fun isValidActionHash(raw: String): Boolean =
        HEX_64_PATTERN.matches(raw.trim())

    fun hasSupportedReviewFloorKit(kitCapabilities: List<String>): Boolean =
        kitCapabilities.any { it.trim() in SUPPORTED_REVIEW_FLOOR_KITS }

    fun isExpired(expiresAtIso: String, nowEpochMs: Long?): Boolean {
        val now = nowEpochMs ?: return true
        val parsed = runCatching { Instant.parse(expiresAtIso).toEpochMilli() }.getOrNull() ?: return true
        return parsed <= now
    }

    fun canApproveTool(
        scope: String?,
        approval: SessionToolApproval,
        nowEpochMs: Long?,
        turnHasNonEmptyPlan: Boolean = false,
    ): Boolean =
        isWritable(scope) &&
            approval.mobileApprovable &&
            approval.riskLevel.isMobileApprovableRisk &&
            approval.status == "pending" &&
            isValidActionHash(approval.actionHash) &&
            !isExpired(approval.expiresAt, nowEpochMs) &&
            !PlanApprovalGuard.isEmptyPlanApprovalBlocked(approval, turnHasNonEmptyPlan)

    fun canDenyTool(
        scope: String?,
        approval: SessionToolApproval,
        nowEpochMs: Long?,
    ): Boolean =
        isWritable(scope) &&
            approval.riskLevel != ToolApprovalRiskLevel.UNKNOWN &&
            approval.status == "pending" &&
            isValidActionHash(approval.actionHash) &&
            !isExpired(approval.expiresAt, nowEpochMs)
}
