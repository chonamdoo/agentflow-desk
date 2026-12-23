package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class FolderRefusalReasonTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val server = MockWebServer()
    private val hosts = FakeHostRepository()

    @Before
    fun start() = server.start()

    @After
    fun stop() = server.shutdown()

    private fun refusal(status: Int, body: String): String? = runBlocking {
        val host = requireNotNull(hosts.activeProfile.value)
            .copy(pairedAtEpochMs = 10L, baseUrl = server.url("/").toString().trimEnd('/'))
        hosts.activeProfile.value = host
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, null, host.id, host.pairedAtEpochMs) }
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
        val notes = WorkspaceNotes(folder.root, { it }, { it })
        server.enqueue(MockResponse().setResponseCode(status).setBody(body))
        WorkspaceRepository(hosts, registry, api, SessionExpiry()) { notes }
            .edit(host, WorkspaceEdit.Add("책방", "/private/shop")).exceptionOrNull()?.message
    }

    @Test
    fun theServersOwnReasonIsShown() {
        val reason = "허용된 폴더 밖이라 추가할 수 없습니다. 컴퓨터의 설정에서 폴더를 허용해 주세요."
        assertEquals(reason, refusal(403, """{"error":{"code":"brand_new_refusal","message":"$reason"}}"""))
        assertEquals("/api/projects", server.takeRequest().path)
        assertEquals(1, server.requestCount)
    }

    @Test
    fun aRefusalWithoutAReasonKeepsTheUsualWords() {
        listOf("", "{}", "not json", """{"error":{"code":"brand_new_refusal","message":" "}}""").forEach { body ->
            assertEquals("이 기기에는 권한이 없습니다.", refusal(403, body))
        }
    }

    @Test
    fun otherFailuresKeepTheirWords() {
        val body = """{"error":{"code":"conflict","message":"이미 있는 폴더입니다."}}"""
        assertEquals("항목이 바뀌었습니다. 목록을 새로 고치세요.", refusal(409, body))
        assertEquals("요청을 처리하지 못했습니다 (HTTP 500).", refusal(500, body))
    }
}
