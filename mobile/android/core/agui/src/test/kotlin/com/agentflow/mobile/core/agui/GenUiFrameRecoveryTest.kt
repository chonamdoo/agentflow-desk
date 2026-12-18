package com.agentflow.mobile.core.agui

import com.agentflow.mobile.core.model.A2UiRawJson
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

class GenUiFrameRecoveryTest {
    private val cutOwner =
        """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 2,"botId""""
    private val cutTarget = cutOwner.replace(",\"botId\"", ",\"messageId\"")
    private val noTarget = """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","content":{},"timestamp":1}"""
    private val cutAfterNested =
        """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"meta":{"messageId":"genui:other"}}"""
    private val botIdAsTitle =
        """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"title":"botId"},"timestamp":1}"""
    private val foreign =
        """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","botId":"bot-b","messageId":"genui:saved","content":{},"timestamp":1}"""

    @Test
    fun onlyFramesWithoutAReadableTargetAreAmbiguous() {
        for (frame in listOf(cutOwner, cutTarget, noTarget)) {
            assertThrows(frame, AgUiAmbiguousGenUiException::class.java) { AgUiEventParser.parse(frame, "bot-a") }
        }
        for (frame in listOf(cutAfterNested, cutAfterNested.replace("messageId\":\"genui:other", "note\":\"genui:other"))) {
            val rejected = AgUiEventParser.parse(frame, "bot-a") as AgUiEvent.GenUiRejected
            assertEquals("genui:saved", rejected.messageId)
            assertEquals(A2UiRawJson.GenUiOwner.Valid("bot-a"), rejected.owner)
        }
        assertTrue(AgUiEventParser.parse(botIdAsTitle, "bot-a") is AgUiEvent.ActivitySnapshot)
        val refused = assertThrows(AgUiParseException::class.java) { AgUiEventParser.parse(foreign, "bot-a") }
        assertFalse(refused is AgUiAmbiguousGenUiException)
    }

    @Test
    fun theStreamReportsAmbiguityApartFromConnectionErrors() = runTest {
        MockWebServer().use { server ->
            val body = listOf(cutOwner, botIdAsTitle, foreign).joinToString("") { "data: $it\n\n" }
            server.enqueue(MockResponse().setHeader("Content-Type", "text/event-stream").setBody(body))
            server.start()
            val signals = AgUiSseClient(OkHttpClient())
                .streamBot(server.url("/").toString().trimEnd('/'), "bot-a", bearerToken = null, once = true)
                .toList()
                .filterNot { it is AgUiStreamSignal.ConnectionChanged }

            assertEquals(3, signals.size)
            assertEquals(AgUiStreamSignal.GenUiAmbiguous, signals[0])
            assertTrue(signals[1] is AgUiStreamSignal.EventReceived)
            assertTrue(signals[2] is AgUiStreamSignal.StreamError)
        }
    }
}
