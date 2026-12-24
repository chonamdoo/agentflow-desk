package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConversationRecallApiException
import com.agentflow.mobile.core.model.ConversationRecallBlockReason
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QuoteRef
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

    private data class Sent(val sessionId: String, val text: String, val key: String?)

    private class KeyRecordingRepo : TestProjectSessionRepository {
        val sent = mutableListOf<Sent>()
        var lastMessageId = "question-1"
        var reply: suspend (Sent) -> Result<String> = { Result.success("running") }

        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
            ProjectSessionDetail(
                session = ProjectSessionSummary(sessionId = sessionId, projectId = "p", title = "t", status = "idle"),
                messages = listOf(
                    ProjectSessionMessage(lastMessageId, BotChatRole.ASSISTANT, "어느 쪽으로 할까요?"),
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
        ): Result<String> = record(Sent(sessionId, text, clientMessageId))

        private suspend fun record(call: Sent): Result<String> {
            sent += call
            return reply(call)
        }
    }

    private val lost: suspend (Sent) -> Result<String> = { Result.failure(IOException("Connection reset")) }
    private val delivered: suspend (Sent) -> Result<String> = { Result.success("running") }

    private fun TestScope.opened(repo: KeyRecordingRepo): ProjectSessionViewModel {
        val vm = ProjectSessionViewModel(repo)
        vm.openSession("s1")
        runCurrent()
        return vm
    }

    private fun TestScope.send(vm: ProjectSessionViewModel, text: String) {
        vm.editInput(text)
        vm.sendMessage()
        runCurrent()
    }

    private fun TestScope.choose(vm: ProjectSessionViewModel, option: String) {
        vm.submitChoice(option)
        runCurrent()
    }

    private fun TestScope.close(vm: ProjectSessionViewModel) {
        vm.closeSession()
        runCurrent()
    }

    @Test
    fun aPlainSendCarriesAKey() = runTest(testDispatcher) {
        val repo = KeyRecordingRepo()
        val vm = opened(repo)

        send(vm, "안녕")

        assertNotNull(repo.sent.single().key)
        close(vm)
    }

    @Test
    fun resendingTheSameDraftAfterAFailureReusesTheKey() = runTest(testDispatcher) {
        val repo = KeyRecordingRepo().apply { reply = lost }
        val vm = opened(repo)

        send(vm, "안녕")
        vm.sendMessage()
        runCurrent()
        send(vm, "안녕 ")

        assertEquals(3, repo.sent.size)
        assertNotNull(repo.sent[0].key)
        assertEquals(repo.sent[0].key, repo.sent[1].key)
        assertEquals(repo.sent[0].key, repo.sent[2].key)
        close(vm)
    }

    @Test
    fun theSameTextAfterASuccessGetsANewKey() = runTest(testDispatcher) {
        val repo = KeyRecordingRepo()
        val vm = opened(repo)

        send(vm, "안녕")
        send(vm, "안녕")

        assertEquals(2, repo.sent.size)
        assertNotNull(repo.sent[0].key)
        assertNotNull(repo.sent[1].key)
        assertNotEquals(repo.sent[0].key, repo.sent[1].key)
        close(vm)
    }

    @Test
    fun editingTheDraftAwayAndBackGetsANewKey() = runTest(testDispatcher) {
        val repo = KeyRecordingRepo().apply { reply = lost }
        val vm = opened(repo)

        send(vm, "안녕")
        vm.editInput("")
        send(vm, "안녕")

        assertEquals(2, repo.sent.size)
        assertNotNull(repo.sent[0].key)
        assertNotNull(repo.sent[1].key)
        assertNotEquals(repo.sent[0].key, repo.sent[1].key)
        close(vm)
    }

    @Test
    fun theSameAnswerToTheSameQuestionKeepsItsKey() = runTest(testDispatcher) {
        val repo = KeyRecordingRepo().apply { reply = lost }
        val vm = opened(repo)

        choose(vm, "안 A")
        choose(vm, "안 A")
        choose(vm, "안 B")
        repo.lastMessageId = "question-2"
        vm.refresh()
        runCurrent()
        choose(vm, "안 A")

        assertEquals(4, repo.sent.size)
        val keys = repo.sent.map { it.key }
        assertNotNull(keys[0])
        assertEquals(keys[0], keys[1])
        assertNotEquals(keys[0], keys[2])
        assertNotEquals(keys[0], keys[3])
        close(vm)
    }

    @Test
    fun aChoiceLeavesThePendingDraftKeyAlone() = runTest(testDispatcher) {
        val repo = KeyRecordingRepo().apply { reply = lost }
        val vm = opened(repo)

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
        close(vm)
    }

    @Test
    fun aKeyConflictOnAPlainSendDropsTheKey() = runTest(testDispatcher) {
        val repo = KeyRecordingRepo().apply {
            reply = {
                Result.failure(ConversationRecallApiException(409, "idempotency_key_conflict", "already used"))
            }
        }
        val vm = opened(repo)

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
        close(vm)
    }

    @Test
    fun aLateSuccessFromAnotherConversationKeepsThePendingDraftKey() = runTest(testDispatcher) {
        val first = CompletableDeferred<Result<String>>()
        val repo = KeyRecordingRepo().apply { reply = { first.await() } }
        val vm = opened(repo)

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
        close(vm)
    }
}
