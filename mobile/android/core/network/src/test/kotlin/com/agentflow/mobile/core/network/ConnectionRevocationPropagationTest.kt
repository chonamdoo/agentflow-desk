package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ConnectionRevocationPropagationTest {

    @Test
    fun dynamicHostInterceptorPropagates401ForCurrentEndpointAndInvalidatesPool() {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}"""))
            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            val invalidations = AtomicInteger(0)
            val unauthorized = mutableListOf<ActiveHostEndpoint>()
            registry.addInvalidationListener { invalidations.incrementAndGet() }
            registry.addUnauthorizedListener { unauthorized += it }
            registry.update(baseUrl, "cds_revoked_token")
            val invalidationsBefore401 = invalidations.get()

            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            client.newCall(
                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/rooms").build(),
            ).execute().use { response ->
                assertEquals(401, response.code)
            }

            assertEquals(1, unauthorized.size)
            assertEquals("cds_revoked_token", unauthorized.single().bearerToken)
            assertTrue(invalidations.get() > invalidationsBefore401)
        }
    }

    @Test
    fun dynamicHostInterceptorIgnoresStale401AfterRepairWithNewToken() {
        val requestEntered = CountDownLatch(1)
        val allowResponse = CountDownLatch(1)
        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    requestEntered.countDown()
                    allowResponse.await(5, TimeUnit.SECONDS)
                    return MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}""")
                }
            }
            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            val unauthorized = mutableListOf<ActiveHostEndpoint>()
            registry.addUnauthorizedListener { unauthorized += it }
            registry.update(baseUrl, "cds_old_token")

            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val callThread = Thread {
                client.newCall(
                    Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot").build(),
                ).execute().use { response ->
                    assertEquals(401, response.code)
                }
            }
            callThread.start()
            assertTrue(requestEntered.await(5, TimeUnit.SECONDS))

            registry.update(baseUrl, "cds_new_repaired_token")
            allowResponse.countDown()
            callThread.join(5_000)

            assertTrue(unauthorized.isEmpty())
            assertEquals("cds_new_repaired_token", registry.snapshot()?.bearerToken)
        }
    }

    @Test
    fun deskRealtimeClientStopsReconnectingOn401HandshakeAndInvokesOnUnauthorized() = runBlocking {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}"""))
            val baseUrl = server.url("/").toString().trimEnd('/')
            val unauthorizedCount = AtomicInteger(0)
            val client = DeskRealtimeClient(
                httpClient = OkHttpClient(),
                initialReconnectDelayMs = 20L,
                maxReconnectDelayMs = 50L,
            )

            val events = withTimeout(5_000) {
                client.observeEvents(
                    baseUrl = baseUrl,
                    bearerToken = "cds_revoked",
                    onUnauthorized = { unauthorizedCount.incrementAndGet() },
                ).toList()
            }

            assertTrue(events.isEmpty())
            assertEquals(1, unauthorizedCount.get())
            assertEquals(1, server.requestCount)
        }
    }

    @Test
    fun deskRealtimeClientStopsReconnectingOn4401AuthRevokedCloseFrame() = runBlocking {
        MockWebServer().use { server ->
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            webSocket.send("""{"type":"hello","seq":1}""")
                            webSocket.close(4401, "device_revoked")
                        }
                    },
                ),
            )
            val baseUrl = server.url("/").toString().trimEnd('/')
            val unauthorizedCount = AtomicInteger(0)
            val client = DeskRealtimeClient(
                httpClient = OkHttpClient(),
                initialReconnectDelayMs = 20L,
                maxReconnectDelayMs = 50L,
            )

            val events = withTimeout(5_000) {
                async {
                    client.observeEvents(
                        baseUrl = baseUrl,
                        bearerToken = "cds_revoked",
                        onUnauthorized = { unauthorizedCount.incrementAndGet() },
                    ).toList()
                }.await()
            }

            assertTrue(events.none { it is DeskRealtimeEvent.Reconnected })
            assertEquals(1, unauthorizedCount.get())
            assertEquals(1, server.requestCount)
        }
    }

    @Test
    fun activeHostRegistryPreservesBindingWhenEndpointUnchangedAndReplacesWhenTokenChanges() {
        val registry = ActiveHostRegistry()
        val invalidations = AtomicInteger(0)
        registry.addInvalidationListener { invalidations.incrementAndGet() }

        registry.update("http://127.0.0.1:19129", "cds_tok_1", hostId = "h1", pairedAtEpochMs = 100L)
        val first = requireNotNull(registry.snapshot())
        assertEquals(1, invalidations.get())

        registry.update("http://127.0.0.1:19129", "cds_tok_1", hostId = "h1", pairedAtEpochMs = 100L)
        val same = requireNotNull(registry.snapshot())
        assertTrue(first === same)
        assertTrue(first.binding === same.binding)
        assertEquals(1, invalidations.get())

        registry.update("http://127.0.0.1:19129", "cds_tok_2", hostId = "h1", pairedAtEpochMs = 200L)
        val replaced = requireNotNull(registry.snapshot())
        assertTrue(first !== replaced)
        assertTrue(first.binding !== replaced.binding)
        assertEquals(2, invalidations.get())
    }

    @Test
    fun dynamicHostInterceptorFailClosesSubsequentRequestsAfter401WithoutHittingServer() {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}"""))
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"ok":true}"""))
            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            registry.update(baseUrl, "cds_revoked_token", hostId = "h1", pairedAtEpochMs = 100L)
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))

            client.newCall(
                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot").build(),
            ).execute().use { first ->
                assertEquals(401, first.code)
            }
            assertEquals(1, server.requestCount)
            assertTrue(requireNotNull(registry.snapshot()).isRevoked)

            client.newCall(
                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/bots/estop").build(),
            ).execute().use { blocked ->
                assertEquals(401, blocked.code)
            }
            assertEquals(1, server.requestCount)

            registry.update(baseUrl, "cds_repaired_token", hostId = "h1", pairedAtEpochMs = 200L)
            client.newCall(
                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot").build(),
            ).execute().use { recovered ->
                assertEquals(200, recovered.code)
            }
            assertEquals(2, server.requestCount)
        }
    }

    @Test
    fun republishingRevokedSessionPreservesRevokedStateBindingAndFailClosedBlocking() {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}"""))
            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            val invalidations = AtomicInteger(0)
            val unauthorizedCalls = AtomicInteger(0)
            registry.addInvalidationListener { invalidations.incrementAndGet() }
            registry.addUnauthorizedListener { unauthorizedCalls.incrementAndGet() }

            registry.update(baseUrl, "cds_revoked_token", hostId = "h1", pairedAtEpochMs = 100L)
            val revokedEndpoint = requireNotNull(registry.snapshot())
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))

            client.newCall(
                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot").build(),
            ).execute().use { first ->
                assertEquals(401, first.code)
            }
            assertEquals(1, server.requestCount)
            assertTrue(revokedEndpoint.isRevoked)
            assertEquals(1, unauthorizedCalls.get())
            val invalidationsAfterRevoke = invalidations.get()

            registry.notifyUnauthorized(revokedEndpoint)
            assertEquals(1, unauthorizedCalls.get())
            assertEquals(invalidationsAfterRevoke, invalidations.get())

            registry.update(baseUrl, "cds_revoked_token", hostId = "h1", pairedAtEpochMs = 100L)
            val afterRepublish = requireNotNull(registry.snapshot())
            assertTrue(afterRepublish === revokedEndpoint)
            assertTrue(afterRepublish.binding === revokedEndpoint.binding)
            assertTrue(afterRepublish.isRevoked)
            assertEquals(invalidationsAfterRevoke, invalidations.get())

            client.newCall(
                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/rooms").build(),
            ).execute().use { blocked ->
                assertEquals(401, blocked.code)
                assertTrue(blocked.body?.string().orEmpty().contains("session_revoked"))
            }
            assertEquals(1, server.requestCount)
        }
    }

    @Test
    fun switchingAwayAndBackToExpiredHostPreservesRevokedFailClosedState() {
        MockWebServer().use { server1 ->
            MockWebServer().use { server2 ->
                server1.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}"""))
                server2.enqueue(MockResponse().setResponseCode(200).setBody("""{"ok":true}"""))
                val baseUrl1 = server1.url("/").toString().trimEnd('/')
                val baseUrl2 = server2.url("/").toString().trimEnd('/')
                val registry = ActiveHostRegistry()
                val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))

                registry.update(baseUrl1, "cds_h1_tok", hostId = "h1", pairedAtEpochMs = 100L)
                client.newCall(
                    Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot").build(),
                ).execute().use { resp ->
                    assertEquals(401, resp.code)
                }
                assertEquals(1, server1.requestCount)
                assertTrue(requireNotNull(registry.snapshot()).isRevoked)

                registry.update(baseUrl2, "cds_h2_tok", hostId = "h2", pairedAtEpochMs = 200L, initiallyRevoked = false)
                assertTrue(!requireNotNull(registry.snapshot()).isRevoked)
                client.newCall(
                    Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot").build(),
                ).execute().use { resp ->
                    assertEquals(200, resp.code)
                }
                assertEquals(1, server2.requestCount)

                registry.update(baseUrl1, "cds_h1_tok", hostId = "h1", pairedAtEpochMs = 100L, initiallyRevoked = true)
                assertTrue(requireNotNull(registry.snapshot()).isRevoked)
                client.newCall(
                    Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/rooms").build(),
                ).execute().use { blocked ->
                    assertEquals(401, blocked.code)
                    assertTrue(blocked.body?.string().orEmpty().contains("session_revoked"))
                }
                assertEquals(1, server1.requestCount)
            }
        }
    }
}
