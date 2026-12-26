package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotChecklistItem
import com.agentflow.mobile.core.model.BotChecklistSnapshot
import com.agentflow.mobile.core.model.BotDashboardConfirmReceipt
import com.agentflow.mobile.core.model.BotDashboardConfirmed
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardEvidence
import com.agentflow.mobile.core.model.BotDashboardFreshness
import com.agentflow.mobile.core.model.BotDashboardLayout
import com.agentflow.mobile.core.model.BotDashboardMetric
import com.agentflow.mobile.core.model.BotDashboardMetricDraft
import com.agentflow.mobile.core.model.BotDashboardMilestone
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardPreview
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotDashboardStateKind
import com.agentflow.mobile.core.model.BotMemoryDraft
import com.agentflow.mobile.core.model.BotMemoryForgetReceipt
import com.agentflow.mobile.core.model.BotMemoryNote
import com.agentflow.mobile.core.model.BotMemoryReceipt
import com.agentflow.mobile.core.model.BotPageBundle
import com.agentflow.mobile.core.model.BotPageSummary
import com.agentflow.mobile.core.model.BotToneSnapshot
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.BotParityRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.viewmodel.BotParityViewModel
import com.agentflow.mobile.viewmodel.isCrossProjectBot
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
        override suspend fun updateDecisions(host: HostProfile, botId: String, items: List<BotDashboardDecisionDraft>, expectedDecisionsVersion: String?): Result<List<BotDashboardDecisionItem>> =
            error("unused")
        override suspend fun recordDashboardMetrics(host: HostProfile, botId: String, metrics: List<BotDashboardMetricDraft>): Result<List<BotDashboardMetric>> =
            error("unused")
        override suspend fun deleteDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> =
            error("unused")
        override suspend fun restoreDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> =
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

    private fun decision(id: String, status: String = "open", links: List<BotDashboardEvidence> = emptyList()) =
        BotDashboardDecisionItem(id, "title-$id", "reason-$id", status, links, 1L)

    private class DecisionRepo(
        var stored: List<BotDashboardDecisionItem>,
        var storedVersion: String? = "v1",
    ) : FakeBotParityRepo() {
        var loadFailure: Throwable? = null
        var writeFailure: Throwable? = null
        var onWrite: (() -> Result<List<BotDashboardDecisionItem>>?)? = null
        var slowRead: CompletableDeferred<Unit>? = null
        var slowTone: CompletableDeferred<Unit>? = null
        var slowWrite: CompletableDeferred<Unit>? = null
        val writes = mutableListOf<List<BotDashboardDecisionDraft>>()
        val sentVersions = mutableListOf<String?>()

        override suspend fun loadTone(host: HostProfile, botId: String): Result<BotToneSnapshot> {
            slowTone?.let {
                slowTone = null
                it.await()
            }
            return super.loadTone(host, botId)
        }

        override suspend fun loadDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> {
            loadFailure?.let { return Result.failure(it) }
            val read = stored
            val version = storedVersion
            slowRead?.let {
                slowRead = null
                it.await()
            }
            return super.loadDashboard(host, botId).map {
                (it as BotDashboardSnapshot.Active).copy(decisionItems = read, decisionsVersion = version)
            }
        }

        override suspend fun updateDecisions(
            host: HostProfile,
            botId: String,
            items: List<BotDashboardDecisionDraft>,
            expectedDecisionsVersion: String?,
        ): Result<List<BotDashboardDecisionItem>> {
            writes += items
            sentVersions += expectedDecisionsVersion
            slowWrite?.let {
                slowWrite = null
                it.await()
            }
            onWrite?.invoke()?.let { return it }
            writeFailure?.let { return Result.failure(it) }
            stored = items.map {
                BotDashboardDecisionItem(requireNotNull(it.itemId), it.title, it.reason, it.status, it.evidenceLinks, 2L)
            }
            return Result.success(stored)
        }
    }

    private fun shownDecisions(vm: BotParityViewModel) =
        (vm.state.value.dashboard as BotDashboardSnapshot.Active).decisionItems

    @Test
    fun confirmingADecisionKeepsItemsAddedAfterTheScreenOpened() = runTest {
        val link = BotDashboardEvidence("bot_message", "m1", "message", true)
        val repo = DecisionRepo(listOf(decision("a", links = listOf(link))))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        repo.stored = listOf(decision("a", links = listOf(link)), decision("b"), decision("c", "dismissed"))

        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()

        val sent = repo.writes.single()
        assertEquals(listOf("a" to "resolved", "b" to "open", "c" to "dismissed"), sent.map { it.itemId to it.status })
        assertEquals(listOf(link), sent.first().evidenceLinks)
        assertEquals("reason-b", sent[1].reason)
        assertEquals(listOf("resolved", "open", "dismissed"), shownDecisions(vm).map { it.status })
        assertFalse(vm.state.value.mutatingDashboard)
    }

    @Test
    fun aDecisionRemovedMeanwhileIsNotCreatedAgain() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        repo.stored = listOf(decision("b"))

        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()

        assertTrue(repo.writes.isEmpty())
        assertEquals(listOf("b"), shownDecisions(vm).map { it.itemId })
        assertEquals("그 사이 없어진 항목이에요. 목록을 새로 불러왔어요.", vm.state.value.dashboardError)
    }

    @Test
    fun aDecisionAnotherDeviceAlreadyMadeIsNotOverwritten() = runTest {
        listOf("dismissed", "resolved", "never-seen-status").forEach { status ->
            val repo = DecisionRepo(listOf(decision("a")))
            val vm = BotParityViewModel(repo)
            vm.bind(hostA, "b1")
            advanceUntilIdle()
            repo.stored = listOf(decision("a", status))

            vm.confirmDecision(shownDecisions(vm).single())
            advanceUntilIdle()

            assertTrue(repo.writes.isEmpty())
            assertEquals(status, shownDecisions(vm).single().status)
            assertEquals("그 사이 정해졌거나 상태가 바뀐 항목이에요. 목록을 새로 불러왔어요.", vm.state.value.dashboardError)
        }
    }

    @Test
    fun anItemWhoseContentChangedIsShownAgainInsteadOfConfirmed() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        repo.stored = listOf(decision("a").copy(title = "환불"))

        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()
        assertTrue(repo.writes.isEmpty())
        assertEquals("환불", shownDecisions(vm).single().title)
        assertEquals("그 사이 내용이 바뀐 항목이에요. 새 내용을 보고 다시 눌러 주세요.", vm.state.value.dashboardError)

        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()
        assertEquals("resolved", shownDecisions(vm).single().status)
    }

    @Test
    fun anItemWhoseEvidenceChangedIsShownAgainInsteadOfConfirmed() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        repo.stored = listOf(decision("a", links = listOf(BotDashboardEvidence("bot_message", "m1", "message", true))))

        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()

        assertTrue(repo.writes.isEmpty())
        assertEquals("그 사이 내용이 바뀐 항목이에요. 새 내용을 보고 다시 눌러 주세요.", vm.state.value.dashboardError)
    }

    @Test
    fun onlyTheShownItemIsChangedWhenAnotherHasTheSameNumber() = runTest {
        val link = BotDashboardEvidence("bot_message", "m1", "message", true)
        val shown = decision("a", links = listOf(link))
        val others = listOf(
            shown.copy(title = "못 본 항목"),
            shown.copy(reason = "다른 이유"),
            shown.copy(evidenceLinks = emptyList()),
            shown.copy(status = "dismissed"),
        )
        others.forEach { other ->
            listOf(listOf(shown, other), listOf(other, shown)).forEach { latest ->
                val repo = DecisionRepo(listOf(shown))
                val vm = BotParityViewModel(repo)
                vm.bind(hostA, "b1")
                advanceUntilIdle()
                repo.stored = latest

                vm.confirmDecision(shownDecisions(vm).single())
                advanceUntilIdle()

                assertNull(vm.state.value.dashboardError)
                assertEquals(1, repo.writes.size)
                val done = shown.copy(status = "resolved")
                assertEquals(latest.map { (if (it == shown) done else it).copy(updatedAt = 2L) }, repo.stored)
            }
        }
    }

    @Test
    fun theSecondOfTwoItemsWithTheSameNumberIsTheOnlyOneChanged() = runTest {
        val repo = DecisionRepo(listOf(decision("a"), decision("a").copy(title = "둘째 항목")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.confirmDecision(shownDecisions(vm)[1])
        advanceUntilIdle()

        assertNull(vm.state.value.dashboardError)
        assertEquals(1, repo.writes.size)
        assertEquals(listOf("title-a" to "open", "둘째 항목" to "resolved"), repo.stored.map { it.title to it.status })
        assertEquals(repo.stored, shownDecisions(vm))
    }

    @Test
    fun itemsThatLookExactlyTheSameAreNotChangedAndSayWhatToDo() = runTest {
        val repo = DecisionRepo(listOf(decision("a"), decision("a").copy(updatedAt = 5L)))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.confirmDecision(shownDecisions(vm)[1])
        advanceUntilIdle()

        assertTrue(repo.writes.isEmpty())
        assertEquals(2, shownDecisions(vm).size)
        assertEquals(
            "내용까지 똑같은 항목이 둘 이상이라 어느 것인지 알 수 없어 바꾸지 않았어요. 컴퓨터에서 제목을 다르게 적어 새로 더하면 그 항목은 정할 수 있어요.",
            vm.state.value.dashboardError,
        )
    }

    @Test
    fun aChangedItemIsNotMistakenForAnotherWithTheSameNumber() = runTest {
        val shown = decision("a")
        val other = decision("a").copy(title = "다른 항목")
        listOf(
            shown.copy(status = "resolved") to "그 사이 정해졌거나 상태가 바뀐 항목이에요. 목록을 새로 불러왔어요.",
            shown.copy(title = "환불") to "그 사이 내용이 바뀐 항목이에요. 새 내용을 보고 다시 눌러 주세요.",
        ).forEach { (latest, message) ->
            val repo = DecisionRepo(listOf(shown, other))
            val vm = BotParityViewModel(repo)
            vm.bind(hostA, "b1")
            advanceUntilIdle()
            repo.stored = listOf(latest, other)

            vm.confirmDecision(shownDecisions(vm).first())
            advanceUntilIdle()

            assertTrue(repo.writes.isEmpty())
            assertEquals(listOf(latest, other), shownDecisions(vm))
            assertEquals(message, vm.state.value.dashboardError)
        }
    }

    @Test
    fun aSlowRefreshDoesNotUndoAConfirmationOrHideItsFailure() = runTest {
        listOf(null, "owner only").forEach { failure ->
            val repo = DecisionRepo(listOf(decision("a")))
            val vm = BotParityViewModel(repo)
            vm.bind(hostA, "b1")
            advanceUntilIdle()
            val slow = CompletableDeferred<Unit>()
            repo.slowRead = slow
            vm.refreshAll()
            advanceUntilIdle()
            repo.writeFailure = failure?.let { ParityFailureException("owner_confirmation_required", it, httpStatus = 403) }

            vm.confirmDecision(shownDecisions(vm).single())
            advanceUntilIdle()
            slow.complete(Unit)
            advanceUntilIdle()

            assertEquals(if (failure == null) "resolved" else "open", shownDecisions(vm).single().status)
            assertEquals(failure, vm.state.value.dashboardError)
            assertFalse(vm.state.value.loading)
        }
    }

    @Test
    fun aRefreshStillReadingToneDoesNotHideALaterConfirmationFailure() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        val slow = CompletableDeferred<Unit>()
        repo.slowTone = slow
        vm.refreshAll()
        advanceUntilIdle()
        repo.writeFailure = ParityFailureException("owner_confirmation_required", "owner only", httpStatus = 403)

        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()
        slow.complete(Unit)
        advanceUntilIdle()

        assertEquals("owner only", vm.state.value.dashboardError)
        assertEquals("open", shownDecisions(vm).single().status)
        assertFalse(vm.state.value.loading)
    }

    @Test
    fun aConfirmationOfThePreviousBotDoesNotDropTheNextDashboard() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        val write = CompletableDeferred<Unit>()
        repo.slowWrite = write
        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()
        val read = CompletableDeferred<Unit>()
        repo.slowRead = read
        vm.bind(hostA, "b2")
        advanceUntilIdle()

        write.complete(Unit)
        advanceUntilIdle()
        read.complete(Unit)
        advanceUntilIdle()

        assertEquals("b2", (vm.state.value.dashboard as? BotDashboardSnapshot.Active)?.botId)
    }

    @Test
    fun nothingIsWrittenWhenTheLatestListCannotBeRead() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        repo.loadFailure = IllegalArgumentException("offline")

        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()

        assertTrue(repo.writes.isEmpty())
        assertEquals("offline", vm.state.value.dashboardError)
        assertEquals("open", shownDecisions(vm).single().status)
        assertFalse(vm.state.value.mutatingDashboard)
    }

    @Test
    fun aRejectedConfirmationKeepsTheItemOpen() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        repo.writeFailure = ParityFailureException("owner_confirmation_required", "owner only", httpStatus = 403)
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()

        assertEquals(1, repo.writes.size)
        assertEquals("open", shownDecisions(vm).single().status)
        assertEquals("owner only", vm.state.value.dashboardError)
        assertFalse(vm.state.value.dashboardRevoked)
    }

    @Test
    fun confirmDecisionSendsReadVersionAndReloadsWithoutResendingOnConflict() = runTest {
        val repo = DecisionRepo(listOf(decision("a")), storedVersion = "v1")
        repo.onWrite = {
            repo.stored = listOf(decision("a"), decision("b"))
            repo.storedVersion = "v2"
            Result.failure(ParityFailureException("dashboard_decisions_conflict", "changed", httpStatus = 409, isConflict = true))
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()

        assertEquals(1, repo.writes.size)
        assertEquals(listOf<String?>("v1"), repo.sentVersions)
        assertEquals(listOf("a", "b"), shownDecisions(vm).map { it.itemId })
        assertEquals("v2", (vm.state.value.dashboard as BotDashboardSnapshot.Active).decisionsVersion)
        assertEquals(
            "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 보고 다시 눌러 주세요.",
            vm.state.value.dashboardError,
        )
        assertFalse(vm.state.value.mutatingDashboard)

        repo.onWrite = null
        vm.confirmDecision(shownDecisions(vm).first())
        advanceUntilIdle()

        assertEquals(2, repo.writes.size)
        assertEquals(listOf<String?>("v1", "v2"), repo.sentVersions)
        assertEquals(listOf("a" to "resolved", "b" to "open"), repo.stored.map { it.itemId to it.status })
        assertNull((vm.state.value.dashboard as BotDashboardSnapshot.Active).decisionsVersion)
        assertNull(vm.state.value.dashboardError)
    }

    @Test
    fun confirmDecisionKeepsShownListWhenReloadAfterConflictFailsOffline() = runTest {
        val repo = DecisionRepo(listOf(decision("a")), storedVersion = null)
        repo.onWrite = {
            repo.loadFailure = ParityFailureException("network_error", "연결이 끊겼습니다. 다시 불러오세요.")
            Result.failure(ParityFailureException("dashboard_decisions_conflict", "changed", httpStatus = 409, isConflict = true))
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()

        assertEquals(1, repo.writes.size)
        assertEquals(listOf<String?>(null), repo.sentVersions)
        assertEquals(listOf("a"), shownDecisions(vm).map { it.itemId })
        assertEquals(
            "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 불러오지 못했으니 새로 고친 뒤 다시 눌러 주세요.",
            vm.state.value.dashboardError,
        )
        assertFalse(vm.state.value.mutatingDashboard)
    }

    @Test
    fun readOnlyConnectionDoesNotConfirm() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA.copy(scope = MobileScope.MOBILE_READONLY.wire), "b1")
        advanceUntilIdle()

        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()

        assertTrue(repo.writes.isEmpty())
    }

    @Test
    fun dashboardPreviewConfirmMetricDeleteAndRestoreFlow() = runTest {
        val preview = BotDashboardPreview(
            layout = BotDashboardLayout("봄 모집", emptyList(), emptyList(), 60L, emptyList()),
            previewSha256 = "a".repeat(64),
            generatedAt = 1L,
            previewOnly = true,
            confirmed = false,
            countsAsApproval = false,
        )
        val unknownMetric = BotDashboardMetric(
            metricId = "leads",
            label = "문의 수",
            value = null,
            valueState = "unknown",
            isZero = false,
            unit = "건",
            updatedAt = null,
            staleAfterSec = 60L,
            diagnostic = null,
            freshness = BotDashboardFreshness.UNKNOWN,
            stale = false,
        )
        val recordedDrafts = mutableListOf<List<BotDashboardMetricDraft>>()
        var current: BotDashboardSnapshot = BotDashboardSnapshot.Active(
            botId = "b1",
            starterQuestions = emptyList(),
            confirmedVersion = 0L,
            codingComplete = false,
            state = BotDashboardStateKind.EMPTY,
            goal = "",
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
        )
        val repo = object : FakeBotParityRepo() {
            override suspend fun loadDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> =
                Result.success(current)

            override suspend fun previewDashboard(
                host: HostProfile,
                botId: String,
                goal: String,
                milestones: List<BotDashboardMilestoneDraft>,
                widgets: List<String>?,
                staleAfterSec: Long?,
            ): Result<BotDashboardSnapshot> {
                val next = (current as BotDashboardSnapshot.Active).copy(
                    state = BotDashboardStateKind.PREVIEW,
                    goal = goal,
                    preview = preview,
                )
                current = next
                return Result.success(next)
            }

            override suspend fun confirmDashboard(
                host: HostProfile,
                botId: String,
                previewSha256: String,
                requestId: String?,
                milestones: List<BotDashboardMilestoneDraft>?,
            ): Result<BotDashboardConfirmReceipt> {
                val next = (current as BotDashboardSnapshot.Active).copy(
                    state = BotDashboardStateKind.CONFIRMED,
                    confirmedVersion = 1L,
                    preview = null,
                )
                current = next
                return Result.success(
                    BotDashboardConfirmReceipt(
                        botId = botId,
                        confirmed = BotDashboardConfirmed(
                            layout = preview.layout,
                            layoutSha256 = previewSha256,
                            version = 1L,
                            confirmedAt = 2L,
                            confirmedBy = "owner",
                            requestId = requestId.orEmpty(),
                            codingComplete = false,
                            completionTruth = "bot_milestone",
                        ),
                        confirmedVersion = 1L,
                        confirmedAt = 2L,
                        requestId = requestId.orEmpty(),
                        idempotentReplay = false,
                        codingComplete = false,
                        completionTruth = "bot_milestone",
                    ),
                )
            }

            override suspend fun recordDashboardMetrics(
                host: HostProfile,
                botId: String,
                metrics: List<BotDashboardMetricDraft>,
            ): Result<List<BotDashboardMetric>> {
                recordedDrafts.add(metrics)
                val next = (current as BotDashboardSnapshot.Active).copy(metrics = listOf(unknownMetric))
                current = next
                return Result.success(listOf(unknownMetric))
            }

            override suspend fun deleteDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> {
                val next = BotDashboardSnapshot.Deleted(botId, emptyList(), 1L, false, 10L, true)
                current = next
                return Result.success(next)
            }

            override suspend fun restoreDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> {
                val next = BotDashboardSnapshot.Active(
                    botId = botId,
                    starterQuestions = emptyList(),
                    confirmedVersion = 1L,
                    codingComplete = false,
                    state = BotDashboardStateKind.CONFIRMED,
                    goal = "봄 모집",
                    milestones = emptyList(),
                    preview = null,
                    confirmed = null,
                    confirmedAt = 2L,
                    confirmedBy = "owner",
                    metrics = listOf(unknownMetric),
                    decisionItems = emptyList(),
                    pendingApprovalsCount = 0L,
                    staleAfterSec = 60L,
                    lastDataUpdatedAt = null,
                    freshness = BotDashboardFreshness.UNKNOWN,
                    stale = false,
                    completionTruth = "bot_milestone",
                )
                current = next
                return Result.success(next)
            }
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.previewDashboard("봄 모집", listOf(BotDashboardMilestoneDraft("ms-1", "문구 작성")))
        advanceUntilIdle()
        assertEquals(BotDashboardStateKind.PREVIEW, (vm.state.value.dashboard as BotDashboardSnapshot.Active).state)

        vm.confirmDashboard(preview.previewSha256)
        advanceUntilIdle()
        assertEquals(BotDashboardStateKind.CONFIRMED, (vm.state.value.dashboard as BotDashboardSnapshot.Active).state)

        vm.recordMetric("leads", "문의 수", "abc", "건")
        advanceUntilIdle()
        assertTrue(recordedDrafts.isEmpty())
        assertEquals("지표 값은 숫자로 입력하거나 비워 두세요.", vm.state.value.dashboardError)

        vm.recordMetric("leads", "문의 수", "", "건")
        advanceUntilIdle()
        assertEquals(1, recordedDrafts.size)
        assertNull(recordedDrafts.single().single().value)
        assertNull((vm.state.value.dashboard as BotDashboardSnapshot.Active).metrics.single().value)

        vm.deleteDashboard()
        advanceUntilIdle()
        assertTrue(vm.state.value.dashboard is BotDashboardSnapshot.Deleted)

        vm.restoreDashboard()
        advanceUntilIdle()
        assertEquals(BotDashboardStateKind.CONFIRMED, (vm.state.value.dashboard as BotDashboardSnapshot.Active).state)
    }

    @Test
    fun dashboardMutationsBlockedWhenReadonlyEstopOrCrossProject() = runTest {
        var calls = 0
        val repo = object : FakeBotParityRepo() {
            override suspend fun previewDashboard(host: HostProfile, botId: String, goal: String, milestones: List<BotDashboardMilestoneDraft>, widgets: List<String>?, staleAfterSec: Long?): Result<BotDashboardSnapshot> {
                calls++
                error("blocked")
            }
            override suspend fun recordDashboardMetrics(host: HostProfile, botId: String, metrics: List<BotDashboardMetricDraft>): Result<List<BotDashboardMetric>> {
                calls++
                error("blocked")
            }
            override suspend fun deleteDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> {
                calls++
                error("blocked")
            }
            override suspend fun restoreDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> {
                calls++
                error("blocked")
            }
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA.copy(scope = MobileScope.MOBILE_READONLY.wire), "b1")
        advanceUntilIdle()
        assertEquals("보기 권한 연결에서는 대시보드를 바꿀 수 없어요.", vm.state.value.dashboardMutationBlockedReason)
        vm.previewDashboard("g", listOf(BotDashboardMilestoneDraft("ms-1", "t")))
        vm.recordMetric("m1", "l", "", "")
        vm.deleteDashboard()
        vm.restoreDashboard()
        advanceUntilIdle()
        assertEquals(0, calls)

        vm.bind(hostA, "b1")
        advanceUntilIdle()
        vm.updateDashboardGuards(estopActive = true)
        assertEquals("긴급 정지가 켜져 있어 대시보드를 바꿀 수 없어요.", vm.state.value.dashboardMutationBlockedReason)
        vm.previewDashboard("g", listOf(BotDashboardMilestoneDraft("ms-1", "t")))
        vm.recordMetric("m1", "l", "", "")
        vm.deleteDashboard()
        vm.restoreDashboard()
        advanceUntilIdle()
        assertEquals(0, calls)

        vm.updateDashboardGuards(estopActive = false, crossProjectBlocked = true)
        assertEquals("다른 프로젝트에 속한 봇의 대시보드는 여기서 바꿀 수 없어요.", vm.state.value.dashboardMutationBlockedReason)
        vm.previewDashboard("g", listOf(BotDashboardMilestoneDraft("ms-1", "t")))
        vm.recordMetric("m1", "l", "", "")
        vm.deleteDashboard()
        vm.restoreDashboard()
        advanceUntilIdle()
        assertEquals(0, calls)
    }

    @Test
    fun dashboardMutationDiscardsLateResponseAfterBotSwitch() = runTest {
        val gate = CompletableDeferred<Result<BotDashboardSnapshot>>()
        val repo = object : FakeBotParityRepo() {
            override suspend fun deleteDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> =
                gate.await()
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.deleteDashboard()
        vm.bind(hostA, "b2")
        advanceUntilIdle()
        gate.complete(Result.success(BotDashboardSnapshot.Deleted("b1", emptyList(), 1L, false, 99L, true)))
        advanceUntilIdle()

        assertEquals("b2", vm.state.value.botId)
        assertEquals("b2", vm.state.value.dashboard?.botId)
        assertTrue(vm.state.value.dashboard is BotDashboardSnapshot.Active)
        assertFalse(vm.state.value.mutatingDashboard)
    }

    @Test
    fun dashboardMutationLocksOutDuplicateTaps() = runTest {
        val gate = CompletableDeferred<Result<List<BotDashboardMetric>>>()
        var metricCalls = 0
        var deleteCalls = 0
        val repo = object : FakeBotParityRepo() {
            override suspend fun recordDashboardMetrics(
                host: HostProfile,
                botId: String,
                metrics: List<BotDashboardMetricDraft>,
            ): Result<List<BotDashboardMetric>> {
                metricCalls++
                return gate.await()
            }

            override suspend fun deleteDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> {
                deleteCalls++
                error("should not run while locked")
            }
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.recordMetric("m1", "지표", "1", "건")
        assertTrue(vm.state.value.mutatingDashboard)
        vm.recordMetric("m1", "지표", "2", "건")
        vm.deleteDashboard()
        gate.complete(Result.success(emptyList()))
        advanceUntilIdle()

        assertEquals(1, metricCalls)
        assertEquals(0, deleteCalls)
        assertFalse(vm.state.value.mutatingDashboard)
    }

    @Test
    fun previewDashboardGoalAndFirstMilestonePreservesMilestonesEvidenceWidgetsAndStaleAfterSec() = runTest {
        var sentGoal: String? = null
        var sentMilestones: List<BotDashboardMilestoneDraft> = emptyList()
        var sentWidgets: List<String>? = null
        var sentStaleAfterSec: Long? = null
        val evidence = BotDashboardEvidence("bot_run", "run-1", "근거", verified = true)
        val firstMilestone = BotDashboardMilestone("ms-a", "첫 단계", "completed", listOf(evidence), true, "bot_milestone")
        val secondMilestone = BotDashboardMilestone("ms-b", "둘째 단계", "in_progress", listOf(evidence), false, "bot_milestone")
        val confirmedLayout = BotDashboardLayout(
            goal = "기존 목표",
            milestones = listOf(firstMilestone, secondMilestone),
            widgets = listOf("kpi", "decisions"),
            staleAfterSec = 180L,
            starterQuestions = emptyList(),
        )
        val existing = BotDashboardSnapshot.Active(
            botId = "b1",
            starterQuestions = emptyList(),
            confirmedVersion = 2L,
            codingComplete = false,
            state = BotDashboardStateKind.CONFIRMED,
            goal = "기존 목표",
            milestones = confirmedLayout.milestones,
            preview = null,
            confirmed = BotDashboardConfirmed(
                layout = confirmedLayout,
                layoutSha256 = "a".repeat(64),
                version = 2L,
                confirmedAt = 10L,
                confirmedBy = "owner",
                requestId = "req-1",
                codingComplete = false,
                completionTruth = "bot_milestone",
            ),
            confirmedAt = 10L,
            confirmedBy = "owner",
            metrics = emptyList(),
            decisionItems = emptyList(),
            pendingApprovalsCount = 0L,
            staleAfterSec = 180L,
            lastDataUpdatedAt = null,
            freshness = BotDashboardFreshness.FRESH,
            stale = false,
            completionTruth = "bot_milestone",
        )
        val repo = object : FakeBotParityRepo() {
            override suspend fun loadDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> =
                Result.success(existing)

            override suspend fun previewDashboard(
                host: HostProfile,
                botId: String,
                goal: String,
                milestones: List<BotDashboardMilestoneDraft>,
                widgets: List<String>?,
                staleAfterSec: Long?,
            ): Result<BotDashboardSnapshot> {
                sentGoal = goal
                sentMilestones = milestones
                sentWidgets = widgets
                sentStaleAfterSec = staleAfterSec
                return Result.success(existing)
            }
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.previewDashboardGoalAndFirstMilestone("새 목표", "수정한 첫 단계")
        advanceUntilIdle()

        assertEquals("새 목표", sentGoal)
        assertEquals(listOf("kpi", "decisions"), sentWidgets)
        assertEquals(180L, sentStaleAfterSec)
        assertEquals(2, sentMilestones.size)
        assertEquals(BotDashboardMilestoneDraft("ms-a", "수정한 첫 단계", "in_progress", listOf(evidence)), sentMilestones[0])
        assertEquals(BotDashboardMilestoneDraft("ms-b", "둘째 단계", "in_progress", listOf(evidence)), sentMilestones[1])
    }

    @Test
    fun hostModesBlockDashboardMutationsAndCarryAcrossSameHostBotSwitch() = runTest {
        var calls = 0
        val repo = object : FakeBotParityRepo() {
            override suspend fun deleteDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> {
                calls++
                error("blocked")
            }
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.updateDashboardGuards(estopActive = false, hostMode = HostMode.BOOT_HOLD)
        assertEquals("컴퓨터가 재개 대기 상태라 대시보드를 바꿀 수 없어요.", vm.state.value.dashboardMutationBlockedReason)
        vm.deleteDashboard()
        advanceUntilIdle()
        assertEquals(0, calls)

        vm.bind(hostA, "b2")
        advanceUntilIdle()
        assertEquals(HostMode.BOOT_HOLD, vm.state.value.hostMode)

        vm.updateDashboardGuards(estopActive = false, hostMode = HostMode.QUARANTINE)
        assertEquals("호스트 점검 중이라 대시보드를 바꿀 수 없어요.", vm.state.value.dashboardMutationBlockedReason)
        vm.deleteDashboard()
        advanceUntilIdle()
        assertEquals(0, calls)

        vm.updateDashboardGuards(estopActive = false, hostMode = HostMode.ADOPTING)
        assertEquals("호스트 점검 중이라 대시보드를 바꿀 수 없어요.", vm.state.value.dashboardMutationBlockedReason)
        vm.deleteDashboard()
        advanceUntilIdle()
        assertEquals(0, calls)
    }

    @Test
    fun crossProjectBotMatchesOnlyWhenBothProjectIdsExistAndDiffer() {
        assertTrue(isCrossProjectBot("proj-a", "proj-b"))
        assertFalse(isCrossProjectBot("proj-a", "proj-a"))
        assertFalse(isCrossProjectBot(null, "proj-b"))
        assertFalse(isCrossProjectBot("proj-a", null))
        assertFalse(isCrossProjectBot(" ", "proj-b"))
    }

    @Test
    fun lateRefreshAllMemoryDoesNotOverwriteNewerEditAndAdoptLatestRevPreservesDraft() = runTest {
        val staleNote = BotMemoryNote(
            botId = "b1", noteId = "n1", rev = 1L, title = "old", body = "old", bodySha256 = "sha1",
            provenance = "owner", status = "active", sourceRunId = null, sourceTaint = 0L,
            sourceRef = null, scopeRef = null, pinned = false, priority = 0L, expiresAt = null,
            createdAt = 1L, updatedAt = 1L, expiryNoticeEmitted = false,
        )
        val latestNote = staleNote.copy(rev = 3L, title = "remote", body = "remote body", bodySha256 = "sha3")
        val slowMemGate = CompletableDeferred<Unit>()
        var blockNextMem = false
        var serverNotes = listOf(staleNote)
        val repo = object : FakeBotParityRepo() {
            override suspend fun loadMemory(host: HostProfile, botId: String, includeInactive: Boolean): Result<List<BotMemoryNote>> {
                if (blockNextMem) {
                    blockNextMem = false
                    slowMemGate.await()
                    return Result.success(listOf(staleNote))
                }
                return Result.success(serverNotes)
            }
            override suspend fun updateMemory(host: HostProfile, botId: String, noteId: String, draft: BotMemoryDraft): Result<BotMemoryReceipt> {
                if (draft.expectedRev != serverNotes.single().rev) {
                    return Result.failure(ParityFailureException("memory_conflict", "rev changed", httpStatus = 409, isConflict = true))
                }
                val saved = latestNote.copy(rev = 4L, title = draft.title, body = draft.body, bodySha256 = "sha4")
                serverNotes = listOf(saved)
                return Result.success(BotMemoryReceipt(saved, 4L))
            }
        }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        blockNextMem = true
        vm.refreshAll()
        advanceUntilIdle()

        serverNotes = listOf(latestNote)
        vm.editMemoryDraft(
            BotMemoryDraft(
                noteId = "n1",
                title = "my draft",
                body = "my body",
                expectedRev = 1L,
                expectedBodySha256 = "sha1",
            ),
        )
        vm.saveMemoryDraft()
        advanceUntilIdle()
        assertTrue(vm.state.value.memoryConflict)
        assertEquals(listOf(3L), vm.state.value.memoryNotes.map { it.rev })

        slowMemGate.complete(Unit)
        advanceUntilIdle()
        assertEquals(listOf(3L), vm.state.value.memoryNotes.map { it.rev })

        vm.adoptLatestMemoryRev("n1")
        assertFalse(vm.state.value.memoryConflict)
        assertEquals("my draft", vm.state.value.memoryDraft?.title)
        assertEquals("my body", vm.state.value.memoryDraft?.body)
        assertEquals(3L, vm.state.value.memoryDraft?.expectedRev)
        assertEquals("sha3", vm.state.value.memoryDraft?.expectedBodySha256)

        vm.saveMemoryDraft()
        advanceUntilIdle()
        assertNull(vm.state.value.memoryDraft)
        assertEquals(listOf(4L), vm.state.value.memoryNotes.map { it.rev })
    }

    @Test
    fun confirmDecisionPassesExpectedVersionAndReloadsOnConflict() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        repo.writeFailure = ParityFailureException("dashboard_decisions_conflict", "conflict", httpStatus = 409, isConflict = true)
        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()

        assertEquals(listOf("v1"), repo.sentVersions)
        assertEquals(
            "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 보고 다시 눌러 주세요.",
            vm.state.value.dashboardError,
        )
        assertFalse(vm.state.value.dashboardRevoked)

        repo.writeFailure = null
        repo.storedVersion = "v9"
        vm.confirmDecision(shownDecisions(vm).single())
        advanceUntilIdle()

        assertEquals(listOf("v1", "v9"), repo.sentVersions)
        assertEquals("resolved", shownDecisions(vm).single().status)
    }
}
