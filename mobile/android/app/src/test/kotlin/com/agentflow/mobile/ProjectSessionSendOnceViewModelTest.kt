package com.agentflow.mobile

import com.agentflow.mobile.core.model.ApproveRecallMemoryInput
import com.agentflow.mobile.core.model.ApproveRecallMemoryResult
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConversationRecallApiException
import com.agentflow.mobile.core.model.ConversationRecallBlockReason
import com.agentflow.mobile.core.model.ConversationRecallCapabilities
import com.agentflow.mobile.core.model.ConversationRecallContract
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OwnerItemSource
import com.agentflow.mobile.core.model.OwnerTranscriptSearchResponse
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QuoteRef
import com.agentflow.mobile.core.model.RecallAuditListResponse
import com.agentflow.mobile.core.model.RecallMemory
import com.agentflow.mobile.core.model.RecallMemoryListResponse
import com.agentflow.mobile.core.model.RecallMemoryStatus
import com.agentflow.mobile.core.model.RecallNextSessionPlan
import com.agentflow.mobile.core.model.RevokeRecallMemoryResult
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.recall.ConversationRecallRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.IOException
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ProjectSessionSendOnceViewModelTest {

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private data class Sent(
        val sessionId: String,
        val text: String,
        val key: String?,
        val quoteRefs: List<QuoteRef> = emptyList(),
        val excludeMemoryIds: List<String> = emptyList(),
    )

    private class KeyRecordingRepo : TestProjectSessionRepository {
        val sent = mutableListOf<Sent>()
        var lastMessageId = "question-1"
        val messagesBySession = mutableMapOf<String, List<ProjectSessionMessage>>()
        var reply: suspend (Sent) -> Result<String> = { Result.success("running") }

        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
            ProjectSessionDetail(
                session = ProjectSessionSummary(sessionId = sessionId, projectId = "p", title = "t", status = "idle"),
                messages = (
                    messagesBySession[sessionId] ?: listOf(
                        ProjectSessionMessage(lastMessageId, BotChatRole.ASSISTANT, "어느 쪽으로 할까요?"),
                    )
                    ).toImmutableList(),
            ),
        )

        override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
            record(Sent(sessionId, text, null))

        override suspend fun sendMessage(
            sessionId: String,
            text: String,
            selection: ChatModelOption?,
            attachments: List<ChatAttachmentDraft>,
            quoteRefs: List<QuoteRef>,
            excludeMemoryIds: List<String>,
            clientMessageId: String?,
        ): Result<String> = record(Sent(sessionId, text, clientMessageId, quoteRefs, excludeMemoryIds))

        private suspend fun record(call: Sent): Result<String> {
            sent += call
            return reply(call)
        }
    }

    private class KeyRecordingRecallRepo(
        private val source: OwnerItemSource,
        private val memory: RecallMemory,
    ) : ConversationRecallRepository {
        override suspend fun loadCapabilities(): Result<ConversationRecallCapabilities> =
            Result.success(ConversationRecallCapabilities.ALL_AVAILABLE)

        override suspend fun searchOwnerTranscripts(
            query: String,
            projectId: String?,
            sessionId: String?,
            role: String?,
            includeArchived: Boolean,
            limit: Int,
            cursor: String?,
        ): Result<OwnerTranscriptSearchResponse> =
            Result.success(OwnerTranscriptSearchResponse(query = query, hits = emptyList(), nextCursor = null))

        override suspend fun fetchItemSource(sessionId: String, itemId: String): Result<OwnerItemSource> =
            if (sessionId == source.sessionId && itemId == source.itemId) {
                Result.success(source)
            } else {
                Result.failure(ConversationRecallApiException(404, "source_item_not_found", "not found"))
            }

        override suspend fun listMemories(
            projectId: String?,
            excludeMemoryIds: List<String>,
        ): Result<RecallMemoryListResponse> = Result.success(
            RecallMemoryListResponse(
                items = listOf(memory),
                nextSession = if (projectId != null) {
                    RecallNextSessionPlan(
                        memoryIds = listOf(memory.memoryId),
                        skipped = emptyList(),
                        totalBytes = 128,
                    )
                } else {
                    null
                },
            ),
        )

        override suspend fun getMemory(memoryId: String): Result<RecallMemory> =
            Result.failure(ConversationRecallApiException(404, "recall_memory_not_found", "not found"))

        override suspend fun approveMemory(input: ApproveRecallMemoryInput): Result<ApproveRecallMemoryResult> =
            error("Unexpected approveMemory")

        override suspend fun revokeMemory(memoryId: String): Result<RevokeRecallMemoryResult> =
            error("Unexpected revokeMemory")

        override suspend fun listAudit(limit: Int): Result<RecallAuditListResponse> =
            Result.success(RecallAuditListResponse(emptyList()))
    }

    private fun recallFixture(): Pair<HostProfile, KeyRecordingRecallRepo> {
        val sha = "a".repeat(64)
        val host = HostProfile(
            id = "host-1",
            displayName = "Desk",
            baseUrl = "http://127.0.0.1:19390",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            environmentId = "env-1",
            scope = MobileScope.MOBILE_STANDARD.wire,
            isActive = true,
            pairedAtEpochMs = 500L,
        )
        val source = OwnerItemSource(
            sessionId = "sess-old",
            threadId = "thr-1",
            itemId = "item-1",
            kind = "user_message",
            speakerOrigin = "owner",
            projectId = "p",
            visibilityScope = ConversationRecallContract.VISIBILITY_PRIVATE_SESSION,
            contentRevision = 1L,
            contentSha256 = sha,
            text = "단위 시험 먼저",
            createdAt = "2026-12-16T01:00:00Z",
            updatedAt = "2026-12-16T01:00:00Z",
        )
        val memory = RecallMemory(
            memoryId = "mem-1",
            approvedBy = "mobile:standard",
            sourceSessionId = source.sessionId,
            sourceItemId = source.itemId,
            contentRevision = source.contentRevision,
            contentSha256 = source.contentSha256,
            projectId = "p",
            targetKind = ConversationRecallContract.TARGET_KIND_NEW_SESSION,
            visibilityScope = ConversationRecallContract.VISIBILITY_PRIVATE_SESSION,
            pinned = true,
            approvedAt = "2026-12-16T01:05:00Z",
            status = RecallMemoryStatus.ACTIVE,
            supersedesId = null,
            statusReason = null,
            updatedAt = "2026-12-16T01:05:00Z",
        )
        return host to KeyRecordingRecallRepo(source, memory)
    }

    private fun inOpenedRecallConversation(
        body: TestScope.(ProjectSessionViewModel, KeyRecordingRepo, OwnerItemSource) -> Unit,
    ) = runTest(testDispatcher) {
        val (host, recallRepo) = recallFixture()
        val source = recallRepo.fetchItemSource("sess-old", "item-1").getOrThrow()
        val repo = KeyRecordingRepo().apply {
            messagesBySession["s1"] = emptyList()
            messagesBySession["s2"] = emptyList()
        }
        val vm = ProjectSessionViewModel(
            repository = repo,
            hostRepository = InMemoryHostRepository(listOf(host)),
            sessionExpiry = SessionExpiry(),
            recallRepository = recallRepo,
        )
        try {
            vm.openSession("s1")
            runCurrent()
            body(vm, repo, source)
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    private val lost: suspend (Sent) -> Result<String> = { Result.failure(IOException("Connection reset")) }
    private val delivered: suspend (Sent) -> Result<String> = { Result.success("running") }
    private val conflicted: suspend (Sent) -> Result<String> = {
        Result.failure(ConversationRecallApiException(409, "idempotency_key_conflict", "already used"))
    }

    private fun inOpenedConversation(body: TestScope.(ProjectSessionViewModel, KeyRecordingRepo) -> Unit) =
        runTest(testDispatcher) {
            val repo = KeyRecordingRepo()
            val vm = ProjectSessionViewModel(repo)
            try {
                vm.openSession("s1")
                runCurrent()
                body(vm, repo)
            } finally {
                vm.closeSession()
                runCurrent()
            }
        }

    private fun TestScope.send(vm: ProjectSessionViewModel, text: String) {
        vm.editInput(text)
        vm.sendMessage()
        runCurrent()
    }

    private fun TestScope.open(vm: ProjectSessionViewModel, sessionId: String) {
        vm.openSession(sessionId)
        runCurrent()
    }

    private fun TestScope.resend(vm: ProjectSessionViewModel) {
        vm.sendMessage()
        runCurrent()
    }

    private fun TestScope.choose(vm: ProjectSessionViewModel, option: String) {
        vm.submitChoice(option)
        runCurrent()
    }

    @Test
    fun aPlainSendCarriesAKey() = inOpenedConversation { vm, repo ->
        send(vm, "안녕")

        assertNotNull(repo.sent.single().key)
    }

    @Test
    fun resendingTheSameDraftAfterAFailureReusesTheKey() = inOpenedConversation { vm, repo ->
        repo.reply = lost

        send(vm, "안녕")
        vm.sendMessage()
        runCurrent()
        send(vm, "안녕 ")

        assertEquals(3, repo.sent.size)
        assertNotNull(repo.sent[0].key)
        assertEquals(repo.sent[0].key, repo.sent[1].key)
        assertEquals(repo.sent[0].key, repo.sent[2].key)
    }

    @Test
    fun theSameTextAfterASuccessGetsANewKey() = inOpenedConversation { vm, repo ->
        send(vm, "안녕")
        send(vm, "안녕")

        assertEquals(2, repo.sent.size)
        assertNotNull(repo.sent[0].key)
        assertNotNull(repo.sent[1].key)
        assertNotEquals(repo.sent[0].key, repo.sent[1].key)
    }

    @Test
    fun editingTheDraftAwayAndBackGetsANewKey() = inOpenedConversation { vm, repo ->
        repo.reply = lost

        send(vm, "안녕")
        vm.editInput("")
        send(vm, "안녕")

        assertEquals(2, repo.sent.size)
        assertNotNull(repo.sent[0].key)
        assertNotNull(repo.sent[1].key)
        assertNotEquals(repo.sent[0].key, repo.sent[1].key)
    }

    @Test
    fun theSameAnswerToTheSameQuestionKeepsItsKey() = inOpenedConversation { vm, repo ->
        repo.reply = lost

        choose(vm, "안 A")
        choose(vm, "안 A")
        choose(vm, "안 B")
        choose(vm, "안 A")
        repo.lastMessageId = "question-2"
        vm.refresh()
        runCurrent()
        choose(vm, "안 A")

        assertEquals(5, repo.sent.size)
        val keys = repo.sent.map { it.key }
        assertNotNull(keys[0])
        assertEquals(keys[0], keys[1])
        assertNotEquals(keys[0], keys[2])
        assertEquals(keys[0], keys[3])
        assertNotEquals(keys[0], keys[4])
    }

    @Test
    fun aKeyConflictOnAChoiceGivesTheSameAnswerANewKey() = inOpenedConversation { vm, repo ->
        repo.reply = conflicted

        choose(vm, "안 A")
        choose(vm, "안 A")

        assertEquals(2, repo.sent.size)
        assertNotNull(repo.sent[0].key)
        assertNotNull(repo.sent[1].key)
        assertNotEquals(repo.sent[0].key, repo.sent[1].key)
    }

    @Test
    fun aLateSuccessOfAChoiceDropsItsKey() = inOpenedConversation { vm, repo ->
        val first = CompletableDeferred<Result<String>>()
        repo.reply = { first.await() }

        choose(vm, "안 A")
        vm.openSession("s2")
        runCurrent()
        first.complete(Result.success("running"))
        runCurrent()
        repo.reply = delivered
        vm.openSession("s1")
        runCurrent()
        choose(vm, "안 A")

        assertEquals(listOf("s1", "s1"), repo.sent.map { it.sessionId })
        assertNotNull(repo.sent[0].key)
        assertNotNull(repo.sent[1].key)
        assertNotEquals(repo.sent[0].key, repo.sent[1].key)
    }

    @Test
    fun aChoiceLeavesThePendingDraftKeyAlone() = inOpenedConversation { vm, repo ->
        repo.reply = lost

        send(vm, "안녕")
        choose(vm, "안 A")
        repo.reply = delivered
        choose(vm, "안 A")
        vm.sendMessage()
        runCurrent()

        assertEquals(listOf("안녕", "안 A", "안 A", "안녕"), repo.sent.map { it.text })
        assertNotNull(repo.sent[0].key)
        assertNotNull(repo.sent[1].key)
        assertNotEquals(repo.sent[0].key, repo.sent[1].key)
        assertEquals(repo.sent[0].key, repo.sent[3].key)
    }

    @Test
    fun aKeyConflictOnAPlainSendDropsTheKey() = inOpenedConversation { vm, repo ->
        repo.reply = conflicted

        send(vm, "안녕")
        assertEquals(
            ConversationRecallBlockReason.IdempotencyKeyConflict.userFacingMessageKo,
            vm.state.value.errorMessage,
        )
        repo.reply = delivered
        vm.sendMessage()
        runCurrent()

        assertEquals(2, repo.sent.size)
        assertNotNull(repo.sent[0].key)
        assertNotNull(repo.sent[1].key)
        assertNotEquals(repo.sent[0].key, repo.sent[1].key)
    }

    @Test
    fun aLateSuccessFromAnotherConversationKeepsThePendingDraftKey() = inOpenedConversation { vm, repo ->
        val first = CompletableDeferred<Result<String>>()
        repo.reply = { first.await() }

        send(vm, "먼저 보낸 말")
        vm.openSession("s2")
        runCurrent()
        repo.reply = lost
        send(vm, "안녕")
        first.complete(Result.success("running"))
        runCurrent()
        vm.sendMessage()
        runCurrent()

        assertEquals(listOf("s1", "s2", "s2"), repo.sent.map { it.sessionId })
        assertNotNull(repo.sent[1].key)
        assertEquals(repo.sent[1].key, repo.sent[2].key)
    }

    @Test
    fun eachConversationKeepsItsOwnKeyAcrossSwitches() = inOpenedConversation { vm, repo ->
        repo.reply = lost

        send(vm, "안녕")
        open(vm, "s2")
        open(vm, "s1")
        resend(vm)
        open(vm, "s2")
        send(vm, "반가워")
        open(vm, "s1")
        resend(vm)
        open(vm, "s2")
        resend(vm)

        assertEquals(listOf("s1", "s1", "s2", "s1", "s2"), repo.sent.map { it.sessionId })
        val keys = repo.sent.map { it.key }
        assertNotNull(keys[0])
        assertNotNull(keys[2])
        assertEquals(keys[0], keys[1])
        assertEquals(keys[0], keys[3])
        assertEquals(keys[2], keys[4])
        assertNotEquals(keys[0], keys[2])
    }

    @Test
    fun aSuccessThatArrivesInAnotherConversationDropsItsOwnKey() = inOpenedConversation { vm, repo ->
        val first = CompletableDeferred<Result<String>>()
        repo.reply = { first.await() }

        send(vm, "안녕")
        open(vm, "s2")
        first.complete(Result.success("running"))
        runCurrent()
        repo.reply = delivered
        open(vm, "s1")
        send(vm, "안녕")

        assertEquals(listOf("s1", "s1"), repo.sent.map { it.sessionId })
        assertNotNull(repo.sent[0].key)
        assertNotNull(repo.sent[1].key)
        assertNotEquals(repo.sent[0].key, repo.sent[1].key)
    }

    @Test
    fun resetConnectionForgetsChoiceAndDraftKeys() = inOpenedConversation { vm, repo ->
        repo.reply = lost

        send(vm, "안녕")
        choose(vm, "안 A")
        vm.resetConnection()
        runCurrent()
        open(vm, "s1")
        send(vm, "안녕")
        choose(vm, "안 A")

        assertEquals(listOf("안녕", "안 A", "안녕", "안 A"), repo.sent.map { it.text })
        val keys = repo.sent.map { it.key }
        assertNotNull(keys[0])
        assertNotNull(keys[1])
        assertNotEquals(keys[0], keys[2])
        assertNotEquals(keys[1], keys[3])
    }

    @Test
    fun excludedMemorySendKeepsKeyAndExclusionAfterRefreshAndSwitch() = inOpenedRecallConversation { vm, repo, _ ->
        repo.reply = lost
        vm.toggleExcludeMemoryForSend("mem-1")
        send(vm, "기억 제외")

        repo.messagesBySession["s1"] = listOf(
            ProjectSessionMessage("u-1", BotChatRole.USER, "기억 제외"),
        )
        vm.refresh()
        runCurrent()
        assertEquals(setOf("mem-1"), vm.state.value.recall.excludedMemoryIds)
        resend(vm)

        open(vm, "s2")
        assertTrue(vm.state.value.recall.excludedMemoryIds.isEmpty())
        open(vm, "s1")
        assertEquals(setOf("mem-1"), vm.state.value.recall.excludedMemoryIds)
        repo.reply = delivered
        resend(vm)

        assertEquals(3, repo.sent.size)
        val firstKey = repo.sent[0].key
        assertNotNull(firstKey)
        assertEquals(firstKey, repo.sent[1].key)
        assertEquals(firstKey, repo.sent[2].key)
        assertEquals(List(3) { listOf("mem-1") }, repo.sent.map { it.excludeMemoryIds })
        assertTrue(vm.state.value.recall.excludedMemoryIds.isEmpty())
        assertEquals("", vm.state.value.inputText)

        send(vm, "기억 제외")
        assertNotEquals(firstKey, repo.sent[3].key)
        assertTrue(repo.sent[3].excludeMemoryIds.isEmpty())
    }

    @Test
    fun quotedAndExcludedSendSurvivesSwitchAndClearsOnLateSuccess() = inOpenedRecallConversation { vm, repo, source ->
        repo.reply = lost
        vm.toggleExcludeMemoryForSend("mem-1")
        vm.attachQuoteFromSource(source)
        send(vm, "인용 전송")

        repo.messagesBySession["s1"] = listOf(
            ProjectSessionMessage("u-1", BotChatRole.USER, "인용 전송"),
        )
        open(vm, "s2")
        assertTrue(vm.state.value.recall.attachedQuotes.isEmpty())
        assertTrue(vm.state.value.recall.excludedMemoryIds.isEmpty())
        open(vm, "s1")
        assertEquals(listOf(source.id), vm.state.value.recall.attachedQuotes.map { it.id })
        assertEquals(setOf("mem-1"), vm.state.value.recall.excludedMemoryIds)

        val second = CompletableDeferred<Result<String>>()
        repo.reply = { second.await() }
        resend(vm)
        open(vm, "s2")
        second.complete(Result.success("running"))
        runCurrent()
        open(vm, "s1")

        assertEquals(2, repo.sent.size)
        assertNotNull(repo.sent[0].key)
        assertEquals(repo.sent[0].key, repo.sent[1].key)
        assertEquals(listOf(source.quoteRef), repo.sent[0].quoteRefs)
        assertEquals(listOf(source.quoteRef), repo.sent[1].quoteRefs)
        assertEquals(listOf("mem-1"), repo.sent[0].excludeMemoryIds)
        assertEquals(listOf("mem-1"), repo.sent[1].excludeMemoryIds)
        assertTrue(vm.state.value.recall.attachedQuotes.isEmpty())
        assertTrue(vm.state.value.recall.excludedMemoryIds.isEmpty())
        assertEquals("", vm.state.value.inputText)
    }
}
