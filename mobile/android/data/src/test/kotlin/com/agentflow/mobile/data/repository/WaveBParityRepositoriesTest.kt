package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ExternalConnectorState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.IntegrationAuthKind
import com.agentflow.mobile.core.model.McpPreviewStatus
import com.agentflow.mobile.core.model.SessionMessageTurnState
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.BotIntegrationDto
import com.agentflow.mobile.core.network.dto.BotIntegrationsResponseDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.McpPreviewResponseDto
import com.agentflow.mobile.core.network.dto.McpPreviewServerDto
import com.agentflow.mobile.core.network.dto.QaNodeDto
import com.agentflow.mobile.core.network.dto.QaNodeSimulatorDto
import com.agentflow.mobile.core.network.dto.QaNodesResponseDto
import com.agentflow.mobile.core.network.dto.QueuedMessageDto
import com.agentflow.mobile.core.network.dto.ResumableSessionDto
import com.agentflow.mobile.core.network.dto.ResumableSessionsResponseDto
import com.agentflow.mobile.core.network.dto.ResumeRecoveryResponseDto
import com.agentflow.mobile.core.network.dto.SessionQueueResponseDto
import com.agentflow.mobile.core.network.dto.SessionWindowResponseDto
import com.agentflow.mobile.core.network.dto.UsageReportDto
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class WaveBParityRepositoriesTest {

    @Test
    fun sessionRecoveryLoadsAndResumesAndBlocksReadonly() = runTest {
        val hostRepo = FakeHostRepository()
        val api = object : StubApiService() {
            override suspend fun getResumableSessions(): Response<ResumableSessionsResponseDto> =
                Response.success(
                    ResumableSessionsResponseDto(
                        sessions = listOf(
                            ResumableSessionDto(
                                id = "sess-1",
                                projectId = "proj-a",
                                title = "결제 모듈 리팩터링",
                                role = "worker",
                                status = "interrupted",
                                provider = "codex",
                                updatedAt = JsonPrimitive("2026-11-29T01:00:00Z"),
                                reason = "server_restart",
                            ),
                        ),
                    ),
                )

            override suspend fun resumeSessionRecovery(
                sessionId: String,
                body: EmptyJsonBodyDto,
            ): Response<ResumeRecoveryResponseDto> =
                Response.success(
                    ResumeRecoveryResponseDto(
                        ok = true,
                        sessionId = sessionId,
                        alreadyQueued = false,
                        turnId = "turn-9",
                    ),
                )
        }
        val repo = SessionRecoveryRepositoryImpl(hostRepo, api)
        val sessions = repo.loadResumableSessions().getOrThrow()
        assertEquals(1, sessions.size)
        assertEquals("sess-1", sessions[0].id)
        assertEquals("결제 모듈 리팩터링", sessions[0].title)

        val resumed = repo.resumeSession("sess-1").getOrThrow()
        assertTrue(resumed.ok)
        assertEquals("sess-1", resumed.sessionId)
        assertFalse(resumed.alreadyQueued)
        assertEquals("turn-9", resumed.turnId)

        hostRepo.activeProfile.value = HostProfile(
            id = "ro",
            displayName = "desk",
            baseUrl = "https://desk.tail9f.ts.net",
            scope = "mobile:readonly",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        assertTrue(repo.resumeSession("sess-1").isFailure)
    }

    @Test
    fun mcpPreviewLoadsPreSendConnectOnSendStatus() = runTest {
        val hostRepo = FakeHostRepository()
        var capturedProjectId: String? = null
        var capturedBotId: String? = null
        val api = object : StubApiService() {
            override suspend fun getMcpPreview(
                projectId: String?,
                botId: String?,
            ): Response<McpPreviewResponseDto> {
                capturedProjectId = projectId
                capturedBotId = botId
                return Response.success(
                    McpPreviewResponseDto(
                        servers = listOf(
                            McpPreviewServerDto(
                                id = "mcp-github",
                                name = "GitHub",
                                transport = "streamable-http",
                                status = "connect_on_send",
                                scope = "bot",
                            ),
                            McpPreviewServerDto(
                                id = "mcp-fs",
                                name = "Filesystem",
                                transport = "stdio",
                                status = "ready",
                                scope = "project",
                            ),
                        ),
                    ),
                )
            }
        }
        val repo = BotChatRepositoryImpl(hostRepo, api)
        val servers = repo.loadMcpPreview(projectId = "proj-1", botId = "bot-1").getOrThrow()
        assertEquals("proj-1", capturedProjectId)
        assertEquals("bot-1", capturedBotId)
        assertEquals(2, servers.size)
        assertEquals(McpPreviewStatus.CONNECT_ON_SEND, servers[0].status)
        assertEquals("전송 시 연결", servers[0].status.labelKo)
        assertEquals(McpPreviewStatus.READY, servers[1].status)
    }

    @Test
    fun botIntegrationsIncludeHeaderKeyMcpAndAutomationsPassBotIdFilter() = runTest {
        val hostRepo = FakeHostRepository()
        var capturedAutomationsBotId: String? = null
        val api = object : StubApiService() {
            override suspend fun getBotIntegrations(botId: String): Response<BotIntegrationsResponseDto> =
                Response.success(
                    BotIntegrationsResponseDto(
                        botId = botId,
                        integrations = listOf(
                            BotIntegrationDto(
                                id = "conn-gmail",
                                kind = "gmail",
                                label = "Gmail",
                                transportMode = "oauth_rest",
                                authKind = "oauth",
                                state = "connected",
                            ),
                            BotIntegrationDto(
                                id = "mcp-linear",
                                kind = "mcp",
                                name = "Linear MCP",
                                transport = "streamable-http",
                                authKind = "header_or_key",
                                state = "connected",
                            ),
                        ),
                    ),
                )

            override suspend fun getAutomations(
                projectId: String?,
                botId: String?,
                limit: Int?,
            ): Response<JsonElement> {
                capturedAutomationsBotId = botId
                val raw = """
                    [
                      {"id":"auto-1","name":"일일 점검","enabled":true,"source":"database","trigger":{"cron":"0 9 * * *"},"target":{"botId":"bot-1"}},
                      {"id":"auto-2","name":"다른 봇 작업","enabled":true,"source":"database","trigger":{"kind":"manual"},"target":{"botId":"bot-2"}}
                    ]
                """.trimIndent()
                return Response.success(Json.parseToJsonElement(raw))
            }
        }
        val repo = BotOperationsRepositoryImpl(hostRepo, api)
        val integrations = repo.loadBotIntegrations("bot-1").getOrThrow()
        assertEquals(2, integrations.size)
        assertEquals(IntegrationAuthKind.OAUTH, integrations[0].authKind)
        assertEquals(IntegrationAuthKind.HEADER_OR_KEY, integrations[1].authKind)
        assertEquals("헤더 · API 키", integrations[1].authKind.labelKo)
        assertTrue(integrations[1].isMcp)
        assertEquals(ExternalConnectorState.CONNECTED, integrations[1].state)

        val automations = repo.loadBotAutomations("bot-1").getOrThrow()
        assertEquals("bot-1", capturedAutomationsBotId)
        assertEquals(1, automations.size)
        assertEquals("auto-1", automations[0].id)
        assertEquals("0 9 * * *", automations[0].triggerSummary)
    }

    @Test
    fun qaNodesDecodesSimulatorsAndMapsInvalidDatetimeErrors() = runTest {
        val hostRepo = FakeHostRepository()
        val api = object : StubApiService() {
            override suspend fun getQaNodes(): Response<QaNodesResponseDto> =
                Response.success(
                    QaNodesResponseDto(
                        anyOnline = true,
                        nodes = listOf(
                            QaNodeDto(
                                nodeId = "node-mac-1",
                                label = "M5 Studio",
                                platforms = listOf("ios", "android"),
                                online = true,
                                state = "online",
                                simulators = listOf(
                                    QaNodeSimulatorDto("iPhone 16 Pro", "ios", "UDID-1", "Booted"),
                                    QaNodeSimulatorDto("Medium_Phone", "android", "Medium_Phone_API_35", "online"),
                                ),
                            ),
                        ),
                    ),
                )

            override suspend fun getUsageReport(from: String, to: String, tzOffsetMinutes: Int?): Response<UsageReportDto> =
                Response.error(
                    400,
                    """{"error":{"code":"invalid_datetime","message":"2026-02-30 is not a valid date"}}"""
                        .toResponseBody("application/json".toMediaType()),
                )
        }
        val qaRepo = QaRepositoryImpl(hostRepo, api)
        val nodes = qaRepo.listNodes().getOrThrow()
        assertEquals(1, nodes.size)
        assertEquals(2, nodes[0].simulators.size)
        assertEquals("iPhone 16 Pro · Booted", nodes[0].simulators[0].displayLabel)

        val usageRepo = UsageRepositoryImpl(hostRepo, api, com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry())
        val err = usageRepo.load().exceptionOrNull()
        assertTrue(err?.message?.contains("invalid_datetime") == true)
        assertTrue(err?.message?.contains("날짜 또는 시각이 올바르지 않습니다") == true)
    }

    @Test
    fun loadSessionAroundFetchesQueueAndPreservesTurnStates() = runTest {
        val hostRepo = FakeHostRepository()
        val parser = Json { ignoreUnknownKeys = true }
        val windowDto = parser.decodeFromString(
            SessionWindowResponseDto.serializer(),
            """{"session":{"id":"s1"},"turns":[{"id":"t-new","status":"queued"}],""" +
                """"items":[{"sessionId":"s1","threadId":"r","turnId":"t-new","position":20,""" +
                """"item":{"id":"m-new","kind":"user_message","input":{"text":"대기"}}}],""" +
                """"focused":{"turns":[{"id":"t-old","status":"cancelled"}],""" +
                """"items":[{"sessionId":"s1","threadId":"r","turnId":"t-old","position":1,""" +
                """"item":{"id":"m-old","kind":"user_message","input":{"text":"취소"}}}]},""" +
                """"earlierTurns":5,"hasMoreTurns":true}""",
        )
        var queueCode = 200
        var queueCalls = 0
        val api = object : StubApiService() {
            override suspend fun getSessionWindow(sessionId: String, itemId: String): Response<SessionWindowResponseDto> =
                Response.success(windowDto)

            override suspend fun getSessionQueue(sessionId: String): Response<SessionQueueResponseDto> {
                queueCalls += 1
                return when (queueCode) {
                    200 -> Response.success(
                        SessionQueueResponseDto(
                            messages = listOf(
                                QueuedMessageDto(
                                    id = "q-1",
                                    sessionId = sessionId,
                                    input = Json.parseToJsonElement("""{"text":"다음 지시"}"""),
                                    editable = true,
                                ),
                            ),
                        ),
                    )
                    401 -> Response.error(401, "{}".toResponseBody("application/json".toMediaType()))
                    else -> Response.error(queueCode, "{}".toResponseBody("application/json".toMediaType()))
                }
            }
        }
        val repo = ProjectSessionRepositoryImpl(hostRepo, api)
        val detail = repo.loadSessionAround("s1", "m-old").getOrThrow()
        assertEquals(1, queueCalls)
        assertEquals(listOf("q-1"), detail.queuedMessages.map { it.messageId })
        assertEquals("다음 지시", detail.queuedMessages.single().text)
        assertEquals(SessionMessageTurnState.CANCELLED, detail.messages.first { it.messageId == "m-old" }.turnState)
        assertEquals(SessionMessageTurnState.QUEUED, detail.messages.first { it.messageId == "m-new" }.turnState)

        queueCode = 500
        val fallback = repo.loadSessionAround("s1", "m-old").getOrThrow()
        assertTrue(fallback.queuedMessages.isEmpty())
        assertEquals(2, fallback.messages.size)

        queueCode = 401
        val authErr = repo.loadSessionAround("s1", "m-old").exceptionOrNull()
        assertTrue(authErr is UnauthorizedSessionException)
    }
}
