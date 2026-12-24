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
}
