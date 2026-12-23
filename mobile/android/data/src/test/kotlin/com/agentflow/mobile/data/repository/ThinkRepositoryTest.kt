package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.api.ThinkNetworkModule
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.ThinkStart
import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import okhttp3.mockwebserver.SocketPolicy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test

class ThinkRepositoryTest {
    private val server = MockWebServer()
    private val hosts = FakeHostRepository()
    private val registry = ActiveHostRegistry()
    private lateinit var repository: ThinkRepositoryImpl

    @Before
    fun setUp() {
        server.start()
        val current = requireNotNull(hosts.activeProfile.value).copy(
            baseUrl = server.url("/").toString().trimEnd('/'),
            scope = "mobile:standard",
            pairedAtEpochMs = 10L,
        )
        hosts.activeProfile.value = current
        registry.update(current.baseUrl, null, current.id, current.pairedAtEpochMs)
        val json = NetworkModule.provideJson()
        val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        repository = ThinkRepositoryImpl(hosts, registry, ThinkNetworkModule.provideThinkApi(retrofit), SessionExpiry(), json)
    }

    @After
    fun tearDown() {
        server.shutdown()
    }

    private fun start() = runBlocking { repository.start(requireNotNull(hosts.activeProfile.value), "메모 글") }

    @Test
    fun theMemoIsSentWithTheValuesTheWebUses() {
        server.enqueue(MockResponse().setResponseCode(201).setBody("""{"status":"started","sessionId":"s1","session":{"id":"s1"}}"""))

        assertEquals(ThinkStart.Started("s1"), start())

        val request = server.takeRequest()
        assertEquals("POST /api/sessions", "${request.method} ${request.path}")
        assertEquals(
            """{"role":"agent","sessionMode":"ideation","lens":"free_brainstorm","input":{"text":"메모 글"}}""",
            request.body.readUtf8(),
        )
    }

    @Test
    fun aRefusalCarriesTheReasonAndALostAnswerIsNotARefusal() {
        server.enqueue(MockResponse().setResponseCode(403).setBody("""{"error":{"code":"forbidden","message":"이 기기에는 권한이 없습니다."}}"""))
        server.enqueue(MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST))

        assertEquals(ThinkStart.Refused("이 기기에는 권한이 없습니다."), start())
        assertEquals(ThinkStart.NoAnswer, start())
        assertEquals(2, server.requestCount)
    }

    @Test
    fun aServerFailureMayHaveStartedTheConversationSoItIsNotARefusal() {
        server.enqueue(MockResponse().setResponseCode(500).setBody("""{"error":{"code":"internal","message":"첫 턴을 저장하지 못했습니다."}}"""))
        server.enqueue(MockResponse().setResponseCode(502).setBody("<html>Bad Gateway</html>"))
        server.enqueue(MockResponse().setResponseCode(504))

        assertEquals(ThinkStart.NoAnswer, start())
        assertEquals(ThinkStart.NoAnswer, start())
        assertEquals(ThinkStart.NoAnswer, start())
        assertEquals(3, server.requestCount)
    }

    @Test
    fun anAnswerThatArrivesAfterTheComputerChangedIsNotOpened() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val other = requireNotNull(hosts.activeProfile.value).copy(id = "pair-other", pairedAtEpochMs = 20L)
                registry.update(other.baseUrl, null, other.id, other.pairedAtEpochMs)
                hosts.activeProfile.value = other
                return MockResponse().setResponseCode(201).setBody("""{"status":"started","sessionId":"s1","session":{"id":"s1"}}""")
            }
        }

        assertEquals(ThinkStart.NoAnswer, start())
        assertEquals(1, server.requestCount)
    }

    @Test
    fun aViewOnlyPhoneSendsNothing() {
        hosts.activeProfile.value = requireNotNull(hosts.activeProfile.value).copy(scope = "mobile:readonly")

        assertEquals(ThinkStart.Refused("보기만 권한에서는 변경할 수 없습니다."), start())
        assertEquals(0, server.requestCount)
    }
}
