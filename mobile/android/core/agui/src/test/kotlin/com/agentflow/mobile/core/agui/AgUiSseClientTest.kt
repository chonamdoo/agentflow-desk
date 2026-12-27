package com.agentflow.mobile.core.agui

import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import kotlinx.coroutines.flow.take
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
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
    fun genUiFramesOfAnotherBotAreNotDispatched() = runTest {
        fun card(messageId: String, botId: String) =
            """{"type":"ACTIVITY_SNAPSHOT","messageId":"$messageId",$botId"activityType":"genui","content":{"blockId":"gen_1"},"timestamp":10}"""
        val frames = listOf(
            card("genui:own", "\"botId\":\"bot-42\","),
            card("genui:foreign", "\"botId\":\"bot-7\","),
            card("genui:implicit", ""),
        )
        val server = MockWebServer()
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream; charset=utf-8")
                .setBody(frames.joinToString("") { "data: $it\n\n" }),
        )
        server.start()
        try {
            val signals = AgUiSseClient(httpClient = OkHttpClient()).streamBot(
                baseUrl = server.url("/").toString().trimEnd('/'),
                botId = "bot-42",
                bearerToken = null,
                once = true,
            ).toList()

            val snapshots = signals.filterIsInstance<AgUiStreamSignal.EventReceived>().map { it.event as AgUiEvent.ActivitySnapshot }
            assertEquals(listOf("genui:own", "genui:implicit"), snapshots.map { it.messageId })
            assertEquals(listOf("bot-42", "bot-42"), snapshots.map { it.botId })
            assertEquals(1, signals.filterIsInstance<AgUiStreamSignal.StreamError>().size)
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
                jitterRandom = { 0.5 },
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
                jitterRandom = { 0.5 },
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

    @Test
    fun sendsLastEventIdHeaderOnReconnectAfterReceivingSseIdFrame() = runTest {
        val server = MockWebServer()
        val firstPayload = buildString {
            append("id: evt-17\n")
            append("event: STATE_SNAPSHOT\n")
            append("""data: {"type":"STATE_SNAPSHOT","snapshot":{"bot":{"state":"WORKING"}},"timestamp":10}""")
            append("\n\n")
        }
        val secondPayload = buildString {
            append("id: evt-18\n")
            append("event: RUN_FINISHED\n")
            append("""data: {"type":"RUN_FINISHED","threadId":"bot-42","runId":"run-9","outcome":"success","timestamp":11}""")
            append("\n\n")
        }
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream; charset=utf-8")
                .setBody(firstPayload),
        )
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream; charset=utf-8")
                .setBody(secondPayload),
        )
        server.enqueue(MockResponse().setResponseCode(404))
        server.start()
        try {
            var nowMs = 1_000L
            val client = AgUiSseClient(
                httpClient = OkHttpClient(),
                reconnectPolicy = AgUiReconnectPolicy(initialDelayMs = 10L, maxDelayMs = 20L, maxRetries = 2),
                clockMs = {
                    nowMs += 6_000L
                    nowMs
                },
                delayFn = {},
            )

            val signals = client.streamBot(
                baseUrl = server.url("/").toString().trimEnd('/'),
                botId = "bot-42",
                bearerToken = "tok_test_99",
                once = false,
            ).toList()

            assertEquals(3, server.requestCount)
            val req1 = server.takeRequest()
            val req2 = server.takeRequest()
            val req3 = server.takeRequest()
            assertNull(req1.getHeader("Last-Event-ID"))
            assertEquals("evt-17", req2.getHeader("Last-Event-ID"))
            assertEquals("evt-18", req3.getHeader("Last-Event-ID"))
            assertEquals(2, signals.filterIsInstance<AgUiStreamSignal.EventReceived>().size)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun honorsRetryAfterSecondsAndHttpDateOn429And503WithoutBurningRetryLimit() = runTest {
        val server = MockWebServer()
        val baseEpochMs = 1_750_000_000_000L
        val retryHttpDate = DateTimeFormatter.RFC_1123_DATE_TIME.format(
            Instant.ofEpochMilli(baseEpochMs + 5_000L).atOffset(ZoneOffset.UTC),
        )
        server.enqueue(
            MockResponse()
                .setResponseCode(429)
                .setHeader("Retry-After", "3"),
        )
        server.enqueue(
            MockResponse()
                .setResponseCode(503)
                .setHeader("Retry-After", retryHttpDate),
        )
        server.enqueue(
            MockResponse()
                .setResponseCode(429)
                .setHeader("Retry-After", "999"),
        )
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream; charset=utf-8")
                .setBody(
                    """id: evt-1
event: STATE_SNAPSHOT
data: {"type":"STATE_SNAPSHOT","snapshot":{"bot":{"state":"IDLE"}},"timestamp":12}

""",
                ),
        )
        server.enqueue(MockResponse().setResponseCode(404))
        server.start()
        try {
            val recordedDelays = mutableListOf<Long>()
            val client = AgUiSseClient(
                httpClient = OkHttpClient(),
                reconnectPolicy = AgUiReconnectPolicy(
                    initialDelayMs = 100L,
                    maxDelayMs = 1_000L,
                    maxRetries = 1,
                ),
                clockMs = { baseEpochMs },
                delayFn = { ms -> recordedDelays += ms },
                jitterRandom = { 0.5 },
            )

            val signals = client.streamBot(
                baseUrl = server.url("/").toString().trimEnd('/'),
                botId = "bot-retry",
                bearerToken = "tok_test_99",
                once = false,
            ).take(12).toList()

            assertEquals(listOf(3_000L, 5_000L, AgUiSseClient.MAX_RETRY_AFTER_MS), recordedDelays.take(3))
            assertTrue(signals.filterIsInstance<AgUiStreamSignal.EventReceived>().isNotEmpty())
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun capsPersistentZeroRetryAfterLoopAndAppliesGrowingBackoffFloor() = runTest {
        val server = MockWebServer()
        repeat(6) {
            server.enqueue(
                MockResponse()
                    .setResponseCode(429)
                    .setHeader("Retry-After", "0"),
            )
        }
        server.start()
        try {
            val recordedDelays = mutableListOf<Long>()
            val client = AgUiSseClient(
                httpClient = OkHttpClient(),
                reconnectPolicy = AgUiReconnectPolicy(
                    initialDelayMs = 100L,
                    maxDelayMs = 1_000L,
                    maxRetries = 1,
                ),
                clockMs = { 1_750_000_000_000L },
                delayFn = { ms -> recordedDelays += ms },
                jitterRandom = { 0.5 },
            )

            val signals = client.streamBot(
                baseUrl = server.url("/").toString().trimEnd('/'),
                botId = "bot-429-loop",
                bearerToken = "tok_test_99",
                once = false,
            ).toList()

            assertEquals(5, server.requestCount)
            assertEquals(listOf(100L, 200L, 400L, 800L), recordedDelays)
            val errors = signals.filterIsInstance<AgUiStreamSignal.StreamError>()
            assertEquals(5, errors.size)
            assertFalse(errors.last().willRetry)
            assertEquals(
                AgUiConnectionStatus.FAILED,
                signals.filterIsInstance<AgUiStreamSignal.ConnectionChanged>().last().status,
            )
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun discardsIncompleteSseFrameAndIdOnEofWithoutTrailingBlankLine() = runTest {
        val server = MockWebServer()
        val incompleteBody = buildString {
            append("id: evt-1\n")
            append("event: STATE_SNAPSHOT\n")
            append("""data: {"type":"STATE_SNAPSHOT","snapshot":{"bot":{"state":"WORKING"}},"timestamp":10}""")
            append("\n\n")
            append("id: evt-truncated\n")
            append("event: RUN_FINISHED\n")
            append("""data: {"type":"RUN_FINISHED","threadId":"bot-42","runId":"run-9","outcome":"success","timestamp":11}""")
        }
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setHeader("Content-Type", "text/event-stream; charset=utf-8")
                .setBody(incompleteBody),
        )
        server.enqueue(MockResponse().setResponseCode(404))
        server.start()
        try {
            var nowMs = 1_000L
            val client = AgUiSseClient(
                httpClient = OkHttpClient(),
                reconnectPolicy = AgUiReconnectPolicy(initialDelayMs = 10L, maxDelayMs = 20L, maxRetries = 1),
                clockMs = {
                    nowMs += 6_000L
                    nowMs
                },
                delayFn = {},
            )

            val signals = client.streamBot(
                baseUrl = server.url("/").toString().trimEnd('/'),
                botId = "bot-eof-incomplete",
                bearerToken = "tok_test_99",
                once = false,
            ).toList()

            val events = signals.filterIsInstance<AgUiStreamSignal.EventReceived>().map { it.event }
            assertEquals(1, events.size)
            assertTrue(events.single() is AgUiEvent.StateSnapshot)
            server.takeRequest()
            val reconnectReq = server.takeRequest()
            assertEquals("evt-1", reconnectReq.getHeader("Last-Event-ID"))
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun appliesBoundedJitterToReconnectBackoff() = runTest {
        val policy = AgUiReconnectPolicy(initialDelayMs = 1_000L, maxDelayMs = 15_000L, maxRetries = 3)
        assertEquals(800L, policy.delayForAttempt(0, randomUnit = 0.0))
        assertEquals(1_000L, policy.delayForAttempt(0, randomUnit = 0.5))
        assertEquals(1_200L, policy.delayForAttempt(0, randomUnit = 1.0))
        assertEquals(1_600L, policy.delayForAttempt(1, randomUnit = 0.0))
        assertEquals(2_400L, policy.delayForAttempt(1, randomUnit = 1.0))
        assertEquals(12_000L, policy.delayForAttempt(5, randomUnit = 0.0))
        assertEquals(15_000L, policy.delayForAttempt(5, randomUnit = 1.0))

        MockWebServer().use { server ->
            repeat(4) {
                server.enqueue(MockResponse().setResponseCode(500))
            }
            val unitSequence = listOf(0.0, 1.0, 0.5).iterator()
            val recorded = mutableListOf<Long>()
            val client = AgUiSseClient(
                httpClient = OkHttpClient(),
                reconnectPolicy = AgUiReconnectPolicy(initialDelayMs = 1_000L, maxDelayMs = 15_000L, maxRetries = 3),
                delayFn = { ms -> recorded += ms },
                jitterRandom = { if (unitSequence.hasNext()) unitSequence.next() else 0.5 },
            )
            client.streamBot(
                baseUrl = server.url("/").toString().trimEnd('/'),
                botId = "bot-jitter",
                bearerToken = "tok_test_99",
                once = false,
            ).toList()

            assertEquals(listOf(800L, 2_400L, 4_000L), recorded)
        }
    }
}
