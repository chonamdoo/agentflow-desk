package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.HostBinding
import java.util.concurrent.TimeUnit
import okhttp3.Call
import okhttp3.Connection
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DynamicHostInterceptorTest {
    @Test
    fun queuedWorkspaceEditCannotFollowAHostSwitchEvenWhenSwitchingBack() {
        val registry = ActiveHostRegistry()
        registry.update("https://a.test", null)
        val previous = requireNotNull(registry.snapshot()).binding
        val chain = CapturingChain(
            Request.Builder()
                .url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/projects")
                .tag(HostBinding::class.java, previous)
                .build(),
        )
        registry.update("https://b.test", null)
        registry.update("https://a.test", null)
        val result = runCatching { DynamicHostInterceptor(registry).intercept(chain) }
        org.junit.Assert.assertTrue(result.exceptionOrNull() is java.io.IOException)
        assertNull(chain.proceeded)
    }


    @Test
    fun rewritesPlaceholderHostAndInjectsBearerTokenAcrossHostSwitches() {
        val serverA = MockWebServer()
        val serverB = MockWebServer()
        serverA.enqueue(MockResponse().setBody("""{"ok":true}"""))
        serverB.enqueue(MockResponse().setBody("""{"ok":true}"""))
        serverA.start()
        serverB.start()
        try {
            val registry = ActiveHostRegistry()
            val client = OkHttpClient.Builder()
                .addInterceptor(DynamicHostInterceptor(registry))
                .build()

            registry.update(serverA.url("/").toString().trimEnd('/'), "cds_host_a")
            client.newCall(
                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/health").build(),
            ).execute().use { resp ->
                assertEquals(200, resp.code)
            }
            val reqA = serverA.takeRequest()
            assertEquals("/api/health", reqA.path)
            assertEquals("Bearer cds_host_a", reqA.getHeader("Authorization"))

            registry.update(serverB.url("/").toString().trimEnd('/'), "cds_host_b")
            client.newCall(
                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot").build(),
            ).execute().use { resp ->
                assertEquals(200, resp.code)
            }
            val reqB = serverB.takeRequest()
            assertEquals("/api/snapshot", reqB.path)
            assertEquals("Bearer cds_host_b", reqB.getHeader("Authorization"))
        } finally {
            serverA.shutdown()
            serverB.shutdown()
        }
    }

    @Test
    fun doesNotLeakBearerTokenToMismatchedOriginOrOtherHost() {
        val activeServer = MockWebServer()
        val probedServer = MockWebServer()
        probedServer.enqueue(MockResponse().setBody("""{"ok":true}"""))
        activeServer.start()
        probedServer.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(activeServer.url("/").toString().trimEnd('/'), "cds_active_secret")
            val client = OkHttpClient.Builder()
                .addInterceptor(DynamicHostInterceptor(registry))
                .build()

            client.newCall(
                Request.Builder().url(probedServer.url("/api/health")).build(),
            ).execute().use { resp ->
                assertEquals(200, resp.code)
            }

            val probedReq = probedServer.takeRequest()
            assertNull(probedReq.getHeader("Authorization"))
        } finally {
            activeServer.shutdown()
            probedServer.shutdown()
        }
    }

    @Test
    fun neverSendsBearerTokenOverPlaintextHttpToNonLoopbackHost() {
        val registry = ActiveHostRegistry()
        registry.update("http://192.168.1.50:4317", "cds_lan_secret")
        val interceptor = DynamicHostInterceptor(registry)

        val lanChain = CapturingChain(
            Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot").build(),
        )
        interceptor.intercept(lanChain)
        assertEquals("http://192.168.1.50:4317/api/snapshot", lanChain.proceeded?.url.toString())
        assertNull(lanChain.proceeded?.header("Authorization"))

        registry.update("http://100.64.10.20:4317", "cds_cgnat_secret")
        val cgnatChain = CapturingChain(
            Request.Builder().url("http://100.64.10.20:4317/api/bots").build(),
        )
        interceptor.intercept(cgnatChain)
        assertNull(cgnatChain.proceeded?.header("Authorization"))

        val explicitHeaderStrippedChain = CapturingChain(
            Request.Builder()
                .url("http://192.168.1.50:4317/api/bots")
                .header("Authorization", "Bearer cds_explicit_leak")
                .build(),
        )
        interceptor.intercept(explicitHeaderStrippedChain)
        assertNull(explicitHeaderStrippedChain.proceeded?.header("Authorization"))
    }

    @Test
    fun attachesBearerTokenForMatchingHttpsOriginOnly() {
        val registry = ActiveHostRegistry()
        registry.update("https://desk.tail9f.ts.net", "cds_https_secret")
        val interceptor = DynamicHostInterceptor(registry)

        val matchingChain = CapturingChain(
            Request.Builder().url("https://desk.tail9f.ts.net/api/bots").build(),
        )
        interceptor.intercept(matchingChain)
        assertEquals("Bearer cds_https_secret", matchingChain.proceeded?.header("Authorization"))

        val otherHttpsChain = CapturingChain(
            Request.Builder().url("https://attacker.tail9f.ts.net/api/bots").build(),
        )
        interceptor.intercept(otherHttpsChain)
        assertNull(otherHttpsChain.proceeded?.header("Authorization"))

        val differentPortChain = CapturingChain(
            Request.Builder().url("https://desk.tail9f.ts.net:8443/api/bots").build(),
        )
        interceptor.intercept(differentPortChain)
        assertNull(differentPortChain.proceeded?.header("Authorization"))
    }

    @Test
    fun liveSurfaceTicketUnauthorizedDoesNotRevokeHostBearerToken() {
        val registry = ActiveHostRegistry()
        registry.update("https://desk.tail9f.ts.net", "cds_https_secret")
        var revoked = false
        registry.addUnauthorizedListener { revoked = true }
        val interceptor = DynamicHostInterceptor(registry)

        val wsChain = CapturingChain(
            Request.Builder().url("https://desk.tail9f.ts.net/ws/live-surface?surfaceId=s-1&ticket=lst_1").build(),
            responseCode = 401,
        )
        interceptor.intercept(wsChain)
        assertFalse(revoked)
        assertFalse(registry.snapshot()!!.isRevoked)

        val apiChain = CapturingChain(
            Request.Builder().url("https://desk.tail9f.ts.net/api/bots").build(),
            responseCode = 401,
        )
        interceptor.intercept(apiChain)
        assertTrue(revoked)
        assertTrue(registry.snapshot()!!.isRevoked)
    }

    private class CapturingChain(
        private val initialRequest: Request,
        private val responseCode: Int = 200,
    ) : Interceptor.Chain {
        var proceeded: Request? = null

        override fun request(): Request = initialRequest

        override fun proceed(request: Request): Response {
            proceeded = request
            return Response.Builder()
                .request(request)
                .protocol(Protocol.HTTP_1_1)
                .code(responseCode)
                .message(if (responseCode == 401) "Unauthorized" else "OK")
                .body("{}".toResponseBody())
                .build()
        }

        override fun connection(): Connection? = null
        override fun call(): Call = OkHttpClient().newCall(initialRequest)
        override fun connectTimeoutMillis(): Int = 1000
        override fun withConnectTimeout(timeout: Int, unit: TimeUnit): Interceptor.Chain = this
        override fun readTimeoutMillis(): Int = 1000
        override fun withReadTimeout(timeout: Int, unit: TimeUnit): Interceptor.Chain = this
        override fun writeTimeoutMillis(): Int = 1000
        override fun withWriteTimeout(timeout: Int, unit: TimeUnit): Interceptor.Chain = this
    }
}
