package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotChecklistItem
import com.agentflow.mobile.core.model.BotChecklistSnapshot
import com.agentflow.mobile.core.model.BotDashboardConfirmReceipt
import com.agentflow.mobile.core.model.BotDashboardConfirmed
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardDecisionList
import com.agentflow.mobile.core.model.BotDashboardEvidence
import com.agentflow.mobile.core.model.BotDashboardFreshness
import com.agentflow.mobile.core.model.BotDashboardMetric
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
import kotlinx.coroutines.flow.first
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
        override suspend fun updateDecisions(
            host: HostProfile,
            botId: String,
            items: List<BotDashboardDecisionDraft>,
            expectedVersion: String?,
        ): Result<BotDashboardDecisionList> = error("unused")
        override suspend fun addWatchedNumber(host: HostProfile, botId: String, metricId: String, label: String): Result<Unit> =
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

    private class NumberRepo : FakeBotParityRepo() {
        val added = mutableListOf<Triple<String, String, String>>()
        var failure: Throwable? = null
        var slowWrite: CompletableDeferred<Unit>? = null
        var slowRead: CompletableDeferred<Unit>? = null

        override suspend fun addWatchedNumber(host: HostProfile, botId: String, metricId: String, label: String): Result<Unit> {
            added += Triple(botId, metricId, label)
            slowWrite?.await()
            return failure?.let { Result.failure(it) } ?: Result.success(Unit)
        }

        override suspend fun loadDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> {
            slowRead?.let {
                slowRead = null
                it.await()
            }
            return super.loadDashboard(host, botId).map { snapshot ->
                (snapshot as BotDashboardSnapshot.Active).copy(
                    metrics = added.filter { it.first == botId }.distinctBy { it.second }.map { (_, id, label) ->
                        BotDashboardMetric(id, label, null, "unknown", false, "", null, 60L, null, BotDashboardFreshness.UNKNOWN, false)
                    },
                )
            }
        }
    }

    private fun shownNumbers(vm: BotParityViewModel) =
        (vm.state.value.dashboard as BotDashboardSnapshot.Active).metrics.map { it.label }

    @Test
    fun addingAWatchedNumberTwiceSendsOneRequest() = runTest {
        val repo = NumberRepo()
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.editNumberDraft("  이번 달 신청자 수 ")
        vm.addWatchedNumber()
        vm.addWatchedNumber()
        advanceUntilIdle()

        assertEquals(listOf("b1" to "이번 달 신청자 수"), repo.added.map { it.first to it.third })
        assertNull(vm.state.value.numberDraft)
        assertEquals(listOf("이번 달 신청자 수"), shownNumbers(vm))
        assertEquals("지켜볼 숫자를 추가했어요.", vm.messages.first())
        assertFalse(vm.state.value.mutatingDashboard)
    }

    @Test
    fun aFailedAddKeepsTheWordsAndRetriesTheSameNumber() = runTest {
        val repo = NumberRepo().apply { failure = ParityFailureException("network_error", "연결이 끊겼습니다. 다시 불러오세요.") }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()

        vm.editNumberDraft("신청자")
        vm.addWatchedNumber()
        advanceUntilIdle()
        assertEquals("신청자", vm.state.value.numberDraft)
        assertEquals("연결이 끊겼습니다. 다시 불러오세요.", vm.state.value.numberError)

        repo.failure = null
        vm.addWatchedNumber()
        advanceUntilIdle()
        assertEquals(2, repo.added.size)
        assertEquals(repo.added[0].second, repo.added[1].second)
        assertNull(vm.state.value.numberDraft)

        vm.editNumberDraft("신청자")
        vm.addWatchedNumber()
        advanceUntilIdle()
        assertTrue(repo.added[2].second != repo.added[1].second)
    }

    @Test
    fun aLateAddAnswerDoesNotChangeAnotherBotsScreen() = runTest {
        val repo = NumberRepo().apply { slowWrite = CompletableDeferred() }
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        vm.editNumberDraft("신청자")
        vm.addWatchedNumber()
        advanceUntilIdle()

        val read = CompletableDeferred<Unit>()
        repo.slowRead = read
        vm.bind(hostA, "b2")
        advanceUntilIdle()
        vm.editNumberDraft("문의")
        requireNotNull(repo.slowWrite).complete(Unit)
        advanceUntilIdle()
        read.complete(Unit)
        advanceUntilIdle()

        assertEquals("b2", (vm.state.value.dashboard as BotDashboardSnapshot.Active).botId)
        assertEquals("문의", vm.state.value.numberDraft)
        assertNull(vm.state.value.numberError)
        assertTrue(shownNumbers(vm).isEmpty())
        assertFalse(vm.state.value.mutatingDashboard)
    }

    @Test
    fun anEmptyOrReadOnlyNumberSendsNothing() = runTest {
        val repo = NumberRepo()
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        vm.editNumberDraft("   ")
        vm.addWatchedNumber()
        advanceUntilIdle()
        assertEquals("지켜볼 숫자를 써 주세요.", vm.state.value.numberError)

        vm.bind(hostA.copy(scope = MobileScope.MOBILE_READONLY.wire), "b1")
        advanceUntilIdle()
        vm.editNumberDraft("신청자")
        vm.addWatchedNumber()
        advanceUntilIdle()
        assertTrue(repo.added.isEmpty())
    }

    private fun decision(id: String, status: String = "open", links: List<BotDashboardEvidence> = emptyList()) =
        BotDashboardDecisionItem(id, "title-$id", "reason-$id", status, links, 1L)

    private class DecisionRepo(var stored: List<BotDashboardDecisionItem>) : FakeBotParityRepo() {
        var loadFailure: Throwable? = null
        var writeFailure: Throwable? = null
        var slowRead: CompletableDeferred<Unit>? = null
        val writes = mutableListOf<List<BotDashboardDecisionDraft>>()
        val versions = mutableListOf<String?>()
        var version: String? = null
        var savedElsewhere: (() -> Unit)? = null

        override suspend fun loadDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> {
            loadFailure?.let { return Result.failure(it) }
            val read = stored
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
            expectedVersion: String?,
        ): Result<BotDashboardDecisionList> {
            writes += items
            versions += expectedVersion
            savedElsewhere?.let {
                savedElsewhere = null
                it()
                return Result.failure(ParityFailureException("dashboard_decisions_conflict", "changed", httpStatus = 409, isConflict = true))
            }
            writeFailure?.let { return Result.failure(it) }
            stored = items.map {
                BotDashboardDecisionItem(requireNotNull(it.itemId), it.title, it.reason, it.status, it.evidenceLinks, 2L)
            }
            return Result.success(BotDashboardDecisionList(stored, "after-save"))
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

        vm.confirmDecision("a")
        advanceUntilIdle()

        val sent = repo.writes.single()
        assertEquals(listOf("a" to "resolved", "b" to "open", "c" to "dismissed"), sent.map { it.itemId to it.status })
        assertEquals(listOf(link), sent.first().evidenceLinks)
        assertEquals("reason-b", sent[1].reason)
        assertEquals(listOf("resolved", "open", "dismissed"), shownDecisions(vm).map { it.status })
        assertFalse(vm.state.value.mutatingDashboard)
    }

    @Test
    fun aLateConfirmAnswerDoesNotDropTheNextBotsDashboard() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        val confirmRead = CompletableDeferred<Unit>()
        repo.slowRead = confirmRead
        vm.confirmDecision("a")
        advanceUntilIdle()

        val nextRead = CompletableDeferred<Unit>()
        repo.slowRead = nextRead
        vm.bind(hostA, "b2")
        advanceUntilIdle()
        confirmRead.complete(Unit)
        advanceUntilIdle()
        nextRead.complete(Unit)
        advanceUntilIdle()

        assertEquals("b2", (vm.state.value.dashboard as? BotDashboardSnapshot.Active)?.botId)
        assertTrue(repo.writes.isEmpty())
    }

    @Test
    fun aDecisionRemovedMeanwhileIsNotCreatedAgain() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        repo.stored = listOf(decision("b"))

        vm.confirmDecision("a")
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

            vm.confirmDecision("a")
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

        vm.confirmDecision("a")
        advanceUntilIdle()
        assertTrue(repo.writes.isEmpty())
        assertEquals("환불", shownDecisions(vm).single().title)
        assertEquals("그 사이 내용이 바뀐 항목이에요. 새 내용을 보고 다시 눌러 주세요.", vm.state.value.dashboardError)

        vm.confirmDecision("a")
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

        vm.confirmDecision("a")
        advanceUntilIdle()

        assertTrue(repo.writes.isEmpty())
        assertEquals("그 사이 내용이 바뀐 항목이에요. 새 내용을 보고 다시 눌러 주세요.", vm.state.value.dashboardError)
    }

    @Test
    fun twoItemsWithTheSameNumberAreNotChangedTogether() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        repo.stored = listOf(decision("a"), decision("a").copy(title = "못 본 항목"))

        vm.confirmDecision("a")
        advanceUntilIdle()

        assertTrue(repo.writes.isEmpty())
        assertEquals(
            "번호가 같은 항목이 둘 이상 있어 바꾸지 않았어요. 컴퓨터에서 확인해 주세요.",
            vm.state.value.dashboardError,
        )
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

            vm.confirmDecision("a")
            advanceUntilIdle()
            slow.complete(Unit)
            advanceUntilIdle()

            assertEquals(if (failure == null) "resolved" else "open", shownDecisions(vm).single().status)
            assertEquals(failure, vm.state.value.dashboardError)
            assertFalse(vm.state.value.loading)
        }
    }

    @Test
    fun aListChangedBetweenReadingAndSavingIsShownAgainAndNotSentTwice() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        repo.version = "v1"
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        repo.savedElsewhere = {
            repo.stored = listOf(decision("a"), decision("b"))
            repo.version = "v2"
        }

        vm.confirmDecision("a")
        advanceUntilIdle()

        assertEquals(1, repo.writes.size)
        assertEquals(listOf("a" to "open", "b" to "open"), shownDecisions(vm).map { it.itemId to it.status })
        assertEquals("그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 보고 다시 눌러 주세요.", vm.state.value.dashboardError)
        assertFalse(vm.state.value.mutatingDashboard)

        vm.confirmDecision("a")
        advanceUntilIdle()

        assertEquals(listOf<String?>("v1", "v2"), repo.versions)
        assertEquals(listOf("resolved", "open"), shownDecisions(vm).map { it.status })
        assertEquals("after-save", (vm.state.value.dashboard as BotDashboardSnapshot.Active).decisionsVersion)
    }

    @Test
    fun aConflictWhoseNewListCannotBeReadKeepsTheShownList() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        repo.savedElsewhere = { repo.loadFailure = IllegalArgumentException("offline") }

        vm.confirmDecision("a")
        advanceUntilIdle()

        assertEquals(
            "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 불러오지 못했으니 새로 고친 뒤 다시 눌러 주세요.",
            vm.state.value.dashboardError,
        )
        assertEquals("open", shownDecisions(vm).single().status)
        assertFalse(vm.state.value.mutatingDashboard)
    }

    @Test
    fun nothingIsWrittenWhenTheLatestListCannotBeRead() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA, "b1")
        advanceUntilIdle()
        repo.loadFailure = IllegalArgumentException("offline")

        vm.confirmDecision("a")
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

        vm.confirmDecision("a")
        advanceUntilIdle()

        assertEquals(1, repo.writes.size)
        assertEquals("open", shownDecisions(vm).single().status)
        assertEquals("owner only", vm.state.value.dashboardError)
        assertFalse(vm.state.value.dashboardRevoked)
    }

    @Test
    fun readOnlyConnectionDoesNotConfirm() = runTest {
        val repo = DecisionRepo(listOf(decision("a")))
        val vm = BotParityViewModel(repo)
        vm.bind(hostA.copy(scope = MobileScope.MOBILE_READONLY.wire), "b1")
        advanceUntilIdle()

        vm.confirmDecision("a")
        advanceUntilIdle()

        assertTrue(repo.writes.isEmpty())
    }
}
