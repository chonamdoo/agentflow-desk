package com.agentflow.mobile.e2e

import android.app.Activity
import android.content.ContextWrapper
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
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.RoomOutbox
import com.agentflow.mobile.data.repository.RoomRepositoryImpl
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.RoomSubmission
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.components.AndroidSpeechBackend
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.VoiceInputController
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.Future
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

class VoiceToolbarRealServerE2eTest {
    @get:Rule
    val compose = createComposeRule()

    private fun seedEmptyRoom(base: String, token: String): String {
        val url = URL("$base/api/bots/rooms")
        require(url.host in setOf("127.0.0.1", "10.0.2.2") && token.isNotBlank())
        val connection = url.openConnection() as HttpURLConnection
        try {
            connection.instanceFollowRedirects = false
            connection.connectTimeout = 5000
            connection.readTimeout = 5000
            connection.setRequestProperty("Authorization", "Bearer $token")
            connection.requestMethod = "POST"
            connection.doOutput = true
            connection.setRequestProperty("Content-Type", "application/json")
            val room = JSONObject().put("name", "음성 입력 검증").put("mode", "standup").put("botIds", JSONArray())
            connection.outputStream.use { it.write(room.toString().toByteArray()) }
            check(connection.responseCode in 200..299)
            return JSONObject(connection.inputStream.bufferedReader().use { it.readText() }).getString("roomId")
        } finally {
            connection.disconnect()
        }
    }

    private fun repository(base: String, token: String, directory: File): RoomRepositoryImpl {
        val profile = HostProfile(
            id = "voice",
            displayName = "voice",
            baseUrl = base,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = MobileScope.MOBILE_STANDARD.wire,
            isActive = true,
            pairedAtEpochMs = 1L,
        )
        val host = object : HostConnectionRepository {
            override val activeProfile = MutableStateFlow<HostProfile?>(profile)
            override val profiles = MutableStateFlow(listOf(profile))
            override val vpnState = MutableStateFlow(VpnTransportState())
            override suspend fun activeBearerToken(): String = token
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = error("fixed host")
            override suspend fun switchActiveHost(profileId: String) = error("fixed host")
            override suspend fun removeProfile(profileId: String) = error("fixed host")
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = error("fixed host")
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = error("fixed host")
            override suspend fun previewHost(baseUrl: String) = error("fixed host")
            override suspend fun signOutActiveDevice() = error("fixed host")
        }
        val realtime = object : DeskRealtimeRepository {
            override fun observeEvents() = error("HTTP readback only")
        }
        val registry = ActiveHostRegistry().apply { update(base, token, profile.id, profile.pairedAtEpochMs) }
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val json = NetworkModule.provideJson()
        val factories = NetworkModule::class.java.methods
        val retrofit = factories.single { it.name == "provideRetrofit" }.invoke(NetworkModule, client, json)
        val api = factories.single { it.name == "provideApiService" }.invoke(NetworkModule, retrofit) as AgentFlowApiService
        val context = object : ContextWrapper(InstrumentationRegistry.getInstrumentation().targetContext) {
            override fun getNoBackupFilesDir() = directory
        }
        return RoomRepositoryImpl(host, api, realtime, registry, RoomOutbox(context, json), SessionExpiry())
    }

    @Test
    fun cancelAndStopKeepRoomEmptyAndSendPersistsOnlyTheFinalTextOnce() {
        val io = Executors.newSingleThreadExecutor()
        val cacheDir = InstrumentationRegistry.getInstrumentation().targetContext.cacheDir
        val directory = File(cacheDir, "voice-${UUID.randomUUID()}")
        val submissions = mutableListOf<Future<RoomSendResult>>()
        try {
            val args = InstrumentationRegistry.getArguments()
            val base = requireNotNull(args.getString("afdesk_server_url")).trimEnd('/')
            val token = requireNotNull(args.getString("afdesk_token"))
            val roomId = io.submit<String> { seedEmptyRoom(base, token) }.get(12, TimeUnit.SECONDS)
            val rooms = repository(base, token, directory)
            fun open() = runBlocking(Dispatchers.IO) { rooms.openThread(roomId).getOrThrow() }
            val delivery = requireNotNull(open().context)
            fun saved() = runBlocking(Dispatchers.IO) { rooms.listRoomMessagesPage(roomId).getOrThrow().messages }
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
                        usageSessionId = "room:$roomId",
                        canSend = draft.isNotBlank(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = {
                            val message = draft
                            submissions += io.submit<RoomSendResult> {
                                runBlocking {
                                    rooms.submit(delivery, RoomSubmission(content = message, turnSeq = null)).getOrThrow()
                                }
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
            assertEquals(0, saved().size)
            compose.runOnIdle {
                voice.onSpeechIntentSpoken(Activity.RESULT_OK, "최종")
                voice.onSpeechIntentSpoken(Activity.RESULT_OK, "중복")
            }
            compose.waitForIdle()
            assertEquals(1, submissions.size)
            submissions.single().get(20, TimeUnit.SECONDS)
            val reloaded = open()
            assertEquals(delivery, reloaded.context)
            assertEquals(null, reloaded.pending)
            val messages = saved()
            assertEquals(1, messages.size)
            assertEquals("기존 초안 정지 최종", messages.single().content)
        } finally {
            io.shutdownNow()
            directory.deleteRecursively()
        }
    }
}
