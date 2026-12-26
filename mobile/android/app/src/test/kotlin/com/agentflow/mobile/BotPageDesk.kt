package com.agentflow.mobile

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
import com.agentflow.mobile.core.model.BotPageBlock
import com.agentflow.mobile.core.model.BotPageBundle
import com.agentflow.mobile.core.model.BotPageSummary
import com.agentflow.mobile.core.model.BotToneSnapshot
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.BotParityRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow

internal val botPageHost = HostProfile(
    id = "h1",
    displayName = "Host",
    baseUrl = "https://host.ts.net",
    scope = MobileScope.MOBILE_STANDARD.wire,
    transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
    pairedAtEpochMs = 1L,
)

internal class BotPageDesk : BotParityRepository, DeskRealtimeRepository {
    val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 8)
    var refusal: ParityFailureException? = null
    var body = "처음 본문"
    var revokedInList = false
    var expiresAt: Long? = null
    var serverLifetimeMs: Long? = null
    private var gate: CompletableDeferred<Unit>? = null

    fun holdNext(): CompletableDeferred<Unit> = CompletableDeferred<Unit>().also { gate = it }

    override fun observeEvents(): Flow<DeskRealtimeEvent> = events

    fun revoke() {
        revokedInList = true
        refusal = ParityFailureException("page_revoked", "Page has been revoked", httpStatus = 410, isGone = true)
    }

    fun changed(botId: String = "b1", pageId: String = "p1") {
        events.tryEmit(DeskRealtimeEvent.BotPageUpdated(botId, pageId, 1L))
    }

    private fun summary() = BotPageSummary(
        pageId = "p1",
        botId = "b1",
        title = "주간 보고",
        sourceKind = "page_blocks_v1",
        currentVersion = 1L,
        visibility = "private",
        expiresAt = expiresAt,
        revokedAt = if (revokedInList) 2L else null,
        createdAt = 1L,
        updatedAt = 1L,
    )

    override suspend fun loadPages(host: HostProfile, botId: String): Result<List<BotPageSummary>> = Result.success(listOf(summary()))

    override suspend fun loadPageBundle(host: HostProfile, botId: String, pageId: String): Result<BotPageBundle> {
        val reply = refusal?.let { Result.failure(it) }
            ?: Result.success(
                BotPageBundle(summary(), "page_blocks_v1", listOf(BotPageBlock.Text(body)), null, serverLifetimeMs),
            )
        gate?.also { gate = null }?.await()
        return reply
    }

    override suspend fun loadTone(host: HostProfile, botId: String): Result<BotToneSnapshot> = Result.success(BotToneSnapshot(botId, null))
    override suspend fun updateTone(host: HostProfile, botId: String, fileName: String, content: String): Result<BotToneSnapshot> =
        error("unused")
    override suspend fun deleteTone(host: HostProfile, botId: String): Result<Unit> = error("unused")
    override suspend fun revokePage(host: HostProfile, botId: String, pageId: String): Result<BotPageSummary> = error("unused")
    override suspend fun loadChecklist(host: HostProfile, botId: String, blockId: String): Result<BotChecklistSnapshot> = error("unused")
    override suspend fun setChecklistItem(
        host: HostProfile,
        botId: String,
        blockId: String,
        itemId: String,
        checked: Boolean,
        conversationId: String?,
    ): Result<BotChecklistSnapshot> = error("unused")
    override suspend fun loadDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> =
        Result.failure(ParityFailureException("not_found", "없음", httpStatus = 404))
    override suspend fun previewDashboard(
        host: HostProfile,
        botId: String,
        goal: String,
        milestones: List<BotDashboardMilestoneDraft>,
        widgets: List<String>?,
        staleAfterSec: Long?,
    ): Result<BotDashboardSnapshot> = error("unused")
    override suspend fun confirmDashboard(
        host: HostProfile,
        botId: String,
        previewSha256: String,
        requestId: String?,
        milestones: List<BotDashboardMilestoneDraft>?,
    ): Result<BotDashboardConfirmReceipt> = error("unused")
    override suspend fun updateDecisions(
        host: HostProfile,
        botId: String,
        items: List<BotDashboardDecisionDraft>,
        expectedDecisionsVersion: String?,
    ): Result<List<BotDashboardDecisionItem>> = error("unused")
    override suspend fun recordDashboardMetrics(
        host: HostProfile,
        botId: String,
        metrics: List<BotDashboardMetricDraft>,
    ): Result<List<BotDashboardMetric>> = error("unused")
    override suspend fun deleteDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> =
        error("unused")
    override suspend fun restoreDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> =
        error("unused")
    override suspend fun loadMemory(host: HostProfile, botId: String, includeInactive: Boolean): Result<List<BotMemoryNote>> =
        Result.success(emptyList())
    override suspend fun createMemory(host: HostProfile, botId: String, draft: BotMemoryDraft): Result<BotMemoryReceipt> = error("unused")
    override suspend fun updateMemory(host: HostProfile, botId: String, noteId: String, draft: BotMemoryDraft): Result<BotMemoryReceipt> =
        error("unused")
    override suspend fun approveMemory(host: HostProfile, botId: String, noteId: String, draft: BotMemoryDraft): Result<BotMemoryReceipt> =
        error("unused")
    override suspend fun forgetMemory(host: HostProfile, botId: String, noteId: String, expectedRev: Long): Result<BotMemoryForgetReceipt> =
        error("unused")
}
