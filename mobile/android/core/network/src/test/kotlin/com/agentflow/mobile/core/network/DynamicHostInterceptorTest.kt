package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Test

class DynamicHostInterceptorTest {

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
}
