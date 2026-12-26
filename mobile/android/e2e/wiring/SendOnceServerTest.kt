package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ApproveRecallMemoryInput
import com.agentflow.mobile.core.model.ConversationRecallBlockReason
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.recall.ConversationRecallApiService
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.ConversationRecallRepositoryImpl
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import kotlinx.coroutines.runBlocking
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URI
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class SendOnceServerTest : WiringServerCase() {
    private class ResponseLosingForwarder(private val upstreamPort: Int) {
        private val listener = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        private val sockets = CopyOnWriteArrayList<Socket>()
        private val sendRequest = Regex("POST /api/sessions/[^ /]+/messages ")
        private val clientMessageIdPattern = Regex("\"clientMessageId\"\\s*:\\s*\"([^\"]+)\"")
        val url = "http://127.0.0.1:${listener.localPort}"
        private val ownHost = "Host: 127.0.0.1:${listener.localPort}\r\n"
        private val serverHost = "Host: 127.0.0.1:$upstreamPort\r\n"
        val posts = AtomicInteger()
        val responsesToLose = AtomicInteger()
        val clientMessageIds = CopyOnWriteArrayList<String>()

        init {
            thread(isDaemon = true) {
                while (true) {
                    val client = runCatching { listener.accept() }.getOrNull() ?: break
                    relay(client, Socket("127.0.0.1", upstreamPort))
                }
            }
        }

        private fun relay(client: Socket, server: Socket) {
            sockets += client
            sockets += server
            val losing = AtomicBoolean(false)
            val requestBuffer = StringBuilder()
            var awaitingClientMessageId = false
            thread(isDaemon = true) {
                pump(client, server) { chunk ->
                    val request = String(chunk, Charsets.ISO_8859_1)
                    if (sendRequest.containsMatchIn(request)) {
                        posts.incrementAndGet()
                        requestBuffer.setLength(0)
                        awaitingClientMessageId = true
                        if (responsesToLose.getAndUpdate { maxOf(it - 1, 0) } > 0) losing.set(true)
                    }
                    if (awaitingClientMessageId) {
                        requestBuffer.append(request)
                        clientMessageIdPattern.find(requestBuffer)?.let { match ->
                            clientMessageIds += match.groupValues[1]
                            awaitingClientMessageId = false
                            requestBuffer.setLength(0)
                        }
                    }
                    request.replace(ownHost, serverHost).toByteArray(Charsets.ISO_8859_1)
                }
            }
            thread(isDaemon = true) {
                pump(server, client) { chunk ->
                    if (losing.get()) client.setSoLinger(true, 0)
                    chunk.takeUnless { losing.get() }
                }
            }
        }

        private fun pump(from: Socket, to: Socket, forwarded: (ByteArray) -> ByteArray?) {
            runCatching {
                val buffer = ByteArray(65536)
                while (true) {
                    val read = from.getInputStream().read(buffer)
                    if (read < 0) break
                    val chunk = forwarded(buffer.copyOf(read)) ?: break
                    to.getOutputStream().write(chunk)
                    to.getOutputStream().flush()
                }
            }
            runCatching { to.close() }
            runCatching { from.close() }
        }

        fun close() {
            runCatching { listener.close() }
            sockets.forEach { runCatching { it.close() } }
        }
    }

    private var forwarder: ResponseLosingForwarder? = null
    private var openedPhone: Phone? = null

    @After
    fun closePhoneAndForwarder() {
        openedPhone?.finish()
        forwarder?.close()
    }

    private fun answerEveryTurn() = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "root=\${0%/bin/*}",
            "case \"\$*\" in *--no-session-persistence*) exit 0 ;; esac",
            "IFS= read -r first || first=",
            "case \"\$* \$first\" in",
            "  *HOLD_TURN*) i=0; while [ ! -f \"\$root/release\" ] && [ \$i -lt 300 ]; do /bin/sleep 0.1; i=\$((i+1)); done ;;",
            "esac",
            "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\",\"session_id\":\"cl-1\"}'",
        ).joinToString("\n", postfix = "\n"),
    )

    private inner class Phone(title: String, existingSessionId: String? = null) {
        val sessionId = existingSessionId ?: createSession(title)
        private val token = pairedToken(MobileScope.MOBILE_STANDARD)
        private val direct = Device(token, MobileScope.MOBILE_STANDARD.wire).host
        val link = ResponseLosingForwarder(URI(direct.baseUrl).port).also { forwarder = it }
        private val host = direct.copy(baseUrl = link.url)
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val expiry = SessionExpiry()
        private val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        private val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        private val retrofit = NetworkModule.provideRetrofit(http, json)
        private val api = NetworkModule.provideApiService(retrofit)
        val recall = ConversationRecallRepositoryImpl(
            hosts,
            retrofit.create(ConversationRecallApiService::class.java),
            registry,
            expiry,
        )
        val conversation = ProjectSessionViewModel(
            repository = ProjectSessionRepositoryImpl(hosts, api),
            hostRepository = hosts,
            sessionExpiry = expiry,
            recallRepository = recall,
        )

        fun open() {
            openedPhone = this
            compose.setContent {
                val state by conversation.state.collectAsState()
                AgentFlowTheme {
                    ProjectSessionScreen(
                        state = state,
                        scope = host.scope,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = conversation::editInput,
                        onSendMessage = conversation::sendMessage,
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
            conversation.openSession(sessionId)
            await { conversation.state.value.session != null && !conversation.state.value.isLoading }
        }

        fun tapSend() {
            compose.onNodeWithContentDescription("보내기").performClick()
            compose.waitForIdle()
            await { !conversation.state.value.isSending }
        }

        fun reconnect() {
            conversation.refresh()
            await { !conversation.state.value.isConnectionLost }
        }

        fun type(text: String) {
            conversation.editInput(text)
            compose.waitForIdle()
        }

        fun turns(): Int = sqlite("SELECT COUNT(*) FROM turns WHERE session_id='$sessionId';").toInt()

        fun finish() {
            conversation.closeSession(sessionId)
        }
    }

    @Test
    fun oneTapWhoseResponseIsLostMakesOneTurn() {
        answerEveryTurn()
        val phone = Phone("한 번 누름")
        phone.open()
        phone.link.responsesToLose.set(1)

        phone.type("안녕")
        phone.tapSend()

        assertTrue("posts=${phone.link.posts.get()}", phone.link.posts.get() >= 2)
        assertEquals("posts=${phone.link.posts.get()}", 1, phone.turns())
        assertEquals(null, phone.conversation.state.value.errorMessage)
        assertEquals("", phone.conversation.state.value.inputText)
    }

    @Test
    fun sendingTheSameDraftAgainAfterAnErrorMakesOneTurn() {
        answerEveryTurn()
        val phone = Phone("다시 누름")
        phone.open()
        phone.link.responsesToLose.set(Int.MAX_VALUE)

        phone.type("안녕")
        phone.tapSend()
        assertTrue(phone.conversation.state.value.errorMessage != null)
        assertEquals("안녕", phone.conversation.state.value.inputText)
        phone.link.responsesToLose.set(0)
        phone.reconnect()
        phone.tapSend()

        assertTrue("posts=${phone.link.posts.get()}", phone.link.posts.get() >= 2)
        assertEquals("posts=${phone.link.posts.get()}", 1, phone.turns())
        assertEquals(null, phone.conversation.state.value.errorMessage)
        assertEquals("", phone.conversation.state.value.inputText)
    }

    @Test
    fun theSameTextSentAgainOnPurposeMakesTwoTurns() {
        answerEveryTurn()
        val phone = Phone("일부러 두 번")
        phone.open()

        phone.type("안녕")
        phone.tapSend()
        phone.type("안녕")
        phone.tapSend()

        assertEquals(2, phone.link.posts.get())
        assertEquals(2, phone.turns())
    }

    @Test
    fun aQueuedMessageRemovedElsewhereDoesNotKeepTheDraftStuck() {
        answerEveryTurn()
        val phone = Phone("대기 중 삭제")
        phone.open()
        call("POST", "/api/sessions/${phone.sessionId}/messages", """{"input":{"text":"HOLD_TURN"}}""")
        phone.link.responsesToLose.set(Int.MAX_VALUE)
        phone.type("안녕")
        phone.tapSend()
        phone.link.responsesToLose.set(0)
        phone.reconnect()

        val queued = call("GET", "/api/sessions/${phone.sessionId}/queue").getValue("messages").jsonArray
        call("DELETE", "/api/sessions/${phone.sessionId}/queue/${queued.single().jsonObject.text("id")}")
        phone.tapSend()
        assertEquals(
            ConversationRecallBlockReason.IdempotencyKeyConflict.userFacingMessageKo,
            phone.conversation.state.value.errorMessage,
        )
        assertEquals("안녕", phone.conversation.state.value.inputText)
        phone.tapSend()

        assertEquals(null, phone.conversation.state.value.errorMessage)
        assertEquals("", phone.conversation.state.value.inputText)
        assertEquals(3, phone.turns())
        File(root, "release").writeText("")
        await { sqlite("SELECT COUNT(*) FROM turns WHERE session_id='${phone.sessionId}' AND status IN ('running','starting','queued');") == "0" }
    }

    @Test
    fun returningFromAnotherConversationResendsWithTheSameClientMessageId() {
        answerEveryTurn()
        val phone = Phone("대화 A")
        val otherSessionId = createSession("대화 B")
        phone.open()
        phone.link.responsesToLose.set(Int.MAX_VALUE)

        phone.type("안녕")
        phone.tapSend()
        assertTrue(phone.conversation.state.value.errorMessage != null)
        assertEquals("안녕", phone.conversation.state.value.inputText)
        val firstPosts = phone.link.posts.get()
        assertTrue("posts=$firstPosts", firstPosts >= 1)
        assertEquals(firstPosts, phone.link.clientMessageIds.size)

        phone.link.responsesToLose.set(0)
        compose.runOnIdle { phone.conversation.openSession(otherSessionId) }
        await {
            phone.conversation.state.value.session?.sessionId == otherSessionId &&
                !phone.conversation.state.value.isLoading
        }
        assertEquals("", phone.conversation.state.value.inputText)

        compose.runOnIdle { phone.conversation.openSession(phone.sessionId) }
        await {
            phone.conversation.state.value.session?.sessionId == phone.sessionId &&
                !phone.conversation.state.value.isLoading
        }
        assertEquals("안녕", phone.conversation.state.value.inputText)
        phone.tapSend()

        val totalPosts = phone.link.posts.get()
        assertTrue("posts=$totalPosts", totalPosts > firstPosts)
        assertEquals(totalPosts, phone.link.clientMessageIds.size)
        assertEquals(1, phone.link.clientMessageIds.distinct().size)
        assertEquals(1, phone.turns())
        assertEquals(
            1,
            sqlite("SELECT COUNT(*) FROM items WHERE session_id='${phone.sessionId}' AND kind='user_message';").toInt(),
        )
        assertEquals(
            phone.link.clientMessageIds.first(),
            sqlite("SELECT json_extract(data, '$.clientMessageId') FROM items WHERE session_id='${phone.sessionId}' AND kind='user_message';"),
        )
        assertEquals(null, phone.conversation.state.value.errorMessage)
        assertEquals("", phone.conversation.state.value.inputText)
    }

    @Test
    fun quoteAndExcludedMemoryRetryAfterLostResponseMakesOneTurn() {
        answerEveryTurn()
        call(
            "PATCH",
            "/api/settings",
            """{"sessions":{"conversationQuote":true,"approvedRecall":true}}""",
        )
        val workDir = File(root, "work").absolutePath
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"인용재전송","source":{"type":"local","path":"$workDir"}}""",
        ).getValue("project").jsonObject.text("id")
        val sourceSessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","projectId":"$projectId","cwd":"$workDir","title":"원본 대화"}""",
        ).text("sessionId")
        call("POST", "/api/sessions/$sourceSessionId/messages", """{"input":{"text":"기억할 핵심 사실"}}""")
        await { sqlite("SELECT COUNT(*) FROM items WHERE session_id='$sourceSessionId' AND kind='user_message';").toInt() >= 1 }
        val targetSessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","projectId":"$projectId","cwd":"$workDir","title":"대상 대화"}""",
        ).text("sessionId")

        val phone = Phone("대상 대화", targetSessionId)
        val search = runBlocking { phone.recall.searchOwnerTranscripts("기억할 핵심 사실", projectId = projectId) }.getOrThrow()
        val hit = search.hits.first { it.sessionId == sourceSessionId }
        val source = runBlocking { phone.recall.fetchItemSource(hit.sessionId, hit.itemId) }.getOrThrow()
        val approved = runBlocking {
            phone.recall.approveMemory(
                ApproveRecallMemoryInput(
                    sessionId = source.sessionId,
                    itemId = source.itemId,
                    contentRevision = source.contentRevision,
                    contentSha256 = source.contentSha256,
                ),
            )
        }.getOrThrow()
        val memoryId = approved.memory.memoryId

        phone.open()
        await {
            phone.conversation.state.value.recall.nextSessionPlan?.memoryIds?.contains(memoryId) == true
        }
        compose.runOnIdle {
            phone.conversation.attachQuoteFromSource(source)
            phone.conversation.toggleExcludeMemoryForSend(memoryId)
        }
        assertEquals(1, phone.conversation.state.value.recall.attachedQuotes.size)
        assertTrue(memoryId in phone.conversation.state.value.recall.excludedMemoryIds)

        phone.link.responsesToLose.set(Int.MAX_VALUE)
        phone.type("인용과 제외 포함 질문")
        compose.onNodeWithContentDescription("보내기").performClick()
        await {
            val s = phone.conversation.state.value
            !s.recall.isVerifyingForSend && !s.isSending && (s.errorMessage != null || s.recall.sendBlockReason != null || s.inputText.isEmpty())
        }
        assertTrue(
            "err=${phone.conversation.state.value.errorMessage} block=${phone.conversation.state.value.recall.sendBlockReason}",
            phone.conversation.state.value.errorMessage != null,
        )
        assertEquals("인용과 제외 포함 질문", phone.conversation.state.value.inputText)
        assertEquals(1, phone.conversation.state.value.recall.attachedQuotes.size)
        assertTrue(memoryId in phone.conversation.state.value.recall.excludedMemoryIds)
        val firstPosts = phone.link.posts.get()
        assertTrue("posts=$firstPosts", firstPosts >= 1)

        phone.link.responsesToLose.set(0)
        phone.reconnect()
        compose.onNodeWithContentDescription("보내기").performClick()
        await {
            val s = phone.conversation.state.value
            !s.recall.isVerifyingForSend && !s.isSending && (s.inputText.isEmpty() || s.recall.sendBlockReason != null)
        }

        val totalPosts = phone.link.posts.get()
        assertTrue("posts=$totalPosts", totalPosts > firstPosts)
        assertEquals(1, phone.link.clientMessageIds.distinct().size)
        assertEquals(1, phone.turns())
        assertEquals(null, phone.conversation.state.value.errorMessage)
        assertEquals("", phone.conversation.state.value.inputText)
    }
}
