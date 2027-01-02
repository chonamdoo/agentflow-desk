package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.BotChecklistSnapshot
import com.agentflow.mobile.core.model.BotDashboardConfirmReceipt
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardMetric
import com.agentflow.mobile.core.model.BotDashboardMetricDraft
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotMemoryDraft
import com.agentflow.mobile.core.model.BotMemoryForgetReceipt
import com.agentflow.mobile.core.model.BotMemoryNote
import com.agentflow.mobile.core.model.BotMemoryReceipt
import com.agentflow.mobile.core.model.BotPageBundle
import com.agentflow.mobile.core.model.BotPageSummary
import com.agentflow.mobile.core.model.BotToneSnapshot
import com.agentflow.mobile.core.model.EmptyProjectOutcome
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectAddReceipt
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ReviewFloorOutcome
import com.agentflow.mobile.core.model.ReviewFloorValue
import com.agentflow.mobile.core.model.SessionCompactReceipt
import com.agentflow.mobile.core.model.SessionQueuedMessage
import com.agentflow.mobile.core.model.SessionToolApproval

class ParityFailureException(
    val code: String,
    override val message: String,
    val httpStatus: Int? = null,
    val isConflict: Boolean = false,
    val isGone: Boolean = false,
    val isCapabilityUnavailable: Boolean = false,
) : IllegalStateException(message)

interface BotParityRepository {
    suspend fun loadTone(host: HostProfile, botId: String): Result<BotToneSnapshot>
    suspend fun updateTone(host: HostProfile, botId: String, fileName: String, content: String): Result<BotToneSnapshot>
    suspend fun deleteTone(host: HostProfile, botId: String): Result<Unit>
    suspend fun loadPages(host: HostProfile, botId: String): Result<List<BotPageSummary>>
    suspend fun loadPageBundle(host: HostProfile, botId: String, pageId: String): Result<BotPageBundle>
    suspend fun revokePage(host: HostProfile, botId: String, pageId: String): Result<BotPageSummary>
    suspend fun loadChecklist(host: HostProfile, botId: String, blockId: String): Result<BotChecklistSnapshot>
    suspend fun setChecklistItem(
        host: HostProfile,
        botId: String,
        blockId: String,
        itemId: String,
        checked: Boolean,
        conversationId: String?,
    ): Result<BotChecklistSnapshot>
    suspend fun loadDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot>
    suspend fun previewDashboard(
        host: HostProfile,
        botId: String,
        goal: String,
        milestones: List<BotDashboardMilestoneDraft>,
        widgets: List<String>?,
        staleAfterSec: Long?,
    ): Result<BotDashboardSnapshot>
    suspend fun confirmDashboard(
        host: HostProfile,
        botId: String,
        previewSha256: String,
        requestId: String?,
        milestones: List<BotDashboardMilestoneDraft>?,
    ): Result<BotDashboardConfirmReceipt>
    suspend fun updateDecisions(
        host: HostProfile,
        botId: String,
        items: List<BotDashboardDecisionDraft>,
        expectedDecisionsVersion: String? = null,
    ): Result<List<BotDashboardDecisionItem>>
    suspend fun recordDashboardMetrics(
        host: HostProfile,
        botId: String,
        metrics: List<BotDashboardMetricDraft>,
    ): Result<List<BotDashboardMetric>>
    suspend fun deleteDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot>
    suspend fun restoreDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot>
    suspend fun loadMemory(host: HostProfile, botId: String, includeInactive: Boolean): Result<List<BotMemoryNote>>
    suspend fun createMemory(host: HostProfile, botId: String, draft: BotMemoryDraft): Result<BotMemoryReceipt>
    suspend fun updateMemory(host: HostProfile, botId: String, noteId: String, draft: BotMemoryDraft): Result<BotMemoryReceipt>
    suspend fun approveMemory(host: HostProfile, botId: String, noteId: String, draft: BotMemoryDraft): Result<BotMemoryReceipt>
    suspend fun forgetMemory(host: HostProfile, botId: String, noteId: String, expectedRev: Long): Result<BotMemoryForgetReceipt>
}

interface SessionParityRepository {
    suspend fun compactSession(host: HostProfile, sessionId: String, focus: String? = null): Result<SessionCompactReceipt>
    suspend fun updateCompactionPolicy(
        host: HostProfile,
        sessionId: String,
        mode: String,
        thresholdPercent: Int?,
    ): Result<Unit> = Result.failure(UnsupportedOperationException("updateCompactionPolicy not implemented"))
    suspend fun listQueuedMessages(
        host: HostProfile,
        sessionId: String,
    ): Result<List<SessionQueuedMessage>> = Result.failure(UnsupportedOperationException("listQueuedMessages not implemented"))
    suspend fun deleteQueuedMessage(
        host: HostProfile,
        sessionId: String,
        messageId: String,
    ): Result<List<SessionQueuedMessage>> = Result.failure(UnsupportedOperationException("deleteQueuedMessage not implemented"))
    suspend fun sendQueuedMessageNow(
        host: HostProfile,
        sessionId: String,
        messageId: String,
    ): Result<List<SessionQueuedMessage>> = Result.failure(UnsupportedOperationException("sendQueuedMessageNow not implemented"))
    suspend fun createSideChat(
        host: HostProfile,
        sessionId: String,
        turnId: String?,
        question: String?,
    ): Result<String> = Result.failure(UnsupportedOperationException("createSideChat not implemented"))
    suspend fun exportSessionJson(
        host: HostProfile,
        sessionId: String,
    ): Result<String> = Result.failure(UnsupportedOperationException("exportSessionJson not implemented"))
    suspend fun tellPm(
        host: HostProfile,
        projectId: String,
        text: String,
    ): Result<String> = Result.failure(UnsupportedOperationException("tellPm not implemented"))
    suspend fun listAllToolApprovals(
        host: HostProfile,
        status: String? = "pending",
    ): Result<List<SessionToolApproval>> = Result.failure(UnsupportedOperationException("listAllToolApprovals not implemented"))
    suspend fun listToolApprovals(
        host: HostProfile,
        sessionId: String,
        status: String?,
    ): Result<List<SessionToolApproval>>
    suspend fun decideToolApproval(
        host: HostProfile,
        sessionId: String,
        approvalId: String,
        decision: String,
        actionHash: String,
        reason: String?,
        nowEpochMs: Long,
    ): Result<SessionToolApproval>
    suspend fun decideToolApproval(
        host: HostProfile,
        sessionId: String,
        approvalId: String,
        decision: String,
        actionHash: String,
        reason: String?,
        nowEpochMs: Long,
        turnHasNonEmptyPlan: Boolean,
    ): Result<SessionToolApproval> = decideToolApproval(
        host = host,
        sessionId = sessionId,
        approvalId = approvalId,
        decision = decision,
        actionHash = actionHash,
        reason = reason,
        nowEpochMs = nowEpochMs,
    )
    suspend fun respondToQuestion(
        host: HostProfile,
        sessionId: String,
        requestId: String,
        answers: Map<String, List<String>>,
    ): Result<Unit>
}

interface AfParityRepository {
    suspend fun setReviewFloor(
        host: HostProfile,
        projectId: String,
        floor: ReviewFloorValue,
        confirm: Boolean,
    ): Result<ReviewFloorOutcome>
    suspend fun addProject(host: HostProfile, path: String): Result<ProjectAddReceipt>
    suspend fun createEmptyProject(
        host: HostProfile,
        name: String,
        parentDir: String? = null,
        projectMode: ProjectMode? = null,
    ): Result<EmptyProjectOutcome>
}
