package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.EmptyProjectOutcome
import com.agentflow.mobile.domain.repository.SessionExpiry
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.SocketPolicy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class EmptyProjectRepositoryTest {
    private val server = MockWebServer()

    @Before
    fun startServer() = server.start()

    @After
    fun stopServer() = server.shutdown()

    private suspend fun create(scope: MobileScope = MobileScope.MOBILE_STANDARD, name: String = "봄 모집"): EmptyProjectOutcome {
        val hosts = FakeHostRepository()
        val host: HostProfile = requireNotNull(hosts.activeProfile.value).copy(
            baseUrl = server.url("/").toString().trimEnd('/'),
            scope = scope.wire,
        )
        hosts.activeProfile.value = host
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, "tok-1", host.id, host.pairedAtEpochMs) }
        val json = NetworkModule.provideJson()
        val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        return EmptyProjectRepositoryImpl(
            hosts,
            registry,
            NetworkModule.provideEmptyProjectApi(retrofit),
            NetworkModule.provideBotParityApi(retrofit),
            SessionExpiry(),
            json,
        ).create(host, name)
    }

    private fun reply(status: Int, body: String) {
        server.enqueue(MockResponse().setResponseCode(status).setBody(body))
    }

    @Test
    fun onlyTheNameIsSentAndTheNewProjectIsFoundInTheList() = runTest {
        reply(200, """{"code":0,"stdout":"","stderr":"","timedOut":false,"registration":{"project":{"id":"p-new","path":"/p"}}}""")
        reply(200, """{"projects":[{"id":"p-new","path":"/p","name":"봄 모집"}]}""")

        assertEquals(EmptyProjectOutcome.Created("p-new"), create())

        val sent = server.takeRequest()
        assertEquals("POST /api/projects/empty", "${sent.method} ${sent.path}")
        assertEquals("""{"name":"봄 모집"}""", sent.body.readUtf8())
        assertEquals("GET /api/snapshot", server.takeRequest().let { "${it.method} ${it.path}" })
    }

    @Test
    fun aRefusalInsideHttp200IsNotASuccess() = runTest {
        reply(200, """{"code":2,"stdout":"","stderr":"af: refused\n","timedOut":false}""")

        assertEquals(EmptyProjectOutcome.Refused("af: refused"), create())
        assertEquals(1, server.requestCount)
    }

    @Test
    fun repliesThatDoNotProveTheResultStayUnconfirmed() = runTest {
        val cases = listOf(
            Triple(504, """{"code":null,"stderr":"af timed out","timedOut":true}""", "af timed out"),
            Triple(200, """{"code":0,"stderr":"","timedOut":true,"registration":{"project":{"id":"p-new"}}}""", null),
            Triple(200, """{"code":0,"stderr":"","timedOut":false}""", null),
            Triple(200, """{"stderr":""}""", null),
            Triple(200, "not json", null),
            Triple(502, "<html>", null),
            Triple(500, """{"error":{"code":"internal","message":"프로젝트를 등록하지 못했어요."}}""", "프로젝트를 등록하지 못했어요."),
        )
        for ((status, body, detail) in cases) {
            reply(status, body)
            assertEquals(body, EmptyProjectOutcome.Unconfirmed(detail), create())
        }
        assertEquals(cases.size, server.requestCount)
    }

    @Test
    fun aProjectMissingFromTheListIsNotOpened() = runTest {
        reply(200, """{"code":0,"stderr":"","timedOut":false,"registration":{"project":{"id":"p-new"}}}""")
        reply(200, """{"projects":[]}""")

        assertTrue(create() is EmptyProjectOutcome.Unconfirmed)
    }

    @Test
    fun everyRefusalShowsAReasonPeopleCanRead() = runTest {
        val serverMessage = "컴퓨터가 알려 준 까닭"
        for ((status, code) in listOf(
            400 to "invalid_project_name",
            400 to "project_folder_unavailable",
            409 to "project_folder_exists",
            502 to "git_init_failed",
            503 to "git_not_found",
            409 to "code_added_later",
        )) {
            reply(status, """{"error":{"code":"$code","message":"$serverMessage"}}""")
            assertEquals(code, EmptyProjectOutcome.Refused(serverMessage), create())
        }
        for ((code, words) in listOf("forbidden" to "권한이 없어요", "project_add_restricted" to "정해진 프로젝트만")) {
            reply(403, """{"error":{"code":"$code","message":"Not permitted"}}""")
            val refused = create() as EmptyProjectOutcome.Refused
            assertTrue(refused.reason, refused.reason.contains(words))
        }
    }

    @Test
    fun aLostReplyIsNeverSentAgain() = runTest {
        server.enqueue(MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST))
        reply(200, """{"code":0,"stderr":"","timedOut":false,"registration":{"project":{"id":"p-new"}}}""")
        reply(200, """{"projects":[{"id":"p-new"}]}""")

        assertEquals(EmptyProjectOutcome.Unconfirmed(null), create())
        assertEquals(1, server.requestCount)
    }

    @Test
    fun aReadonlyPhoneSendsNothingAndLearnsWhy() = runTest {
        val refused = create(MobileScope.MOBILE_READONLY) as EmptyProjectOutcome.Refused

        assertTrue(refused.reason, refused.reason.contains("권한이 없어요"))
        assertEquals(0, server.requestCount)
    }
}
