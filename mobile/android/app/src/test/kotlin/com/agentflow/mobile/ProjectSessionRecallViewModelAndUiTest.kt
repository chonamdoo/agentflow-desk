package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ApproveRecallMemoryInput
import com.agentflow.mobile.core.model.ApproveRecallMemoryResult
import com.agentflow.mobile.core.model.AttachedQuoteDraft
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConversationRecallApiException
import com.agentflow.mobile.core.model.ConversationRecallBlockReason
import com.agentflow.mobile.core.model.ConversationRecallCapabilities
import com.agentflow.mobile.core.model.ConversationRecallCapabilityStatus
import com.agentflow.mobile.core.model.ConversationRecallContract
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OwnerItemSource
import com.agentflow.mobile.core.model.OwnerTranscriptSearchHit
import com.agentflow.mobile.core.model.OwnerTranscriptSearchResponse
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QuoteRef
import com.agentflow.mobile.core.model.RecallAuditEntry
import com.agentflow.mobile.core.model.RecallAuditListResponse
import com.agentflow.mobile.core.model.RecallMemory
import com.agentflow.mobile.core.model.RecallMemoryListResponse
import com.agentflow.mobile.core.model.RecallMemoryStatus
import com.agentflow.mobile.core.model.RecallNextSessionPlan
import com.agentflow.mobile.core.model.RecallSkippedMemory
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.RevokeRecallMemoryResult
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.recall.ConversationRecallRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.ApprovedMemoriesScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SettingsArea
import com.agentflow.mobile.ui.screens.SettingsIndex
import com.agentflow.mobile.ui.screens.SettingsPage
import com.agentflow.mobile.viewmodel.ApprovedMemoriesActions
import com.agentflow.mobile.viewmodel.ApprovedMemoriesUiState
import com.agentflow.mobile.viewmodel.ApprovedMemoriesViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionRecallActions
import com.agentflow.mobile.viewmodel.ProjectSessionRecallUiState
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class ProjectSessionRecallViewModelAndUiTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val testDispatcher = StandardTestDispatcher()
    private val shaA = "a".repeat(64)
    private val shaB = "b".repeat(64)

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun testHost(
        id: String = "host-1",
        baseUrl: String = "http://127.0.0.1:19390",
        scope: String = MobileScope.MOBILE_STANDARD.wire,
        pairedAtEpochMs: Long = 500L,
    ) = HostProfile(
        id = id,
        displayName = "Desk $id",
        baseUrl = baseUrl,
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        environmentId = "env-$id",
        scope = scope,
        isActive = true,
        pairedAtEpochMs = pairedAtEpochMs,
    )

    private class FakeHostRepo(initial: HostProfile?) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOfNotNull(initial))
        override val activeProfile = MutableStateFlow(initial)
        override val vpnState = MutableStateFlow(VpnTransportState(vpnInterfaceActive = true, hasValidatedInternet = true))
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
            activeProfile.value = profile
            profiles.value = listOf(profile)
        }
        override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> =
            Result.failure(UnsupportedOperationException())
        override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult =
            throw UnsupportedOperationException()
        override suspend fun activeBearerToken(): String? = "cds_token"
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String): HostPreview = throw UnsupportedOperationException()
    }

    private data class RecordedSend(
        val sessionId: String,
        val text: String,
        val quoteRefs: List<QuoteRef>,
        val excludeMemoryIds: List<String>,
        val clientMessageId: String?,
    )

    private class FakeSessionRepo(
        private val projectId: String = "proj-1",
        private val initialMessages: List<ProjectSessionMessage> = emptyList(),
        var sendHandler: suspend (RecordedSend) -> Result<String> = { Result.success("running") },
    ) : TestProjectSessionRepository {
        val sentCalls = mutableListOf<RecordedSend>()

        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
            ProjectSessionDetail(
                session = ProjectSessionSummary(
                    sessionId = sessionId,
                    projectId = projectId,
                    title = "테스트 대화",
                    status = "idle",
                ),
                messages = persistentListOf(*initialMessages.toTypedArray()),
            ),
        )

        override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> {
            val call = RecordedSend(sessionId, text, emptyList(), emptyList(), null)
            sentCalls.add(call)
            return sendHandler(call)
        }

        override suspend fun sendMessage(
            sessionId: String,
            text: String,
            selection: ChatModelOption?,
            attachments: List<ChatAttachmentDraft>,
            quoteRefs: List<QuoteRef>,
            excludeMemoryIds: List<String>,
            clientMessageId: String?,
        ): Result<String> {
            val call = RecordedSend(sessionId, text, quoteRefs, excludeMemoryIds, clientMessageId)
            sentCalls.add(call)
            return sendHandler(call)
        }
    }

    private class FakeRecallRepo(
        var capabilities: ConversationRecallCapabilities = ConversationRecallCapabilities.ALL_AVAILABLE,
        var searchHits: List<OwnerTranscriptSearchHit> = emptyList(),
        var sources: MutableMap<String, OwnerItemSource> = mutableMapOf(),
        var memories: MutableList<RecallMemory> = mutableListOf(),
        var plannedMemoryIds: MutableList<String> = mutableListOf(),
        var auditEntries: MutableList<RecallAuditEntry> = mutableListOf(),
        var fetchSourceGate: CompletableDeferred<Unit>? = null,
    ) : ConversationRecallRepository {
        var fetchSourceCalls = 0
        var approveCalls = mutableListOf<ApproveRecallMemoryInput>()
        var revokeCalls = mutableListOf<String>()
        var loadCapabilitiesGate: CompletableDeferred<Unit>? = null

        override suspend fun loadCapabilities(): Result<ConversationRecallCapabilities> {
            loadCapabilitiesGate?.await()
            return Result.success(capabilities)
        }

        override suspend fun searchOwnerTranscripts(
            query: String,
            projectId: String?,
            sessionId: String?,
            role: String?,
            includeArchived: Boolean,
            limit: Int,
            cursor: String?,
        ): Result<OwnerTranscriptSearchResponse> = Result.success(
            OwnerTranscriptSearchResponse(query = query, hits = searchHits, nextCursor = null),
        )

        override suspend fun fetchItemSource(sessionId: String, itemId: String): Result<OwnerItemSource> {
            fetchSourceCalls += 1
            fetchSourceGate?.await()
            val src = sources["$sessionId::$itemId"]
                ?: return Result.failure(
                    ConversationRecallApiException(404, "source_item_not_found", "not found"),
                )
            return Result.success(src)
        }

        override suspend fun listMemories(
            projectId: String?,
            excludeMemoryIds: List<String>,
        ): Result<RecallMemoryListResponse> = Result.success(
            RecallMemoryListResponse(
                items = memories.toList(),
                nextSession = if (projectId != null) {
                    RecallNextSessionPlan(
                        memoryIds = plannedMemoryIds.toList(),
                        skipped = emptyList(),
                        totalBytes = plannedMemoryIds.size * 128,
                    )
                } else {
                    null
                },
            ),
        )

        override suspend fun getMemory(memoryId: String): Result<RecallMemory> {
            val mem = memories.firstOrNull { it.memoryId == memoryId }
                ?: return Result.failure(ConversationRecallApiException(404, "recall_memory_not_found", "not found"))
            return Result.success(mem)
        }

        override suspend fun approveMemory(input: ApproveRecallMemoryInput): Result<ApproveRecallMemoryResult> {
            approveCalls.add(input)
            val mem = RecallMemory(
                memoryId = "mem-new",
                approvedBy = "mobile:standard",
                sourceSessionId = input.sessionId,
                sourceItemId = input.itemId,
                contentRevision = input.contentRevision,
                contentSha256 = input.contentSha256,
                projectId = "proj-1",
                targetKind = input.targetKind,
                visibilityScope = ConversationRecallContract.VISIBILITY_PRIVATE_SESSION,
                pinned = input.pinned,
                approvedAt = "2026-12-16T03:00:00Z",
                status = RecallMemoryStatus.ACTIVE,
                supersedesId = input.supersedesId,
                statusReason = null,
                updatedAt = "2026-12-16T03:00:00Z",
            )
            memories.add(mem)
            plannedMemoryIds.add(mem.memoryId)
            return Result.success(ApproveRecallMemoryResult(memory = mem, duplicate = false, supersededId = null))
        }

        override suspend fun revokeMemory(memoryId: String): Result<RevokeRecallMemoryResult> {
            revokeCalls.add(memoryId)
            val idx = memories.indexOfFirst { it.memoryId == memoryId }
            if (idx < 0) {
                return Result.failure(ConversationRecallApiException(404, "recall_memory_not_found", "missing"))
            }
            val updated = memories[idx].copy(
                status = RecallMemoryStatus.REVOKED,
                statusReason = "approval_revoked",
            )
            memories[idx] = updated
            plannedMemoryIds.remove(memoryId)
            return Result.success(RevokeRecallMemoryResult(memory = updated, alreadyRevoked = false))
        }

        override suspend fun listAudit(limit: Int): Result<RecallAuditListResponse> =
            Result.success(RecallAuditListResponse(auditEntries.toList()))
    }

    private fun sampleSource(
        sessionId: String = "sess-old",
        itemId: String = "item-1",
        projectId: String = "proj-1",
        visibilityScope: String = ConversationRecallContract.VISIBILITY_PRIVATE_SESSION,
        revision: Long = 1L,
        sha: String = shaA,
        text: String = "항상 단위 테스트를 먼저 실행해 줘",
    ) = OwnerItemSource(
        sessionId = sessionId,
        threadId = "thr-1",
        itemId = itemId,
        kind = "user_message",
        speakerOrigin = "owner",
        projectId = projectId,
        visibilityScope = visibilityScope,
        contentRevision = revision,
        contentSha256 = sha,
        text = text,
        createdAt = "2026-12-16T01:00:00Z",
        updatedAt = "2026-12-16T01:00:00Z",
    )

    private fun sampleMemory(
        memoryId: String = "mem-1",
        status: RecallMemoryStatus = RecallMemoryStatus.ACTIVE,
    ) = RecallMemory(
        memoryId = memoryId,
        approvedBy = "mobile:standard",
        sourceSessionId = "sess-old",
        sourceItemId = "item-1",
        contentRevision = 1L,
        contentSha256 = shaA,
        projectId = "proj-1",
        targetKind = ConversationRecallContract.TARGET_KIND_NEW_SESSION,
        visibilityScope = ConversationRecallContract.VISIBILITY_PRIVATE_SESSION,
        pinned = true,
        approvedAt = "2026-12-16T01:05:00Z",
        status = status,
        supersedesId = null,
        statusReason = if (status == RecallMemoryStatus.REVOKED) "approval_revoked" else null,
        updatedAt = "2026-12-16T01:05:00Z",
    )

    @Test
    fun oneShotQuoteVerifiesLiveSourceBeforeSendAndClearsAfterSend() = runTest(testDispatcher) {
        val hostRepo = FakeHostRepo(testHost())
        val sessionRepo = FakeSessionRepo()
        val src = sampleSource()
        val recallRepo = FakeRecallRepo(
            searchHits = listOf(
                OwnerTranscriptSearchHit(
                    sessionId = src.sessionId,
                    threadId = src.threadId,
                    itemId = src.itemId,
                    anchorItemId = src.itemId,
                    kind = src.kind,
                    speakerOrigin = src.speakerOrigin,
                    projectId = src.projectId,
                    visibilityScope = src.visibilityScope,
                    snippet = src.text,
                    createdAt = src.createdAt,
                ),
            ),
            sources = mutableMapOf(src.id to src),
        )
        val vm = ProjectSessionViewModel(
            repository = sessionRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            recallRepository = recallRepo,
        )
        vm.openSession("sess-new", projectName = "AgentFlow")
        runCurrent()

        vm.openRecallSearchSheet()
        runCurrent()
        vm.editRecallSearchQuery("단위 테스트")
        vm.submitRecallSearch()
        runCurrent()
        assertEquals(1, vm.state.value.recall.searchHits.size)

        vm.inspectRecallSearchHit(vm.state.value.recall.searchHits.first())
        runCurrent()
        assertEquals(src.text, vm.state.value.recall.inspectedSource?.text)

        vm.attachQuoteFromSource(src)
        assertEquals(1, vm.state.value.recall.attachedQuotes.size)
        assertFalse(vm.state.value.recall.isSearchSheetOpen)

        val callsBeforeSend = recallRepo.fetchSourceCalls
        vm.editInput("이번 요청에만 적용해")
        vm.sendMessage()
        runCurrent()

        assertEquals(callsBeforeSend + 1, recallRepo.fetchSourceCalls)
        assertEquals(1, sessionRepo.sentCalls.size)
        assertEquals(listOf(src.quoteRef), sessionRepo.sentCalls.single().quoteRefs)
        assertTrue(sessionRepo.sentCalls.single().clientMessageId?.isNotBlank() == true)
        assertTrue(vm.state.value.recall.attachedQuotes.isEmpty())
        assertTrue("One-shot quote must never promote to persistent memory", recallRepo.approveCalls.isEmpty())

        vm.closeSession("sess-new")
        runCurrent()
    }

    @Test
    fun persistentMemoryApprovalRequiresExplicitConfirmAndDoesNotAttachQuote() = runTest(testDispatcher) {
        val hostRepo = FakeHostRepo(testHost())
        val sessionRepo = FakeSessionRepo()
        val src = sampleSource()
        val recallRepo = FakeRecallRepo(
            searchHits = listOf(
                OwnerTranscriptSearchHit(
                    sessionId = src.sessionId,
                    threadId = src.threadId,
                    itemId = src.itemId,
                    anchorItemId = src.itemId,
                    kind = src.kind,
                    speakerOrigin = src.speakerOrigin,
                    projectId = src.projectId,
                    visibilityScope = src.visibilityScope,
                    snippet = src.text,
                    createdAt = src.createdAt,
                ),
            ),
            sources = mutableMapOf(src.id to src),
        )
        val vm = ProjectSessionViewModel(
            repository = sessionRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            recallRepository = recallRepo,
        )
        vm.openSession("sess-empty", projectName = "AgentFlow")
        runCurrent()

        vm.openRecallSearchSheet()
        runCurrent()
        vm.editRecallSearchQuery("단위 테스트")
        vm.submitRecallSearch()
        runCurrent()
        vm.inspectRecallSearchHit(vm.state.value.recall.searchHits.single())
        runCurrent()

        vm.openRecallApproveDialog()
        assertTrue(vm.state.value.recall.isApproveDialogOpen)
        assertTrue("Opening approve dialog must not call approveMemory", recallRepo.approveCalls.isEmpty())

        vm.dismissRecallApproveDialog()
        assertFalse(vm.state.value.recall.isApproveDialogOpen)
        assertTrue("Cancelling approve dialog must not call approveMemory", recallRepo.approveCalls.isEmpty())

        vm.openRecallApproveDialog()
        vm.toggleRecallApprovePinned(true)
        vm.confirmApproveMemory()
        runCurrent()

        assertEquals(1, recallRepo.approveCalls.size)
        assertTrue(recallRepo.approveCalls.single().pinned)
        assertEquals(src.itemId, recallRepo.approveCalls.single().itemId)
        assertTrue("Approving memory must not attach one-shot quote", vm.state.value.recall.attachedQuotes.isEmpty())
        assertTrue(vm.state.value.recall.nextSessionMemories.any { it.memoryId == "mem-new" })
        assertFalse(vm.state.value.recall.isApproveDialogOpen)

        vm.closeSession("sess-empty")
        runCurrent()
    }

    @Test
    fun recallArgumentsRouteToSevenArgSendWithoutCallingLegacyThreeArgAndPropagateFailure() = runTest(testDispatcher) {
        val hostRepo = FakeHostRepo(testHost())
        var legacySendCalls = 0
        val recordedCalls = mutableListOf<RecordedSend>()
        var failNext = false
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(
                        sessionId = sessionId,
                        projectId = "proj-1",
                        title = "테스트 대화",
                        status = "idle",
                    ),
                    messages = persistentListOf(),
                ),
            )
            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> {
                legacySendCalls += 1
                return Result.success("ok")
            }
            override suspend fun sendMessage(
                sessionId: String,
                text: String,
                selection: ChatModelOption?,
                attachments: List<ChatAttachmentDraft>,
                quoteRefs: List<QuoteRef>,
                excludeMemoryIds: List<String>,
                clientMessageId: String?,
            ): Result<String> {
                recordedCalls.add(RecordedSend(sessionId, text, quoteRefs, excludeMemoryIds, clientMessageId))
                return if (failNext) {
                    Result.failure(IllegalStateException("recall send failed"))
                } else {
                    Result.success("running")
                }
            }
        }
        val src = sampleSource()
        val mem = sampleMemory("mem-1")
        val recallRepo = FakeRecallRepo(
            sources = mutableMapOf(src.id to src),
            memories = mutableListOf(mem),
            plannedMemoryIds = mutableListOf(mem.memoryId),
        )
        val vm = ProjectSessionViewModel(
            repository = repo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            recallRepository = recallRepo,
        )
        vm.openSession("sess-1")
        runCurrent()

        vm.attachQuoteFromSource(src)
        vm.editInput("quoted message")
        vm.sendMessage()
        runCurrent()

        assertEquals(1, recordedCalls.size)
        assertEquals(listOf(src.quoteRef), recordedCalls[0].quoteRefs)
        assertTrue(recordedCalls[0].excludeMemoryIds.isEmpty())
        assertTrue(!recordedCalls[0].clientMessageId.isNullOrBlank())
        assertEquals(0, legacySendCalls)

        vm.toggleExcludeMemoryForSend("mem-1")
        vm.editInput("excluded message")
        vm.sendMessage()
        runCurrent()

        assertEquals(2, recordedCalls.size)
        assertEquals(listOf("mem-1"), recordedCalls[1].excludeMemoryIds)
        assertTrue(!recordedCalls[1].clientMessageId.isNullOrBlank())
        assertEquals(0, legacySendCalls)

        failNext = true
        vm.toggleExcludeMemoryForSend("mem-1")
        vm.editInput("failing message")
        vm.sendMessage()
        runCurrent()

        assertEquals(3, recordedCalls.size)
        assertEquals("recall send failed", vm.state.value.errorMessage)
        assertEquals(0, legacySendCalls)

        vm.closeSession("sess-1")
        runCurrent()
    }

    @Test
    fun closeSessionClearsInFlightRecallFlagsSoReopenIsNotStuck() = runTest(testDispatcher) {
        val hostRepo = FakeHostRepo(testHost())
        val sessionRepo = FakeSessionRepo()
        val src = sampleSource()
        val gate = CompletableDeferred<Unit>()
        val recallRepo = FakeRecallRepo(
            sources = mutableMapOf(src.id to src),
            fetchSourceGate = gate,
        )
        val vm = ProjectSessionViewModel(
            repository = sessionRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            recallRepository = recallRepo,
        )
        vm.openSession("sess-1", projectName = "AgentFlow")
        runCurrent()

        vm.attachQuoteFromSource(src)
        vm.editInput("검증 중 닫기")
        vm.sendMessage()
        runCurrent()
        assertTrue(vm.state.value.recall.isVerifyingForSend)

        vm.closeSession("sess-1")
        assertFalse(vm.state.value.recall.isVerifyingForSend)
        assertNull(vm.state.value.recall.revokingMemoryId)

        recallRepo.fetchSourceGate = null
        vm.openSession("sess-1", projectName = "AgentFlow")
        runCurrent()
        vm.sendMessage()
        runCurrent()
        assertEquals(1, sessionRepo.sentCalls.size)

        vm.closeSession("sess-1")
        runCurrent()
    }

    @Test
    fun preSendRevisionMismatchBlocksSendAndPreservesDraft() = runTest(testDispatcher) {
        val hostRepo = FakeHostRepo(testHost())
        val sessionRepo = FakeSessionRepo()
        val src = sampleSource()
        val recallRepo = FakeRecallRepo(sources = mutableMapOf(src.id to src))
        val vm = ProjectSessionViewModel(
            repository = sessionRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            recallRepository = recallRepo,
        )
        vm.openSession("sess-new", projectName = "AgentFlow")
        runCurrent()

        vm.attachQuoteFromSource(src)
        recallRepo.sources[src.id] = src.copy(contentRevision = 2L, contentSha256 = shaB, text = "수정됨")

        vm.editInput("진행해")
        vm.sendMessage()
        runCurrent()

        assertTrue(sessionRepo.sentCalls.isEmpty())
        assertEquals(ConversationRecallBlockReason.RevisionChanged, vm.state.value.recall.sendBlockReason)
        assertEquals("진행해", vm.state.value.inputText)

        vm.closeSession("sess-new")
        runCurrent()
    }

    @Test
    fun midVerificationRemovedQuoteIsNeverSentDueToConsentIntersection() = runTest(testDispatcher) {
        val hostRepo = FakeHostRepo(testHost())
        val sessionRepo = FakeSessionRepo()
        val srcA = sampleSource(sessionId = "sess-a", itemId = "item-a", sha = shaA)
        val srcB = sampleSource(sessionId = "sess-b", itemId = "item-b", sha = shaB)
        val gate = CompletableDeferred<Unit>()
        val recallRepo = FakeRecallRepo(
            sources = mutableMapOf(srcA.id to srcA, srcB.id to srcB),
            fetchSourceGate = gate,
        )
        val vm = ProjectSessionViewModel(
            repository = sessionRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            recallRepository = recallRepo,
        )
        vm.openSession("sess-new", projectName = "AgentFlow")
        runCurrent()

        vm.attachQuoteFromSource(srcA)
        vm.attachQuoteFromSource(srcB)
        vm.editInput("검증 중 제거 테스트")
        vm.sendMessage()
        runCurrent()

        assertTrue(vm.state.value.recall.isVerifyingForSend)
        vm.removeAttachedQuote(srcA.sessionId, srcA.itemId)
        assertEquals(listOf(srcB.id), vm.state.value.recall.attachedQuotes.map { it.id })

        gate.complete(Unit)
        runCurrent()

        assertEquals(1, sessionRepo.sentCalls.size)
        assertEquals(listOf(srcB.quoteRef), sessionRepo.sentCalls.single().quoteRefs)

        vm.closeSession("sess-new")
        runCurrent()
    }

    @Test
    fun emptySessionLoadsPlannedMemoriesSupportsExcludeConfirmRevokeAndNonTautologicalHostReset() = runTest(testDispatcher) {
        val hostA = testHost(id = "host-1")
        val hostB = testHost(id = "host-2", baseUrl = "http://127.0.0.1:19391")
        val hostRepo = FakeHostRepo(hostA)
        val sessionRepo = FakeSessionRepo()
        val mem1 = sampleMemory("mem-1")
        val mem2 = sampleMemory("mem-2")
        val src = sampleSource()
        val recallRepo = FakeRecallRepo(
            sources = mutableMapOf(src.id to src),
            memories = mutableListOf(mem1, mem2),
            plannedMemoryIds = mutableListOf(mem1.memoryId, mem2.memoryId),
        )
        val vm = ProjectSessionViewModel(
            repository = sessionRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            recallRepository = recallRepo,
        )
        vm.openSession("sess-empty", projectName = "AgentFlow")
        runCurrent()

        assertEquals(listOf("mem-1", "mem-2"), vm.state.value.recall.nextSessionPlan?.memoryIds)
        assertEquals(2, vm.state.value.recall.nextSessionMemories.size)

        vm.requestRevokeNextSessionMemory(mem2)
        assertEquals(mem2, vm.state.value.recall.pendingRevokeMemory)
        assertTrue("Requesting revoke on session card must wait for confirmation", recallRepo.revokeCalls.isEmpty())
        vm.dismissRevokeNextSessionMemoryDialog()
        assertNull(vm.state.value.recall.pendingRevokeMemory)
        assertTrue(recallRepo.revokeCalls.isEmpty())

        vm.requestRevokeNextSessionMemory(mem2)
        vm.confirmRevokeNextSessionMemory()
        runCurrent()
        assertEquals(listOf("mem-2"), recallRepo.revokeCalls)
        assertNull(vm.state.value.recall.pendingRevokeMemory)

        vm.toggleExcludeMemoryForSend("mem-1")
        assertEquals(setOf("mem-1"), vm.state.value.recall.excludedMemoryIds)
        vm.editInput("이번 요청에서는 mem-1 제외")
        vm.sendMessage()
        runCurrent()

        assertEquals(1, sessionRepo.sentCalls.size)
        assertEquals(listOf("mem-1"), sessionRepo.sentCalls.single().excludeMemoryIds)
        assertTrue(vm.state.value.recall.excludedMemoryIds.isEmpty())

        vm.attachQuoteFromSource(src)
        assertTrue(vm.state.value.recall.attachedQuotes.isNotEmpty())
        assertTrue(vm.state.value.recall.nextSessionMemories.isNotEmpty())

        hostRepo.activeProfile.value = hostB
        vm.editInput("다른 호스트로 전환 뒤 전송 시도")
        vm.sendMessage()
        runCurrent()
        assertEquals(1, sessionRepo.sentCalls.size)
        assertEquals(ConversationRecallBlockReason.HostContextChanged, vm.state.value.recall.sendBlockReason)
        assertTrue(vm.state.value.recall.attachedQuotes.isEmpty())

        hostRepo.activeProfile.value = hostA
        vm.openSession("sess-empty-2", projectName = "AgentFlow")
        runCurrent()
        vm.attachQuoteFromSource(src)
        assertTrue(vm.state.value.recall.attachedQuotes.isNotEmpty())
        assertTrue(vm.state.value.recall.nextSessionMemories.isNotEmpty())

        vm.resetConnection()
        assertTrue(vm.state.value.recall.attachedQuotes.isEmpty())
        assertTrue(vm.state.value.recall.nextSessionMemories.isEmpty())
    }

    @Test
    fun scopedSendFailurePreservesMaterialRefusalErrorsOutsideRecallBlockReason() = runTest(testDispatcher) {
        val hostRepo = FakeHostRepo(testHost())
        val sessionRepo = FakeSessionRepo(
            sendHandler = { Result.failure(IllegalStateException("최근 자료 접근이 거부되었습니다")) },
        )
        val src = sampleSource()
        val recallRepo = FakeRecallRepo(sources = mutableMapOf(src.id to src))
        val vm = ProjectSessionViewModel(
            repository = sessionRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            recallRepository = recallRepo,
        )
        vm.openSession("sess-new", projectName = "AgentFlow")
        runCurrent()

        vm.attachQuoteFromSource(src)
        vm.editInput("자료 포함 요청")
        vm.sendMessage()
        runCurrent()

        assertNull(vm.state.value.recall.sendBlockReason)
        assertEquals("최근 자료 접근이 거부되었습니다", vm.state.value.errorMessage)

        vm.closeSession("sess-new")
        runCurrent()
    }

    @Test
    fun approvedMemoriesViewModelListsInspectsRevokesAndIsolatesHostSwitch() = runTest(testDispatcher) {
        val hostA = testHost(id = "host-a")
        val hostB = testHost(id = "host-b", baseUrl = "http://127.0.0.1:19391")
        val hostRepo = FakeHostRepo(hostA)
        val mem = sampleMemory("mem-1")
        val src = sampleSource()
        val recallRepo = FakeRecallRepo(
            sources = mutableMapOf(src.id to src),
            memories = mutableListOf(mem),
            plannedMemoryIds = mutableListOf(mem.memoryId),
            auditEntries = mutableListOf(
                RecallAuditEntry(
                    auditId = "aud-1",
                    actor = "mobile:standard",
                    action = "memory_approve",
                    sourceSessionId = src.sessionId,
                    sourceItemId = src.itemId,
                    memoryId = mem.memoryId,
                    targetSessionId = null,
                    clientMessageId = null,
                    at = "2026-12-16T01:05:00Z",
                    decision = "allow",
                    reasonCode = null,
                ),
            ),
        )
        val vm = ApprovedMemoriesViewModel(recallRepo, hostRepo, SessionExpiry())
        vm.syncHost(hostA, defaultProjectId = "proj-1")
        runCurrent()

        assertEquals(1, vm.state.value.memories.size)
        assertEquals(1, vm.state.value.auditEntries.size)

        vm.inspectSource(mem)
        runCurrent()
        assertEquals(src.text, vm.state.value.verifiedSourceByMemoryId[mem.memoryId]?.text)

        vm.requestRevoke(mem)
        assertEquals(mem, vm.state.value.pendingRevokeMemory)
        assertTrue("requestRevoke must not execute before confirmation", recallRepo.revokeCalls.isEmpty())
        vm.dismissRevokeDialog()
        assertNull(vm.state.value.pendingRevokeMemory)
        assertTrue("dismissRevokeDialog must not execute revoke", recallRepo.revokeCalls.isEmpty())

        vm.requestRevoke(mem)
        assertEquals(mem, vm.state.value.pendingRevokeMemory)
        vm.confirmRevoke()
        runCurrent()
        assertEquals(listOf("mem-1"), recallRepo.revokeCalls)
        assertEquals(RecallMemoryStatus.REVOKED, vm.state.value.memories.single().status)

        val capGate = CompletableDeferred<Unit>()
        recallRepo.loadCapabilitiesGate = capGate
        hostRepo.activeProfile.value = hostB
        vm.syncHost(hostB, defaultProjectId = "proj-2")
        assertTrue("Host switch must immediately clear prior host memories before reload completes", vm.state.value.memories.isEmpty())
        assertTrue("Host switch must immediately clear prior verified sources", vm.state.value.verifiedSourceByMemoryId.isEmpty())
        assertTrue("Host switch must immediately clear prior audit entries", vm.state.value.auditEntries.isEmpty())
        capGate.complete(Unit)
        runCurrent()
    }

    @Test
    fun projectSessionScreenDisablesQuoteRemovalWhileVerifying() {
        val src = sampleSource()
        val draft = AttachedQuoteDraft.fromSource(src, hostId = "host-1")
        val verifyingState = ProjectSessionUiState(
            sessionId = "sess-1",
            projectName = "AgentFlow",
            session = ProjectSessionSummary("sess-1", "proj-1", "테스트", "idle"),
            inputText = "확인",
            recall = ProjectSessionRecallUiState(
                attachedQuotes = persistentListOf(draft),
                isVerifyingForSend = true,
            ),
        )
        composeRule.setContent {
            AgentFlowTheme {
                Box(modifier = Modifier.width(360.dp).height(760.dp)) {
                    ProjectSessionScreen(
                        state = verifyingState,
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        recallActions = ProjectSessionRecallActions(),
                    )
                }
            }
        }
        composeRule.onNodeWithTag("recall-verifying-banner").assertIsDisplayed()
        composeRule.onNodeWithTag("recall-quote-chip-${src.itemId}").assertIsDisplayed()
        composeRule.onNodeWithTag("recall-remove-quote-${src.itemId}").assertIsNotEnabled()
    }

    @Test
    fun projectSessionReadonlyDisablesRecallMutationsAndDisplaysKoreanReasons() {
        val src = sampleSource()
        val mem = sampleMemory("mem-1")
        val readonlyState = ProjectSessionUiState(
            sessionId = "sess-1",
            projectName = "AgentFlow",
            session = ProjectSessionSummary("sess-1", "proj-1", "테스트", "idle"),
            recall = ProjectSessionRecallUiState(
                capabilities = ConversationRecallCapabilities.ALL_AVAILABLE,
                isSearchSheetOpen = true,
                inspectedSource = src,
                nextSessionMemories = persistentListOf(mem),
                nextSessionPlan = RecallNextSessionPlan(listOf(mem.memoryId), emptyList(), 128),
            ),
        )
        composeRule.setContent {
            AgentFlowTheme {
                Box(modifier = Modifier.width(360.dp).height(800.dp)) {
                    ProjectSessionScreen(
                        state = readonlyState,
                        scope = MobileScope.MOBILE_READONLY.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        recallActions = ProjectSessionRecallActions(),
                    )
                }
            }
        }
        composeRule.onNodeWithTag("recall-source-verbatim-text").assertIsDisplayed()
        composeRule.onNodeWithTag("recall-action-quote-once").assertIsNotEnabled()
        composeRule.onNodeWithTag("recall-action-approve-memory").assertIsNotEnabled()
        composeRule.onNodeWithTag("recall-quote-disabled-reason").assertIsDisplayed()
        composeRule.onNodeWithTag("recall-approve-disabled-reason").assertIsDisplayed()
    }

    @Test
    fun sessionCardShowsReadonlyReasonAndRevokeConfirmationDialog() {
        val mem = sampleMemory("mem-1")
        var confirmed = false
        val stateWithDialog = ProjectSessionUiState(
            sessionId = "sess-1",
            projectName = "AgentFlow",
            session = ProjectSessionSummary("sess-1", "proj-1", "테스트", "idle"),
            recall = ProjectSessionRecallUiState(
                capabilities = ConversationRecallCapabilities.ALL_AVAILABLE,
                nextSessionMemories = persistentListOf(mem),
                nextSessionPlan = RecallNextSessionPlan(listOf(mem.memoryId), emptyList(), 128),
                pendingRevokeMemory = mem,
            ),
        )
        composeRule.setContent {
            AgentFlowTheme {
                Box(modifier = Modifier.width(360.dp).height(800.dp)) {
                    ProjectSessionScreen(
                        state = stateWithDialog,
                        scope = MobileScope.MOBILE_READONLY.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        recallActions = ProjectSessionRecallActions(onConfirmRevokeMemory = { confirmed = true }),
                    )
                }
            }
        }
        composeRule.onNodeWithTag("recall-session-revoke-dialog").assertIsDisplayed()
        composeRule.onNodeWithTag("recall-session-revoke-confirm").assertIsEnabled().performClick()
        assertTrue(confirmed)
        composeRule.onNode(hasScrollAction()).performScrollToNode(hasTestTag("recall-next-session-readonly-notice"))
        composeRule.onNodeWithTag("recall-next-session-readonly-notice").assertIsDisplayed()
        composeRule.onNodeWithTag("recall-exclude-toggle-mem-1").assertIsNotEnabled()
        composeRule.onNodeWithTag("recall-quick-revoke-mem-1").assertIsNotEnabled()
    }

    @Test
    fun approvedMemoriesScreenReadonlyShowsListWithDisabledRevokeAndKoreanReason() {
        val mem = sampleMemory("mem-1")
        composeRule.setContent {
            AgentFlowTheme {
                ApprovedMemoriesScreen(
                    state = ApprovedMemoriesUiState(
                        hostKey = "host-1",
                        selectedProjectId = "proj-1",
                        capabilities = ConversationRecallCapabilities.ALL_AVAILABLE,
                        memories = persistentListOf(mem),
                    ),
                    host = testHost(scope = MobileScope.MOBILE_READONLY.wire),
                    projects = emptyList(),
                    writable = false,
                    actions = ApprovedMemoriesActions(),
                    onBack = {},
                    onOpenPairing = {},
                )
            }
        }
        composeRule.onNodeWithTag("approved-memories-readonly-notice").assertIsDisplayed()
        composeRule.onNode(hasScrollAction()).performScrollToNode(hasTestTag("approved-memory-card-mem-1"))
        composeRule.onNodeWithTag("approved-memory-revoke-mem-1").assertIsNotEnabled()
        composeRule.onNodeWithTag("approved-memory-revoke-disabled-reason-mem-1").assertIsDisplayed()
    }

    @Test
    fun settingsIndexAndApprovedMemoriesScreenRenderContractStates() {
        var opened: SettingsPage? = null
        composeRule.setContent {
            AgentFlowTheme {
                SettingsIndex("", {}, {}, { opened = it })
            }
        }
        composeRule.onNode(hasScrollAction()).performScrollToNode(hasText("승인한 기억"))
        composeRule.onNodeWithText("승인한 기억").performClick()
        assertEquals(SettingsPage.APPROVED_MEMORY, opened)
        assertEquals(SettingsArea.WORKSPACE, SettingsPage.APPROVED_MEMORY.area)
    }

    @Test
    fun approvedMemoriesScreenRendersMemoriesAuditAndRevokeDialog() {
        val mem = sampleMemory("mem-1")
        val audit = RecallAuditEntry(
            auditId = "aud-1",
            actor = "mobile:standard",
            action = "memory_approve",
            sourceSessionId = "sess-old",
            sourceItemId = "item-1",
            memoryId = "mem-1",
            targetSessionId = null,
            clientMessageId = null,
            at = "2026-12-16T01:05:00Z",
            decision = "allow",
            reasonCode = null,
        )
        var confirmed = false
        val uiState = ApprovedMemoriesUiState(
            hostKey = "host-1",
            selectedProjectId = "proj-1",
            capabilities = ConversationRecallCapabilities.ALL_AVAILABLE,
            memories = persistentListOf(mem),
            nextSessionPlan = RecallNextSessionPlan(
                memoryIds = listOf("mem-1"),
                skipped = listOf(RecallSkippedMemory("mem-2", "recall_budget_exceeded")),
                totalBytes = 256,
            ),
            auditEntries = persistentListOf(audit),
            pendingRevokeMemory = mem,
        )
        composeRule.setContent {
            AgentFlowTheme {
                ApprovedMemoriesScreen(
                    state = uiState,
                    host = testHost(),
                    projects = listOf(RegisteredProject(projectId = "proj-1", name = "AgentFlow")),
                    writable = true,
                    actions = ApprovedMemoriesActions(onConfirmRevoke = { confirmed = true }),
                    onBack = {},
                    onOpenPairing = {},
                )
            }
        }
        composeRule.onNodeWithTag("approved-memories-revoke-dialog").assertIsDisplayed()
        composeRule.onNodeWithTag("approved-memories-revoke-confirm").assertIsEnabled().performClick()
        assertTrue(confirmed)
    }

    @Test
    fun approvedMemoriesScreenShowsDisabledCapabilityReason() {
        val disabledCaps = ConversationRecallCapabilities(
            schema = 1,
            conversationQuote = ConversationRecallCapabilityStatus.Available,
            approvedRecall = ConversationRecallCapabilityStatus.Unavailable("disabled"),
        )
        composeRule.setContent {
            AgentFlowTheme {
                ApprovedMemoriesScreen(
                    state = ApprovedMemoriesUiState(
                        hostKey = "host-1",
                        capabilities = disabledCaps,
                    ),
                    host = testHost(),
                    projects = emptyList(),
                    writable = true,
                    actions = ApprovedMemoriesActions(),
                    onBack = {},
                    onOpenPairing = {},
                )
            }
        }
        composeRule.onNodeWithTag("approved-memories-gate-blocked").assertIsDisplayed()
        composeRule.onNodeWithText("서버에서 이 기능이 꺼져 있습니다.", substring = true).assertIsDisplayed()
    }
}
