package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotChecklistItem
import com.agentflow.mobile.core.model.BotChecklistSnapshot
import com.agentflow.mobile.core.model.BotDashboardConfirmReceipt
import com.agentflow.mobile.core.model.BotDashboardConfirmed
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardFreshness
import com.agentflow.mobile.core.model.BotDashboardLayout
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotDashboardStateKind
import com.agentflow.mobile.core.model.BotMemoryDraft
import com.agentflow.mobile.core.model.BotMemoryForgetReceipt
import com.agentflow.mobile.core.model.BotMemoryNote
import com.agentflow.mobile.core.model.BotMemoryReceipt
import com.agentflow.mobile.core.model.BotPageBundle
import com.agentflow.mobile.core.model.BotPageSummary
import com.agentflow.mobile.core.model.BotToneSnapshot
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.BotParityRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.viewmodel.BotParityViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class BotParityViewModelTest {
    private val dispatcher = StandardTestDispatcher()
    private val hostA = HostProfile(
        id = "h1",
        displayName = "Host A",
        baseUrl = "https://host-a.ts.net",
        scope = MobileScope.MOBILE_STANDARD.wire,
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        pairedAtEpochMs = 1L,
    )
    private val hostB = hostA.copy(id = "h2", displayName = "Host B", baseUrl = "https://host-b.ts.net")

    private open class FakeBotParityRepo : BotParityRepository {
        override suspend fun loadTone(host: HostProfile, botId: String): Result<BotToneSnapshot> =
            Result.success(BotToneSnapshot(botId, null))
        override suspend fun updateTone(host: HostProfile, botId: String, fileName: String, content: String): Result<BotToneSnapshot> =
            Result.failure(ParityFailureException("owner_approval_required", "desktop only", httpStatus = 403))
        override suspend fun deleteTone(host: HostProfile, botId: String): Result<Unit> =
            Result.failure(ParityFailureException("owner_approval_required", "desktop only", httpStatus = 403))
        override suspend fun loadPages(host: HostProfile, botId: String): Result<List<BotPageSummary>> =
            Result.success(emptyList())
        override suspend fun loadPageBundle(host: HostProfile, botId: String, pageId: String): Result<BotPageBundle> =
            Result.failure(ParityFailureException("page_revoked", "revoked", httpStatus = 410, isGone = true))
        override suspend fun revokePage(host: HostProfile, botId: String, pageId: String): Result<BotPageSummary> =
            error("unused")
        override suspend fun loadChecklist(host: HostProfile, botId: String, blockId: String): Result<BotChecklistSnapshot> =
            Result.failure(ParityFailureException("capability_unavailable", "off", httpStatus = 501, isCapabilityUnavailable = true))
        override suspend fun setChecklistItem(host: HostProfile, botId: String, blockId: String, itemId: String, checked: Boolean, conversationId: String?): Result<BotChecklistSnapshot> =
            error("unused")
        override suspend fun loadDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> =
            Result.success(
                BotDashboardSnapshot.Active(
                    botId = botId,
                    starterQuestions = emptyList(),
                    confirmedVersion = 1L,
                    codingComplete = false,
                    state = BotDashboardStateKind.EMPTY,
                    goal = "g-${host.id}",
                    milestones = emptyList(),
                    preview = null,
                    confirmed = null,
                    confirmedAt = null,
                    confirmedBy = null,
                    metrics = emptyList(),
                    decisionItems = emptyList(),
                    pendingApprovalsCount = 0L,
                    staleAfterSec = 60L,
                    lastDataUpdatedAt = null,
                    freshness = BotDashboardFreshness.UNKNOWN,
                    stale = false,
                    completionTruth = "bot_milestone",
                ),
            )
        override suspend fun previewDashboard(host: HostProfile, botId: String, goal: String, milestones: List<BotDashboardMilestoneDraft>, widgets: List<String>?, staleAfterSec: Long?): Result<BotDashboardSnapshot> =
            error("unused")
        override suspend fun confirmDashboard(host: HostProfile, botId: String, previewSha256: String, requestId: String?, milestones: List<BotDashboardMilestoneDraft>?): Result<BotDashboardConfirmReceipt> =
            error("unused")
        override suspend fun updateDecisions(host: HostProfile, botId: String, items: List<BotDashboardDecisionDraft>): Result<List<BotDashboardDecisionItem>> =
            error("unused")
        override suspend fun loadMemory(host: HostProfile, botId: String, includeInactive: Boolean): Result<List<BotMemoryNote>> =
            Result.success(emptyList())
        override suspend fun createMemory(host: HostProfile, botId: String, draft: BotMemoryDraft): Result<BotMemoryReceipt> =
            Result.failure(ParityFailureException("conflict", "rev changed", httpStatus = 409, isConflict = true))
        override suspend fun updateMemory(host: HostProfile, botId: String, noteId: String, draft: BotMemoryDraft): Result<BotMemoryReceipt> =
            Result.failure(ParityFailureException("conflict", "rev changed", httpStatus = 409, isConflict = true))
        override suspend fun approveMemory(host: HostProfile, botId: String, noteId: String, draft: BotMemoryDraft): Result<BotMemoryReceipt> =
            error("unused")
        override suspend fun forgetMemory(host: HostProfile, botId: String, noteId: String, expectedRev: Long): Result<BotMemoryForgetReceipt> =
            error("unused")
    }

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun hostSwitchDiscardsStaleResponse() = runTest {
        val gateA = CompletableDeferred<Result<BotToneSnapshot>>()
        val repo = object : FakeBotParityRepo() {
            override suspend fun loadTone(host: HostProfile, botId: String): Result<BotToneSnapshot> =
                if (host.id == "h1") gateA.await() else Result.success(BotToneSnapshot("b1", null))
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        vm.bind(hostB, "b1")
        gateA.complete(Result.success(BotToneSnapshot("stale-bot", null)))
        advanceUntilIdle()

        assertEquals("h2", vm.state.value.hostId)
        assertEquals("b1", vm.state.value.tone?.botId)
    }

    @Test
    fun memoryConflictPreservesDraftAnd410ClearsDashboard() = runTest {
        val repo = object : FakeBotParityRepo() {
            override suspend fun loadDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> =
                Result.failure(ParityFailureException("dashboard_revoked", "gone", httpStatus = 410, isGone = true))
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        assertTrue(vm.state.value.dashboardRevoked)
        assertNull(vm.state.value.dashboard)

        val draft = BotMemoryDraft(title = "Draft title", body = "Draft body")
        vm.editMemoryDraft(draft)
        vm.saveMemoryDraft()
        advanceUntilIdle()

        assertTrue(vm.state.value.memoryConflict)
        assertNotNull(vm.state.value.memoryDraft)
        assertEquals("Draft title", vm.state.value.memoryDraft?.title)
    }

    @Test
    fun toneMutationSurfacesErrorFailClosed() = runTest {
        val vm = BotParityViewModel(FakeBotParityRepo())
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        vm.attemptToneUpdate("tone.md", "hello")
        advanceUntilIdle()
        assertEquals("desktop only", vm.state.value.toneError)
    }

    @Test
    fun checklistSelectionLoadsBlockAndTogglesItem() = runTest {
        val repo = object : FakeBotParityRepo() {
            override suspend fun loadChecklist(host: HostProfile, botId: String, blockId: String): Result<BotChecklistSnapshot> =
                Result.success(
                    BotChecklistSnapshot(
                        botId = botId,
                        blockId = blockId,
                        conversationId = "conv-1",
                        items = listOf(BotChecklistItem("i1", false, "2026-12-22T00:00:00Z")),
                        isRunDoneTruth = false,
                        createsApproval = false,
                    ),
                )
            override suspend fun setChecklistItem(
                host: HostProfile,
                botId: String,
                blockId: String,
                itemId: String,
                checked: Boolean,
                conversationId: String?,
            ): Result<BotChecklistSnapshot> =
                Result.success(
                    BotChecklistSnapshot(
                        botId = botId,
                        blockId = blockId,
                        conversationId = conversationId,
                        items = listOf(BotChecklistItem(itemId, checked, "2026-12-22T00:00:01Z")),
                        isRunDoneTruth = false,
                        createsApproval = false,
                    ),
                )
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        vm.syncChecklistBlockIds(listOf("blk-1", "bad/id"))
        advanceUntilIdle()
        assertEquals(listOf("blk-1"), vm.state.value.availableChecklistBlockIds)
        assertEquals("blk-1", vm.state.value.checklistBlockId)
        assertEquals(false, vm.state.value.checklist?.items?.single()?.checked)

        vm.toggleChecklistItem("i1", true, "conv-1")
        advanceUntilIdle()
        assertEquals(true, vm.state.value.checklist?.items?.single()?.checked)
    }

    @Test
    fun refreshAllDoesNotStrandMutatingMemoryFlag() = runTest {
        val gate = CompletableDeferred<Result<BotMemoryForgetReceipt>>()
        val note = BotMemoryNote(
            botId = "b1", noteId = "n1", rev = 1L, title = "t", body = "b", bodySha256 = "sha",
            provenance = "owner", status = "active", sourceRunId = null, sourceTaint = 0L,
            sourceRef = null, scopeRef = null, pinned = false, priority = 0L, expiresAt = null,
            createdAt = 1L, updatedAt = 1L, expiryNoticeEmitted = false,
        )
        val repo = object : FakeBotParityRepo() {
            override suspend fun forgetMemory(host: HostProfile, botId: String, noteId: String, expectedRev: Long): Result<BotMemoryForgetReceipt> =
                gate.await()
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.forgetMemory(note)
        assertTrue(vm.state.value.mutatingMemory)
        vm.refreshAll()
        gate.complete(Result.success(BotMemoryForgetReceipt(true, "b1", "n1", 2L, 10L, 2L)))
        advanceUntilIdle()

        assertFalse(vm.state.value.mutatingMemory)
    }

    @Test
    fun rebindingSameHostAndBotWithNullChecklistPreservesDraftAndChecklistBlock() = runTest {
        val repo = object : FakeBotParityRepo() {
            override suspend fun loadChecklist(host: HostProfile, botId: String, blockId: String): Result<BotChecklistSnapshot> =
                Result.success(BotChecklistSnapshot(botId, blockId, null, emptyList(), false, false))
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        vm.syncChecklistBlockIds(listOf("blk-1"))
        val draft = BotMemoryDraft(title = "Keep me", body = "Do not wipe")
        vm.editMemoryDraft(draft)
        advanceUntilIdle()

        vm.bind(hostA, "b1", checklistBlockId = null)
        advanceUntilIdle()

        assertEquals("blk-1", vm.state.value.checklistBlockId)
        assertEquals("Keep me", vm.state.value.memoryDraft?.title)
    }

    @Test
    fun approveMemoryLeavesEditedFieldsNullAndDistinguishesInvalidNoteStatus() = runTest {
        var capturedDraft: BotMemoryDraft? = null
        val pendingNote = BotMemoryNote(
            botId = "b1", noteId = "n1", rev = 1L, title = "Bot title", body = "Bot body", bodySha256 = "sha",
            provenance = "bot_proposed", status = "pending", sourceRunId = "r1", sourceTaint = 0L,
            sourceRef = null, scopeRef = null, pinned = false, priority = 0L, expiresAt = null,
            createdAt = 1L, updatedAt = 1L, expiryNoticeEmitted = false,
        )
        val repo = object : FakeBotParityRepo() {
            override suspend fun approveMemory(host: HostProfile, botId: String, noteId: String, draft: BotMemoryDraft): Result<BotMemoryReceipt> {
                capturedDraft = draft
                return Result.failure(ParityFailureException("invalid_note_status", "not pending", httpStatus = 409, isConflict = true))
            }
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.approveMemoryProposal(pendingNote)
        advanceUntilIdle()

        assertNull(capturedDraft?.editedTitle)
        assertNull(capturedDraft?.editedBody)
        assertFalse(vm.state.value.memoryConflict)
        assertEquals("not pending", vm.state.value.memoryError)
    }

    @Test
    fun confirmDashboardReusesRequestIdAcrossRetryForSamePreviewSha() = runTest {
        val ids = mutableListOf<String?>()
        val repo = object : FakeBotParityRepo() {
            override suspend fun confirmDashboard(
                host: HostProfile,
                botId: String,
                previewSha256: String,
                requestId: String?,
                milestones: List<BotDashboardMilestoneDraft>?,
            ): Result<BotDashboardConfirmReceipt> {
                ids += requestId
                return if (ids.size == 1) {
                    Result.failure(ParityFailureException("network_error", "timeout"))
                } else {
                    Result.success(
                        BotDashboardConfirmReceipt(
                            botId = botId,
                            confirmed = BotDashboardConfirmed(
                                layout = BotDashboardLayout("g", emptyList(), emptyList(), 60L, emptyList()),
                                layoutSha256 = previewSha256,
                                version = 1L,
                                confirmedAt = 10L,
                                confirmedBy = "mobile:standard",
                                requestId = requestId.orEmpty(),
                                codingComplete = false,
                                completionTruth = "bot_milestone",
                            ),
                            confirmedVersion = 1L,
                            confirmedAt = 10L,
                            requestId = requestId.orEmpty(),
                            idempotentReplay = true,
                            codingComplete = false,
                            completionTruth = "bot_milestone",
                        ),
                    )
                }
            }
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        vm.confirmDashboard("sha-1")
        advanceUntilIdle()
        vm.confirmDashboard("sha-1")
        advanceUntilIdle()

        assertEquals(2, ids.size)
        assertNotNull(ids[0])
        assertEquals(ids[0], ids[1])
    }
}
