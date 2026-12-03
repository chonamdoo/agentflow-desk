package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.network.api.OneShotJsonRequestBody
import com.agentflow.mobile.core.network.di.NetworkModule
import java.io.BufferedReader
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UnauthenticatedPairingClientTest {

    @Test
    fun pairingEndpointsSendConnectionCloseAndDisableRetryOnOneShotExchange() {
        val observedConnections = CopyOnWriteArrayList<Pair<String, String?>>()
        val server = ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
        val worker = Thread {
            repeat(2) {
                server.accept().use { socket ->
                    val reader = BufferedReader(InputStreamReader(socket.getInputStream()))
                    val requestLine = reader.readLine() ?: return@use
                    val path = requestLine.split(" ").getOrNull(1).orEmpty()
                    var connectionHeader: String? = null
                    var contentLength = 0
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                        val idx = line.indexOf(':')
                        if (idx > 0) {
                            val name = line.substring(0, idx).trim()
                            val value = line.substring(idx + 1).trim()
                            if (name.equals("Connection", ignoreCase = true)) {
                                connectionHeader = value
                            } else if (name.equals("Content-Length", ignoreCase = true)) {
                                contentLength = value.toIntOrNull() ?: 0
                            }
                        }
                    }
                    if (contentLength > 0) {
                        val buf = CharArray(contentLength)
                        var read = 0
                        while (read < contentLength) {
                            val n = reader.read(buf, read, contentLength - read)
                            if (n < 0) break
                            read += n
                        }
                    }
                    observedConnections += path to connectionHeader
                    val body = if (path == "/.well-known/afdesk/environment") {
                        """{"ok":true,"environmentId":"env-test-1"}"""
                    } else {
                        """{"sessionId":"s-1","sessionToken":"cds_tok","scope":"mobile:standard","hostId":"env-test-1"}"""
                    }
                    val bodyBytes = body.toByteArray(Charsets.UTF_8)
                    val response = buildString {
                        append("HTTP/1.1 200 OK\r\n")
                        append("Content-Type: application/json\r\n")
                        append("Content-Length: ${bodyBytes.size}\r\n")
                        append("Connection: close\r\n\r\n")
                    }.toByteArray(Charsets.UTF_8) + bodyBytes
                    socket.getOutputStream().write(response)
                    socket.getOutputStream().flush()
                }
            }
        }.apply { isDaemon = true; start() }

        try {
            val client = NetworkModule.provideUnauthenticatedOkHttpClient()
            assertFalse(client.retryOnConnectionFailure)
            val api = NetworkModule.provideUnauthenticatedApiService(client, NetworkModule.provideJson())
            val base = "http://127.0.0.1:${server.localPort}"

            runBlocking {
                val envResp = api.getEnvironmentInfo("$base/.well-known/afdesk/environment")
                assertTrue(envResp.isSuccessful)
                assertEquals("env-test-1", envResp.body()?.environmentId)

                val exResp = api.exchangePairingCode(
                    fullUrl = "$base/api/auth/pair/exchange",
                    request = OneShotJsonRequestBody(
                        """{"code":"afp_test","deviceLabel":"Pixel","env":"env-test-1"}""".toByteArray(),
                    ),
                )
                assertTrue(exResp.isSuccessful)
                assertEquals("cds_tok", exResp.body()?.sessionToken)
            }

            worker.join(3000)
            assertEquals(
                listOf(
                    "/.well-known/afdesk/environment" to "close",
                    "/api/auth/pair/exchange" to "close",
                ),
                observedConnections.map { (p, h) -> p to h?.lowercase() },
            )
            assertEquals(0, client.connectionPool.idleConnectionCount())
        } finally {
            server.close()
        }
    }
}
