package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.SecretRequestAnswer
import com.agentflow.mobile.core.model.SecretRequestStatus
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.time.Instant
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test

class SecretRequestRepositoryTest {
    private val server = MockWebServer()
    private val hosts = FakeHostRepository()
    private val value = "plain-value-9f8e"
    private val save = SecretRequestAnswer.Save(mapOf("key" to value))

    @Before
    fun setUp() = server.start()

    @After
    fun tearDown() = server.shutdown()

    private fun host(scope: MobileScope, baseUrl: String = server.url("/").toString().trimEnd('/')) =
        requireNotNull(hosts.activeProfile.value).copy(baseUrl = baseUrl, scope = scope.wire)

    private fun repository(host: HostProfile): SecretRequestRepositoryImpl {
        hosts.activeProfile.value = host
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, "tok", host.id, host.pairedAtEpochMs) }
        val json = NetworkModule.provideJson()
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        return SecretRequestRepositoryImpl(
            hosts,
            registry,
            NetworkModule.provideSecretRequestApi(NetworkModule.provideRetrofit(http, json)),
            SessionExpiry(),
            json,
        )
    }

    private fun request(id: String, status: String = "pending", template: String = "af.secret.request", url: String = "https://a.example/keys") =
        """{"requestId":"$id","sessionId":"s1","projectId":null,"turnId":"t1","clientRequestId":null,"label":"배포 키","reason":"배포에 써요",
            "url":"$url","placeholder":null,"delivery":"secretRef","status":"$status","surfaceId":"x","templateId":"$template","card":[],
            "fields":[{"name":"key","label":"API 키","placeholder":"발급받은 키","secret":true,"optional":false},
                      {"name":"mail","label":"이메일","secret":false,"optional":true}],
            "closeReason":null,"expiresAtMs":1,"createdAt":"2026-12-28T01:02:03+00:00","updatedAt":"x","answeredAt":null}"""

    @Test
    fun onlyHostMadeRequestsAreShownAndTheirFieldsAreKept() = runTest {
        server.enqueue(
            MockResponse().setBody(
                """{"sessionId":"s1","secretRequests":[${request("sr_1")},${request("sr_2", template = "model.made")},
                    ${request("sr_3", status = "someday")},${request("sr_4", status = "timed_out", url = "http://a.example")}]}""",
            ),
        )
        val host = host(MobileScope.MOBILE_STANDARD)
        val loaded = repository(host).list(host, "s1").getOrThrow()

        assertEquals("/api/sessions/s1/secret-requests", server.takeRequest().path)
        assertEquals(listOf("sr_1", "sr_4"), loaded.map { it.requestId })
        val first = loaded.first()
        assertEquals(listOf("key" to true, "mail" to false), first.fields.map { it.name to it.secret })
        assertEquals(listOf(false, true), first.fields.map { it.optional })
        assertEquals("https://a.example/keys", first.url)
        assertEquals(Instant.parse("2026-12-28T01:02:03Z").toEpochMilli(), first.createdAtEpochMs)
        assertEquals(SecretRequestStatus.TIMED_OUT, loaded.last().status)
        assertNull(loaded.last().url)
    }

    @Test
    fun answersUseTheServerShapeAndNeverPrintTheValue() = runTest {
        val host = host(MobileScope.MOBILE_STANDARD)
        val repository = repository(host)
        server.enqueue(MockResponse().setBody("""{"requestId":"sr_1","sessionId":"s1","status":"saved","delivery":"secretRef","answeredAt":"x"}"""))
        server.enqueue(MockResponse().setBody("""{"requestId":"sr_1","sessionId":"s1","status":"declined","delivery":"secretRef","answeredAt":"x"}"""))

        assertEquals(SecretRequestStatus.SAVED, repository.answer(host, "s1", "sr_1", save).getOrThrow())
        val sent = server.takeRequest()
        assertEquals("/api/sessions/s1/secret-requests/sr_1/answer", sent.path)
        assertEquals("""{"answer":{"type":"save","values":{"key":"$value"}}}""", sent.body.readUtf8())
        assertEquals(SecretRequestStatus.DECLINED, repository.answer(host, "s1", "sr_1", SecretRequestAnswer.Decline).getOrThrow())
        assertEquals("""{"answer":{"type":"decline"}}""", server.takeRequest().body.readUtf8())
        assertFalse(value in save.toString())
    }

    @Test
    fun aReadonlyPhoneAndAPlainHttpHostNeverSendTheValue() = runTest {
        val readonly = host(MobileScope.MOBILE_READONLY)
        val refused = repository(readonly).answer(readonly, "s1", "sr_1", save).exceptionOrNull() as ParityFailureException
        assertEquals("readonly_forbidden", refused.code)

        val plain = host(MobileScope.MOBILE_STANDARD, baseUrl = "http://203.0.113.9:4000")
        val insecure = repository(plain).answer(plain, "s1", "sr_1", save).exceptionOrNull() as ParityFailureException
        assertEquals("insecure_transport", insecure.code)
        assertEquals(0, server.requestCount)
    }
}
