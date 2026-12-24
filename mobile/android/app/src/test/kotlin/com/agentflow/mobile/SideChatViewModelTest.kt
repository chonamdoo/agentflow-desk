package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QuoteRef
import com.agentflow.mobile.core.model.SubagentStopResult
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SideChatRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.ui.screens.sideChatBlockedReason
import com.agentflow.mobile.viewmodel.SideChatUiState
import com.agentflow.mobile.viewmodel.SideChatViewModel
import java.io.IOException
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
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
class SideChatViewModelTest {
    private val dispatcher = StandardTestDispatcher()
    private val host = HostProfile(
        id = "desk",
        displayName = "desk",
        baseUrl = "http://desk",
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
        scope = MobileScope.MOBILE_STANDARD.wire,
        isActive = true,
        pairedAtEpochMs = 1L,
    )

    private var status = "running"
    private var roles = listOf(BotChatRole.USER)
    private var loads = 0
    private var loadFailure: Throwable? = null
    private var sendFailure: Throwable? = null
    private val expiry = SessionExpiry()
    private var started: suspend () -> Result<String> = { Result.success("side") }

    private val sideChats = object : SideChatRepository {
        override suspend fun start(host: HostProfile, sessionId: String, question: String) = started()
    }
    private val sessions = object : ProjectSessionRepository {
        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
            loads++
            loadFailure?.let { return Result.failure(it) }
            return Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(sessionId, "p", "질문", status),
                    messages = roles.mapIndexed { index, role -> ProjectSessionMessage("m$index", role, "글 $index") }.toImmutableList(),
                ),
            )
        }

        override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
            sendFailure?.let { Result.failure(it) } ?: Result.success("accepted")
        override suspend fun sendMessage(
            sessionId: String,
            text: String,
            selection: ChatModelOption?,
            attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
            quoteRefs: List<QuoteRef>,
            excludeMemoryIds: List<String>,
            clientMessageId: String?,
        ) = Result.success("accepted")
        override suspend fun interruptSession(sessionId: String): Result<String> = error("unexpected")
        override suspend fun stopSubagent(sessionId: String, itemId: String, controlId: String): Result<SubagentStopResult> = error("unexpected")
    }
    private val model = SideChatViewModel(sideChats, sessions, expiry)

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun ask(text: String = "질문") {
        model.bind(host, "main")
        model.open()
        model.edit(text)
        model.ask {}
    }

    @Test
    fun theAnswerIsReadUntilItEndsAndNotAfterTheSheetCloses() = runTest(dispatcher) {
        ask()
        runCurrent()
        assertTrue(model.state.value.isAnswering)
        assertEquals("", model.state.value.input)
        model.close()
        val whenClosed = loads
        advanceTimeBy(60_000)
        assertEquals(whenClosed, loads)
        status = "idle"
        roles = listOf(BotChatRole.USER, BotChatRole.ASSISTANT)
        model.open()
        advanceUntilIdle()
        assertFalse(model.state.value.isAnswering)
        assertEquals(whenClosed + 1, loads)
        assertEquals(2, model.state.value.messages.size)
    }

    @Test
    fun aQuestionThatNeverGetsAnAnswerStopsWaitingAndSaysSo() = runTest(dispatcher) {
        status = "idle"
        ask()
        advanceUntilIdle()
        assertFalse(model.state.value.isAnswering)
        assertTrue(model.state.value.canReload)
        assertEquals("아직 답을 받지 못했어요.", model.state.value.error)
    }

    @Test
    fun aFailedReadKeepsWhatWasShownAndCanBeReadAgain() = runTest(dispatcher) {
        ask()
        runCurrent()
        loadFailure = IOException("연결이 끊겼습니다")
        advanceUntilIdle()
        assertEquals(1, model.state.value.messages.size)
        assertEquals("연결이 끊겼습니다", model.state.value.error)
        loadFailure = null
        status = "idle"
        roles = listOf(BotChatRole.USER, BotChatRole.ASSISTANT)
        model.reload()
        advanceUntilIdle()
        assertNull(model.state.value.error)
        assertEquals(2, model.state.value.messages.size)
    }

    @Test
    fun aRevokedTokenOnAFollowUpExpiresTheConnection() = runTest(dispatcher) {
        status = "idle"
        roles = listOf(BotChatRole.USER, BotChatRole.ASSISTANT)
        ask()
        advanceUntilIdle()
        assertFalse(expiry.isExpired(host))
        sendFailure = UnauthorizedSessionException()
        model.edit("다시")
        model.ask {}
        advanceUntilIdle()
        assertTrue(expiry.isExpired(host))
    }

    @Test
    fun aRevokedTokenWhileReadingTheAnswerExpiresTheConnection() = runTest(dispatcher) {
        loadFailure = UnauthorizedSessionException()
        ask()
        advanceUntilIdle()
        assertTrue(expiry.isExpired(host))
    }

    @Test
    fun anAnswerForTheConversationLeftBehindIsIgnored() = runTest(dispatcher) {
        val gate = CompletableDeferred<Result<String>>()
        started = { gate.await() }
        ask()
        runCurrent()
        model.ask { error("sent twice") }
        model.bind(host, "other")
        gate.complete(Result.success("side"))
        advanceUntilIdle()
        assertEquals(SideChatUiState("other"), model.state.value)
        assertEquals(0, loads)
    }

    @Test
    fun anAnswerForAnEarlierVisitIsIgnored() = runTest(dispatcher) {
        val gate = CompletableDeferred<Result<String>>()
        started = { gate.await() }
        ask()
        runCurrent()
        model.bind(host, "other")
        model.bind(host, "main")
        gate.complete(Result.success("side"))
        advanceUntilIdle()
        assertEquals(SideChatUiState("main"), model.state.value)
        assertEquals(0, loads)
    }

    @Test
    fun theEntryFollowsWhatTheComputerSaysForEveryProvider() {
        for (provider in listOf("claude", "codex", "agy", "local-llm")) {
            assertNull(provider, sideChatBlockedReason(true, provider, emptySet()))
            assertEquals(
                provider,
                "이 대화의 AI는 읽기만 하게 할 수 없어서 따로 물어볼 수 없어요.",
                sideChatBlockedReason(true, " ${provider.uppercase()} ", setOf(provider)),
            )
            assertEquals(provider, "이 컴퓨터의 AgentFlow는 따로 물어보기를 지원하지 않아요.", sideChatBlockedReason(false, provider, emptySet()))
        }
    }

    @Test
    fun aQuestionOverTheServerLimitIsNotSent() = runTest(dispatcher) {
        started = { error("unexpected") }
        ask("가".repeat(SideChatUiState.MAX_QUESTION_CHARS + 1))
        advanceUntilIdle()
        assertTrue(model.state.value.isTooLong)
        assertFalse(model.state.value.isSending)
    }
}
