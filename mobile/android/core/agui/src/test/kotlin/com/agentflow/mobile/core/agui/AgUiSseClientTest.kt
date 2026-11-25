package com.agentflow.mobile.core.agui

import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class AgUiSseClientTest {

    @Test
    fun streamsEventsFromMockSseEndpointAndSendsBearerHeader() = runTest {
        val server = MockWebServer()
        val ssePayload = buildString {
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
}
