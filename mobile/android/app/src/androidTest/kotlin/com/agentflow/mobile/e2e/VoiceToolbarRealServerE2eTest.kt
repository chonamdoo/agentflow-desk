package com.agentflow.mobile.e2e

import android.app.Activity
import android.content.Intent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.ui.components.AndroidSpeechBackend
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.VoiceInputController
import java.net.HttpURLConnection
import java.net.URL
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.Future
import java.util.concurrent.TimeUnit
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

class VoiceToolbarRealServerE2eTest {
    @get:Rule
    val compose = createComposeRule()

    private fun request(path: String, body: JSONObject? = null): JSONObject {
        val args = InstrumentationRegistry.getArguments()
        val base = requireNotNull(args.getString("afdesk_server_url")).trimEnd('/')
        val token = requireNotNull(args.getString("afdesk_token"))
        val url = URL("$base/api/bots/rooms$path")
        require(url.host in setOf("127.0.0.1", "10.0.2.2") && token.isNotBlank())
        val connection = url.openConnection() as HttpURLConnection
        try {
            connection.instanceFollowRedirects = false
            connection.connectTimeout = 5000
            connection.readTimeout = 5000
            connection.setRequestProperty("Authorization", "Bearer $token")
            if (body != null) {
                connection.requestMethod = "POST"
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", "application/json")
                connection.outputStream.use { it.write(body.toString().toByteArray()) }
            }
            check(connection.responseCode in 200..299) { "HTTP ${connection.responseCode} $path" }
            return JSONObject(connection.inputStream.bufferedReader().use { it.readText() })
        } finally {
            connection.disconnect()
        }
    }

    @Test
    fun cancelAndStopKeepRoomEmptyAndSendPersistsOnlyTheFinalTextOnce() {
        val io = Executors.newSingleThreadExecutor()
        val submissions = mutableListOf<Future<JSONObject>>()
        try {
            val created = io.submit<JSONObject> {
                request("", JSONObject().put("name", "음성 입력 검증").put("mode", "standup").put("botIds", JSONArray()))
            }.get(12, TimeUnit.SECONDS)
            val roomId = created.getString("roomId")
            val path = "/$roomId/messages"
            fun saved() = io.submit<JSONArray> { request(path).getJSONArray("messages") }.get(12, TimeUnit.SECONDS)
            var draft by mutableStateOf("기존 초안")
            val voice = VoiceInputController(
                context = null,
                readCurrentText = { draft },
                emitText = { draft = it },
                launchPermissionRequest = { error("Unexpected permission request") },
                launchSpeechIntent = {},
                checkRecordPermission = { true },
                readShouldShowRationale = { false },
                createIntent = { Intent() },
                resolveBackend = { AndroidSpeechBackend.INTENT_ACTIVITY },
            )
            compose.setContent {
                AgentFlowTheme(darkTheme = false) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "",
                        canSend = draft.isNotBlank(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = {
                            val message = draft
                            submissions += io.submit<JSONObject> {
                                val room = request("/$roomId")
                                val body = JSONObject()
                                    .put("content", message)
                                    .put("roomSendScope", room.getString("roomSendScope"))
                                    .put("clientMessageId", UUID.randomUUID().toString())
                                request(path, body)
                            }
                        },
                        voiceController = voice,
                    )
                }
            }
            compose.runOnIdle { voice.toggleListening() }
            compose.onNodeWithTag("composer-voice-cancel").performClick()
            compose.runOnIdle { voice.onSpeechIntentSpoken(Activity.RESULT_OK, "늦은 입력") }
            assertEquals("기존 초안", draft)
            compose.runOnIdle { voice.toggleListening() }
            compose.onNodeWithTag("composer-voice-stop").performClick()
            compose.runOnIdle { voice.onSpeechIntentSpoken(Activity.RESULT_OK, "정지") }
            assertEquals("기존 초안 정지", draft)
            compose.runOnIdle { voice.toggleListening() }
            compose.onNodeWithTag("composer-voice-send").performClick()
            compose.onNodeWithTag("composer-voice-finishing").assertIsDisplayed()
            assertEquals(0, submissions.size)
            assertEquals(0, saved().length())
            compose.runOnIdle {
                voice.onSpeechIntentSpoken(Activity.RESULT_OK, "최종")
                voice.onSpeechIntentSpoken(Activity.RESULT_OK, "중복")
            }
            compose.waitForIdle()
            assertEquals(1, submissions.size)
            submissions.single().get(20, TimeUnit.SECONDS)
            val messages = saved()
            assertEquals(1, messages.length())
            assertEquals("기존 초안 정지 최종", messages.getJSONObject(0).getString("content"))
        } finally {
            io.shutdownNow()
        }
    }
}
