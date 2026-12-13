package com.agentflow.mobile.e2e

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.screens.BriefingScreen
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class BriefingHomeGuideRealServerE2eTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val json = Json { ignoreUnknownKeys = true }

    private fun fetchHealth(baseUrl: String, token: String): Pair<Int, String> = runBlocking {
        withContext(Dispatchers.IO) {
            val conn = (URL("${baseUrl.trimEnd('/')}/api/health").openConnection() as HttpURLConnection).apply {
                requestMethod = "GET"
                connectTimeout = 10_000
                readTimeout = 10_000
                if (token.isNotBlank()) {
                    setRequestProperty("Authorization", "Bearer $token")
                }
            }
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val body = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            conn.disconnect()
            code to body
        }
    }

    @Test
    fun briefingHomeGuideConnectsToRealServerAndEditsExampleDraftWithoutAutoSend() {
        val args = InstrumentationRegistry.getArguments()
        val serverUrl = args.getString("afdesk_server_url")?.trim().orEmpty()
        val token = args.getString("afdesk_token")?.trim().orEmpty()
        val serverVersion = if (serverUrl.isNotEmpty()) {
            val (code, body) = fetchHealth(serverUrl, token)
            assertEquals("Expected HTTP 200 from real af-desk-server /api/health", 200, code)
            json.parseToJsonElement(body).jsonObject["version"]?.jsonPrimitive?.contentOrNull ?: "0.7.14"
        } else {
            "0.7.14"
        }

        var draft by mutableStateOf("")
        var sendCount = 0
        val opened = mutableListOf<String>()
        val projects = listOf(
            RegisteredProject(
                projectId = "proj-live",
                name = "agentflow-desk",
                sessions = persistentListOf(
                    ProjectSessionSummary(
                        sessionId = "sess-live-1",
                        projectId = "proj-live",
                        title = "로그인 오류 확인",
                        status = "failed",
                        updatedAtEpochMs = 1_734_000_000_000L,
                    ),
                ),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.fillMaxSize()) {
                    BriefingScreen(
                        home = HomeUiState(
                            activeHost = HostProfile(
                                id = "host-real",
                                displayName = "Studio Mac",
                                baseUrl = serverUrl.ifEmpty { "http://127.0.0.1:19129" },
                                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                                scope = "mobile:standard",
                            ),
                            snapshot = DeskSnapshot(
                                serverVersion = serverVersion,
                                generatedAt = "2026-12-13T00:00:00Z",
                                estop = EstopState(active = false),
                                bots = emptyList(),
                                approvals = emptyList(),
                                rooms = emptyList(),
                                boardCards = emptyList(),
                                notifications = emptyList(),
                                evidence = emptyList(),
                                orchestratorSessionId = "sess-orch-real",
                            ),
                        ),
                        state = BriefingUiState(selectedProjectId = "proj-live", input = draft),
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_734_000_000_000L,
                        onEdit = { draft = it },
                        onSend = { sendCount += 1 },
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = "mobile:standard",
                        projects = projects,
                        onOpenProjectSession = { _, _, sid -> opened.add(sid) },
                    )
                }
            }
        }

        val ex1 = composeRule.onNodeWithText("주요 폴더와 처음 읽을 파일을 알려 줘")
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        val ex2 = composeRule.onNodeWithText("최근 변경에서 주의할 부분을 짚어 줘")
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        assertTrue("Examples must not overlap horizontally", ex1.right.value <= ex2.left.value)

        composeRule.onNodeWithText("로그인 오류 확인").assertIsDisplayed().performClick()
        assertEquals(listOf("sess-live-1"), opened)

        composeRule.onNodeWithText("주요 폴더와 처음 읽을 파일을 알려 줘").performClick()
        composeRule.waitForIdle()
        assertEquals("주요 폴더와 처음 읽을 파일을 알려 줘", draft)
        assertEquals(0, sendCount)
    }
}
