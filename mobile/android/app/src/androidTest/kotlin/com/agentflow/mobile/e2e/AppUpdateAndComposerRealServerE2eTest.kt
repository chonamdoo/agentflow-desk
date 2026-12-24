package com.agentflow.mobile.e2e

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.BuildConfig
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.screens.AppReleaseUpdateScreen
import com.agentflow.mobile.ui.screens.AppUpdateHomeNoticeBanner
import com.agentflow.mobile.update.AppReleaseAvailability
import com.agentflow.mobile.update.AppReleaseChannel
import com.agentflow.mobile.update.AppReleaseInstalledBuild
import com.agentflow.mobile.update.AppReleasePhase
import com.agentflow.mobile.update.AppReleaseUpdateReducer
import com.agentflow.mobile.update.AppReleaseUpdateUiState
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class AppUpdateAndComposerRealServerE2eTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val json = Json { ignoreUnknownKeys = true }

    private fun httpRequest(
        method: String,
        url: String,
        token: String,
        body: String? = null,
    ): Pair<Int, String> = runBlocking {
        withContext(Dispatchers.IO) {
            val conn = (URL(url).openConnection() as HttpURLConnection).apply {
                requestMethod = method
                connectTimeout = 10_000
                readTimeout = 15_000
                setRequestProperty("Authorization", "Bearer $token")
                if (body != null) {
                    doOutput = true
                    setRequestProperty("Content-Type", "application/json")
                    outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
                }
            }
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val text = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            conn.disconnect()
            code to text
        }
    }

    @Test
    fun realServerReplySendReEntryUpdateMenuAndDraftPreservationOnAvd() {
        val args = InstrumentationRegistry.getArguments()
        val baseUrl = args.getString("afdesk_server_url")?.trim().orEmpty().trimEnd('/')
        val token = args.getString("afdesk_token")?.trim().orEmpty()
        val roomId = args.getString("afdesk_room_id")?.trim().orEmpty()
        require(baseUrl.isNotEmpty() && token.isNotEmpty() && roomId.isNotEmpty()) {
            "Missing afdesk_server_url / afdesk_token / afdesk_room_id instrumentation arguments"
        }

        val (snapCode, snapBody) = httpRequest("GET", "$baseUrl/api/snapshot", token)
        assertEquals("GET /api/snapshot failed", 200, snapCode)
        val snapObj = json.parseToJsonElement(snapBody).jsonObject
        val remoteServerVersion = (snapObj["serverVersion"] as? JsonPrimitive)?.contentOrNull.orEmpty()
        val installedBuild = AppReleaseInstalledBuild.current()
        assertEquals(BuildConfig.VERSION_NAME, installedBuild.versionName)
        assertTrue(remoteServerVersion.isNotBlank() && remoteServerVersion != installedBuild.versionName)

        val (roomCode, roomBodyText) = httpRequest("GET", "$baseUrl/api/bots/rooms/$roomId", token)
        assertEquals("GET /api/bots/rooms/$roomId failed", 200, roomCode)
        val roomObj = json.parseToJsonElement(roomBodyText).jsonObject
        val roomSendScope = ((roomObj["roomSendScope"]
            ?: (roomObj["room"] as? JsonObject)?.get("roomSendScope")) as? JsonPrimitive)
            ?.contentOrNull
            .orEmpty()
        assertTrue("Expected non-blank roomSendScope", roomSendScope.isNotBlank())

        val prefs = DevicePrefs(InstrumentationRegistry.getInstrumentation().targetContext)
        prefs.setAppUpdateAlerts(true)

        val replyContent = "AVD 실서버 답장 저장 검증\n둘째 줄 확인"
        var draft by mutableStateOf(replyContent)
        var attachments by mutableStateOf<List<ChatAttachmentDraft>>(emptyList())
        var showingUpdates by mutableStateOf(false)
        var sendMissing by mutableStateOf(false)
        var roomSendStatus: Int? = null
        var missingStatus: Int? = null
        var updateState by mutableStateOf(
            AppReleaseUpdateUiState(
                installedBuild = installedBuild,
                phase = AppReleasePhase.Available(
                    AppReleaseAvailability(
                        versionName = "0.7.13",
                        versionCode = installedBuild.versionCode + 1L,
                        channel = AppReleaseChannel.GOOGLE_PLAY,
                        summary = "스토어 안내 검증",
                        releaseNotes = persistentListOf("답장 입력창 외곽 포커스 유지"),
                        checkedAtEpochMs = 1_765_000_000_000L,
                    ),
                ),
                alertsEnabled = prefs.state.value.appUpdateAlertsEnabled,
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                if (showingUpdates) {
                    AppReleaseUpdateScreen(
                        state = updateState,
                        onCheckForUpdates = {},
                        onToggleReleaseNotes = { updateState = AppReleaseUpdateReducer.toggleReleaseNotes(updateState) },
                        onOpenGuideSheet = { updateState = AppReleaseUpdateReducer.openGuideSheet(updateState) },
                        onCloseGuideSheet = { updateState = AppReleaseUpdateReducer.closeGuideSheet(updateState) },
                        onToggleDefer = {
                            val (next, deferred) = AppReleaseUpdateReducer.toggleDeferCurrentVersion(updateState)
                            updateState = next
                            if (deferred) showingUpdates = false
                        },
                        onToggleAlerts = {
                            val nextAlerts = !updateState.alertsEnabled
                            prefs.setAppUpdateAlerts(nextAlerts)
                            updateState = AppReleaseUpdateReducer.setAlertsEnabled(updateState, nextAlerts)
                        },
                        onBack = { showingUpdates = false },
                    )
                } else {
                    Column(modifier = Modifier.fillMaxSize().background(AgentFlowTokens.colors.bg)) {
                        if (updateState.shouldShowHomeNotice) {
                            AppUpdateHomeNoticeBanner(
                                versionName = updateState.availableRelease!!.versionName,
                                onOpenUpdates = { showingUpdates = true },
                                modifier = Modifier.padding(AgentFlowSpacing.s4u),
                            )
                        }
                        Box(modifier = Modifier.weight(1f))
                        UnifiedChatComposer(
                            value = draft,
                            placeholder = "답장을 입력하세요",
                            canSend = draft.isNotBlank(),
                            isSending = false,
                            onEdit = { draft = it },
                            onSend = {
                                if (!sendMissing) {
                                    val payload = buildJsonObject {
                                        put("clientMessageId", "msg-1047-avd")
                                        put("roomSendScope", roomSendScope)
                                        put("content", draft)
                                    }.toString()
                                    val (code, _) = httpRequest("POST", "$baseUrl/api/bots/rooms/$roomId/messages", token, payload)
                                    roomSendStatus = code
                                    if (code in 200..299) draft = ""
                                } else {
                                    val payload = buildJsonObject {
                                        put("input", buildJsonObject { put("text", draft) })
                                    }.toString()
                                    val (code, _) = httpRequest("POST", "$baseUrl/api/sessions/nonexistent-session-1047/messages", token, payload)
                                    missingStatus = code
                                    if (code in 200..299) draft = ""
                                }
                            },
                            onOpenPlus = {},
                            attachments = attachments,
                        )
                    }
                }
            }
        }

        composeRule.onNodeWithContentDescription("보내기").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        assertEquals(200, roomSendStatus)
        assertEquals("", draft)

        composeRule.onNodeWithTag("app-update-home-notice").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("현재 ${BuildConfig.VERSION_NAME}").assertIsDisplayed()
        composeRule.onNodeWithTag("app-update-alert-toggle").performClick()
        composeRule.waitForIdle()
        assertFalse(DevicePrefs(InstrumentationRegistry.getInstrumentation().targetContext).state.value.appUpdateAlertsEnabled)
        composeRule.onNodeWithTag("app-update-alert-toggle").performClick()
        composeRule.waitForIdle()
        assertTrue(DevicePrefs(InstrumentationRegistry.getInstrumentation().targetContext).state.value.appUpdateAlertsEnabled)
        composeRule.onNodeWithTag("app-update-later-button").performClick()
        composeRule.waitForIdle()
        composeRule.onAllNodesWithTag("app-update-home-notice").assertCountEquals(0)

        val (reReadCode, reReadBody) = httpRequest("GET", "$baseUrl/api/bots/rooms/$roomId/messages", token)
        assertEquals(200, reReadCode)
        val reReadObj = json.parseToJsonElement(reReadBody).jsonObject
        val items = (reReadObj["items"]?.jsonArray.orEmpty() + reReadObj["messages"]?.jsonArray.orEmpty())
        assertTrue(
            items.any { (it.jsonObject["content"] as? JsonPrimitive)?.contentOrNull == replyContent },
        )

        sendMissing = true
        draft = "AVD 실패 시 초안 유지\n둘째 줄"
        attachments = listOf(
            ChatAttachmentDraft(
                id = "att-avd-1",
                name = "note.txt",
                mimeType = "text/plain",
                dataBase64 = "aGk=",
                sizeBytes = 2L,
            ),
        )
        composeRule.waitForIdle()
        composeRule.onNodeWithContentDescription("보내기").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        assertNotNull(missingStatus)
        assertTrue(missingStatus!! in 400..499)
        assertEquals("AVD 실패 시 초안 유지\n둘째 줄", draft)
        composeRule.onNodeWithText("note.txt").assertIsDisplayed()
    }
}
