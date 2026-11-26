package com.agentflow.mobile.core.agui

import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class AgUiSseClientTest {

    @Test
    fun streamsEventsFromMockSseEndpointAndSendsBearerHeader() = runTest {
        val server = MockWebServer()
        val ssePayload = buildString {
            append(": keepalive\n\n")
            append("event: STATE_SNAPSHOT\n")
            append("""data: {"type":"STATE_SNAPSHOT","snapshot":{"bot":{"state":"WORKING"}},"timestamp":10}""")
            append("\n\n")
            append("event: RUN_FINISHED\n")
            append("""data: {"type":"RUN_FINISHED","threadId":"bot-42","runId":"run-9","outcome":"success","timestamp":11}""")
            append("\n\n")
        }
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream; charset=utf-8")
                .setBody(ssePayload),
        )
        server.start()
        try {
            val client = AgUiSseClient(
                httpClient = OkHttpClient(),
                reconnectPolicy = AgUiReconnectPolicy(initialDelayMs = 10L, maxDelayMs = 20L, maxRetries = 0),
            )
            val signals = client.streamBot(
                baseUrl = server.url("/").toString().trimEnd('/'),
                botId = "bot-42",
                bearerToken = "tok_test_99",
                once = true,
            ).toList()

            val recorded = server.takeRequest()
            assertEquals("/api/ag-ui/bots/bot-42/stream?once=1", recorded.path)
            assertEquals("Bearer tok_test_99", recorded.getHeader("Authorization"))

            val events = signals.filterIsInstance<AgUiStreamSignal.EventReceived>().map { it.event }
            assertEquals(2, events.size)
            assertTrue(events[0] is AgUiEvent.StateSnapshot)
            assertTrue(events[1] is AgUiEvent.RunFinished)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun encodesBotIdSlashAndRunIdQueryAndRejectsInvalidTemplates() {
        val client = AgUiSseClient(httpClient = OkHttpClient())
        val encodedUrl = client.buildStreamUrl(
            baseUrl = "https://desk.tail9f.ts.net",
            botId = "org/bot/42",
            runId = "run&injected=1",
            once = true,
            template = "/api/ag-ui/bots/{botId}/stream",
        )
        assertEquals(
            "https://desk.tail9f.ts.net/api/ag-ui/bots/org%2Fbot%2F42/stream?runId=run%26injected%3D1&once=1",
            encodedUrl,
        )

        assertThrows(IllegalArgumentException::class.java) {
            client.buildStreamUrl(
                baseUrl = "https://desk.tail9f.ts.net",
                botId = "bot-1",
                runId = null,
                once = false,
                template = "/api/ag-ui/../secrets",
            )
        }
        assertThrows(IllegalArgumentException::class.java) {
            client.buildStreamUrl(
                baseUrl = "https://desk.tail9f.ts.net",
                botId = "bot-1",
                runId = null,
                once = false,
                template = "https://evil.example/api/ag-ui/bots/{botId}/stream",
            )
        }
    }

    @Test
    fun enforcesFourMibSseFrameSizeCapAndClosesCleanly() = runTest {
        val server = MockWebServer()
        val oversized = "x".repeat(AgUiSseClient.MAX_SSE_FRAME_BYTES + 128)
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream; charset=utf-8")
                .setBody("data: $oversized\n\n"),
        )
        server.start()
        try {
            val client = AgUiSseClient(
                httpClient = OkHttpClient(),
                reconnectPolicy = AgUiReconnectPolicy(initialDelayMs = 10L, maxDelayMs = 20L, maxRetries = 0),
            )
            val signals = client.streamBot(
                baseUrl = server.url("/").toString().trimEnd('/'),
                botId = "bot-big",
                bearerToken = "tok_test_99",
                once = false,
            ).toList()

            val errors = signals.filterIsInstance<AgUiStreamSignal.StreamError>()
            assertEquals(1, errors.size)
            assertFalse(errors[0].willRetry)
            assertTrue(errors[0].message.contains("byte limit"))
            assertEquals(
                AgUiConnectionStatus.FAILED,
                signals.filterIsInstance<AgUiStreamSignal.ConnectionChanged>().last().status,
            )
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun refusesPlaintextBearerToRemoteNonLoopbackHost() = runTest {
        val client = AgUiSseClient(httpClient = OkHttpClient())
        val signals = client.streamBot(
            baseUrl = "http://192.168.1.50:4317",
            botId = "bot-1",
            bearerToken = "cds_secret",
            once = true,
        ).toList()

        val errors = signals.filterIsInstance<AgUiStreamSignal.StreamError>()
        assertEquals(1, errors.size)
        assertFalse(errors[0].willRetry)
        assertEquals(
            AgUiConnectionStatus.FAILED,
            signals.filterIsInstance<AgUiStreamSignal.ConnectionChanged>().last().status,
        )
    }

    @Test
    fun backsOffAndFailsOnRepeatedQuickCleanEofInsteadOfLoopingForever() = runTest {
        val server = MockWebServer()
        repeat(4) {
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "text/event-stream; charset=utf-8")
                    .setBody(""),
            )
        }
        server.start()
        try {
            var nowMs = 1_000L
            val recordedDelays = mutableListOf<Long>()
            val client = AgUiSseClient(
                httpClient = OkHttpClient(),
                reconnectPolicy = AgUiReconnectPolicy(
                    initialDelayMs = 100L,
                    maxDelayMs = 1_000L,
                    maxRetries = 3,
                    quickEofThresholdMs = 5_000L,
                ),
                clockMs = {
                    nowMs += 10L
                    nowMs
                },
                delayFn = { ms -> recordedDelays += ms },
            )

            val signals = client.streamBot(
                baseUrl = server.url("/").toString().trimEnd('/'),
                botId = "bot-eof",
                bearerToken = "tok_test_99",
                once = false,
            ).toList()

            assertEquals(4, server.requestCount)
            assertEquals(listOf(100L, 200L, 400L), recordedDelays)
            val errors = signals.filterIsInstance<AgUiStreamSignal.StreamError>()
            assertEquals(1, errors.size)
            assertFalse(errors.single().willRetry)
            assertEquals(
                AgUiConnectionStatus.FAILED,
                signals.filterIsInstance<AgUiStreamSignal.ConnectionChanged>().last().status,
            )
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun resetsQuickEofCounterAfterHealthyLongLivedStream() = runTest {
        val server = MockWebServer()
        val healthyPayload = """event: STATE_SNAPSHOT
data: {"type":"STATE_SNAPSHOT","snapshot":{"bot":{"state":"WORKING"}},"timestamp":10}

"""
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream; charset=utf-8")
                .setBody(healthyPayload),
        )
        repeat(3) {
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "text/event-stream; charset=utf-8")
                    .setBody(""),
            )
        }
        server.start()
        try {
            var clockCall = 0
            val timestamps = listOf(1_000L, 7_500L, 8_000L, 8_010L, 9_000L, 9_010L, 10_000L, 10_010L)
            val recordedDelays = mutableListOf<Long>()
            val client = AgUiSseClient(
                httpClient = OkHttpClient(),
                reconnectPolicy = AgUiReconnectPolicy(
                    initialDelayMs = 100L,
                    maxDelayMs = 1_000L,
                    maxRetries = 2,
                    quickEofThresholdMs = 5_000L,
                ),
                clockMs = { timestamps.getOrElse(clockCall++) { 10_050L } },
                delayFn = { ms -> recordedDelays += ms },
            )

            val signals = client.streamBot(
                baseUrl = server.url("/").toString().trimEnd('/'),
                botId = "bot-healthy-then-eof",
                bearerToken = "tok_test_99",
                once = false,
            ).toList()

            assertEquals(4, server.requestCount)
            assertEquals(listOf(100L, 100L, 200L), recordedDelays)
            assertEquals(
                AgUiConnectionStatus.FAILED,
                signals.filterIsInstance<AgUiStreamSignal.ConnectionChanged>().last().status,
            )
        } finally {
            server.shutdown()
        }
    }
}
