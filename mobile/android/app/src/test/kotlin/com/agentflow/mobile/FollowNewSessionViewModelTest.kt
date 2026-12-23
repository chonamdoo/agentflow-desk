package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QuoteRef
import com.agentflow.mobile.domain.repository.SentMessage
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
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class FollowNewSessionViewModelTest {
    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private class Desk : TestProjectSessionRepository {
        val answer = CompletableDeferred<Result<SentMessage>>()
        val stored = mutableMapOf<String, List<ProjectSessionMessage>>()

        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
            ProjectSessionDetail(
                session = ProjectSessionSummary(sessionId, "one", sessionId, "idle", provider = "local-llm"),
                messages = stored[sessionId].orEmpty().toImmutableList(),
            ),
        )

        override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
            error("deliverMessage carries the send")

        override suspend fun deliverMessage(
            sessionId: String,
            text: String,
            selection: ChatModelOption?,
            attachments: List<ChatAttachmentDraft>,
            quoteRefs: List<QuoteRef>,
            excludeMemoryIds: List<String>,
            clientMessageId: String?,
        ): Result<SentMessage> = answer.await().onSuccess {
            val target = it.sessionId?.takeIf(String::isNotBlank) ?: sessionId
            stored[target] = stored[target].orEmpty() + ProjectSessionMessage("sent", BotChatRole.USER, text)
        }
    }

    private fun TestScope.sending(desk: Desk): ProjectSessionViewModel {
        val vm = ProjectSessionViewModel(desk)
        vm.openSession("s1", projectName = "책방")
        runCurrent()
        vm.editInput("이어서 해 줘")
        vm.sendMessage()
        runCurrent()
        return vm
    }

    private fun TestScope.answered(desk: Desk, sessionId: String?) {
        desk.answer.complete(Result.success(SentMessage("running", sessionId)))
        runCurrent()
    }

    private fun TestScope.leave(vm: ProjectSessionViewModel) {
        vm.closeSession()
        runCurrent()
    }

    @Test
    fun anotherSessionIdMovesToTheNewConversationWithTheSentText() = runTest(testDispatcher) {
        val desk = Desk()
        val vm = sending(desk)
        answered(desk, "s2")
        assertEquals("s2", vm.state.value.followSessionId)
        assertFalse(vm.state.value.isSending)
        assertEquals("", vm.state.value.inputText)

        vm.openSession("s2", projectName = "책방")
        runCurrent()
        assertEquals("s2", vm.state.value.sessionId)
        assertEquals(listOf("이어서 해 줘"), vm.state.value.messages.map { it.content })
        assertEquals("", vm.state.value.inputText)
        assertFalse(vm.state.value.isSending)
        assertNull(vm.state.value.followSessionId)

        vm.openSession("s1")
        runCurrent()
        assertEquals("", vm.state.value.inputText)
        assertNull(vm.state.value.followSessionId)
        leave(vm)
    }

    @Test
    fun theDraftAndAttachmentAddedWhileWaitingStayInTheOldConversation() = runTest(testDispatcher) {
        val desk = Desk()
        val vm = sending(desk)
        val later = ChatAttachmentDraft("late", "다음 자료.txt", "text/plain", "7J6Q66OM", 6)
        vm.editInput("다음에 할 말")
        vm.addAttachment(later)
        answered(desk, "s2")
        vm.openSession("s2")
        runCurrent()
        assertEquals("", vm.state.value.inputText)
        assertTrue(vm.state.value.attachments.isEmpty())
        vm.openSession("s1")
        runCurrent()
        assertEquals("다음에 할 말", vm.state.value.inputText)
        assertEquals(listOf(later), vm.state.value.attachments)
        leave(vm)
    }

    @Test
    fun theSameMissingOrBlankSessionIdStays() = runTest(testDispatcher) {
        listOf("s1", null, "", "  ").forEach { returned ->
            val desk = Desk()
            val vm = sending(desk)
            answered(desk, returned)
            assertEquals("s1", vm.state.value.sessionId)
            assertNull(vm.state.value.followSessionId)
            assertEquals("", vm.state.value.inputText)
            leave(vm)
        }
    }

    @Test
    fun aPersonWhoOpenedAnotherConversationIsNotDragged() = runTest(testDispatcher) {
        val desk = Desk()
        val vm = sending(desk)
        vm.openSession("s3")
        runCurrent()
        answered(desk, "s2")
        assertEquals("s3", vm.state.value.sessionId)
        assertNull(vm.state.value.followSessionId)
        vm.openSession("s1")
        runCurrent()
        assertNull(vm.state.value.followSessionId)
        assertEquals("", vm.state.value.inputText)
        leave(vm)
    }

    @Test
    fun aPersonWhoLeftTheConversationIsNotDraggedWhenTheyComeBack() = runTest(testDispatcher) {
        val desk = Desk()
        val vm = sending(desk)
        vm.closeSession("s1")
        answered(desk, "s2")
        vm.openSession("s1")
        runCurrent()
        assertNull(vm.state.value.followSessionId)
        leave(vm)
    }

    @Test
    fun aPersonWhoOnlyPutTheAppAwayStillMoves() = runTest(testDispatcher) {
        val desk = Desk()
        val vm = sending(desk)
        vm.setVisible("s1", false)
        answered(desk, "s2")
        assertEquals("s2", vm.state.value.followSessionId)
        leave(vm)
    }

    @Test
    fun aFailedSendStaysAndKeepsTheText() = runTest(testDispatcher) {
        val desk = Desk()
        val vm = sending(desk)
        desk.answer.complete(Result.failure(IOException("끊김")))
        runCurrent()
        assertEquals("s1", vm.state.value.sessionId)
        assertNull(vm.state.value.followSessionId)
        assertEquals("이어서 해 줘", vm.state.value.inputText)
        leave(vm)
    }
}
