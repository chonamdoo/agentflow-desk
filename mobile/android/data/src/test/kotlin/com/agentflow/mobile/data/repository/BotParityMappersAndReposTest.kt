package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.ExternalConnectorState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WorkflowRunStatus
import com.agentflow.mobile.core.network.dto.BotApprovalDto
import com.agentflow.mobile.core.network.dto.BotCapabilityDto
import com.agentflow.mobile.core.network.dto.BotDetailResponseDto
import com.agentflow.mobile.core.network.dto.BotDto
import com.agentflow.mobile.core.network.dto.BotRoutineDto
import com.agentflow.mobile.core.network.dto.BotTemplateCategoryDto
import com.agentflow.mobile.core.network.dto.BotTemplateListingDto
import com.agentflow.mobile.core.network.dto.BotTemplatesResponseDto
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffRequestDto
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffResponseDto
import com.agentflow.mobile.core.network.dto.ConnectorsResponseDto
import com.agentflow.mobile.core.network.dto.ExternalConnectorStatusDto
import com.agentflow.mobile.core.network.dto.OutboundSendPreviewDto
import com.agentflow.mobile.core.network.dto.PatchBotRequestDto
import com.agentflow.mobile.core.network.dto.PatchBotResponseDto
import com.agentflow.mobile.core.network.dto.PatchBotRoutineRequestDto
import com.agentflow.mobile.core.network.dto.PatchBotRoutineResponseDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallRequestDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowDefinitionDto
import com.agentflow.mobile.core.network.dto.WorkflowDefinitionsResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowHandoffDto
import com.agentflow.mobile.core.network.dto.WorkflowRunDto
import com.agentflow.mobile.core.network.dto.WorkflowRunStepsResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowRunsResponseDto
import com.agentflow.mobile.data.mapper.DeskMappers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class BotParityMappersAndReposTest {

    @Test
    fun mapsOutboundSendPreviewOnApprovalsAndBotDetailAndConnectorsAndTemplates() {
        val approval = DeskMappers.mapApproval(
            dto = BotApprovalDto(
                approvalId = "apr-send-1",
                botId = "bot-mail",
                botName = "메일 비서",
                runId = "run-send-1",
                actionId = "gmail.send",
                actionClass = "send",
                payloadSha256 = "a".repeat(64),
                policyEpoch = 2,
                sendPreview = OutboundSendPreviewDto(
                    connectorId = "conn-gmail",
                    kind = "gmail",
                    accountLabel = "work@example.com",
                    recipientsOrTarget = listOf("lead@example.com"),
                    subject = "릴리스 요약",
                    bodyPreview = "안녕하세요, 오늘 배포 요약입니다.",
                    attachmentCount = 1,
                    attachmentSha256s = listOf("b".repeat(64)),
                    payloadSha256 = "c".repeat(64),
                ),
            ),
            matchingCard = null,
        )
        assertNotNull(approval.sendPreview)
        assertEquals(ExternalConnectorKind.GMAIL, approval.sendPreview!!.kind)
        assertEquals("work@example.com", approval.sendPreview!!.accountLabel)
        assertEquals(listOf("lead@example.com"), approval.sendPreview!!.recipientsOrTarget)
        assertEquals("릴리스 요약", approval.sendPreview!!.subject)

        val connector = DeskMappers.mapConnectorHealth(
            ExternalConnectorStatusDto(
                id = "conn-slack",
                kind = "slack",
                label = "팀 슬랙",
                transportMode = "socket",
                state = "connected",
                hasCredentials = true,
                accountLabel = "workspace-a",
                boundBotCount = 2,
            ),
        )
        assertEquals(ExternalConnectorKind.SLACK, connector.kind)
        assertEquals(ExternalConnectorState.CONNECTED, connector.state)
        assertEquals("아웃바운드 소켓", connector.transportLabelKo)
    }

    @Test
    fun readonlyScopeBlocksBotRoutineWorkflowAndWallMutationsBeforeNetwork() = runTest {
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = HostProfile(
            id = "pair-ro",
            displayName = "desk",
            baseUrl = "https://desk.tail9f.ts.net",
            scope = "mobile:readonly",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        var networkCalled = false
        val api = object : StubApiService() {
            override suspend fun patchBot(botId: String, request: PatchBotRequestDto): Response<PatchBotResponseDto> {
                networkCalled = true
                return Response.success(PatchBotResponseDto())
            }
            override suspend fun patchBotRoutine(botId: String, routineId: String, request: PatchBotRoutineRequestDto): Response<PatchBotRoutineResponseDto> {
                networkCalled = true
                return Response.success(PatchBotRoutineResponseDto())
            }
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, request: CompleteWorkflowHandoffRequestDto): Response<CompleteWorkflowHandoffResponseDto> {
                networkCalled = true
                return Response.success(CompleteWorkflowHandoffResponseDto())
            }
            override suspend fun resolveBotBrowserWall(botId: String, request: ResolveBrowserWallRequestDto): Response<ResolveBrowserWallResponseDto> {
                networkCalled = true
                return Response.success(ResolveBrowserWallResponseDto())
            }
        }
        val ops = BotOperationsRepositoryImpl(hostRepo, api)
        val browser = BotBrowserRepositoryImpl(hostRepo, api)

        assertTrue(ops.toggleBotPaused("bot-1", true).isFailure)
        assertTrue(ops.toggleRoutinePaused("bot-1", "rt-1", true).isFailure)
        assertTrue(ops.completeWorkflowHandoff("wf-run-1", "ho-1", true).isFailure)
        assertTrue(browser.resolveWall("bot-1", "finish").isFailure)
        assertFalse(networkCalled)
    }

    @Test
    fun loadsBotDetailWorkflowsRoutinesConnectorsTemplatesAndBrowserScreenshot() = runTest {
        val hostRepo = FakeHostRepository()
        var lastRoutinePaused: Boolean? = null
        var lastBotState: String? = null
        var lastWallAction: String? = null

        val api = object : StubApiService() {
            override suspend fun getBotDetail(botId: String): Response<BotDetailResponseDto> =
                Response.success(
                    BotDetailResponseDto(
                        bot = BotDto(botId = botId, slug = botId, displayName = "리서치 봇", state = "active"),
                        capabilities = listOf(BotCapabilityDto(botId = botId, capability = "browser.read")),
                        routines = listOf(
                            BotRoutineDto(
                                routineId = "rt-morning",
                                title = "아침 브리핑",
                                cron = "0 8 * * 1-5",
                                state = "enabled",
                                nextRunAtMs = 1_764_210_000_000L,
                            ),
                        ),
                    ),
                )

            override suspend fun getBotWorkflowDefinitions(botId: String): Response<WorkflowDefinitionsResponseDto> =
                Response.success(
                    WorkflowDefinitionsResponseDto(
                        workflows = listOf(WorkflowDefinitionDto(workflowId = "wf-brief", botId = botId, name = "아침 브리핑 워크플로우")),
                    ),
                )

            override suspend fun getWorkflowRuns(botId: String?, status: String?, limit: Int?): Response<WorkflowRunsResponseDto> =
                Response.success(
                    WorkflowRunsResponseDto(
                        workflows = listOf(
                            WorkflowRunDto(
                                workflowRunId = "wfr-1",
                                workflowId = "wf-brief",
                                botId = botId ?: "bot-1",
                                status = "WAITING_HANDOFF",
                                stepCount = 3,
                                completedSteps = 1,
                                currentStepIndex = 1,
                            ),
                        ),
                    ),
                )

            override suspend fun getWorkflowRunSteps(runId: String): Response<WorkflowRunStepsResponseDto> =
                Response.success(
                    WorkflowRunStepsResponseDto(
                        handoffs = listOf(
                            WorkflowHandoffDto(
                                handoffId = "ho-1",
                                workflowRunId = runId,
                                stepIndex = 1,
                                kind = "ask_owner",
                                goalJson = """{"question":"외부 문서를 공유할까요?"}""",
                                state = "dispatched",
                            ),
                        ),
                    ),
                )

            override suspend fun patchBot(botId: String, request: PatchBotRequestDto): Response<PatchBotResponseDto> {
                lastBotState = request.state
                return Response.success(
                    PatchBotResponseDto(
                        bot = BotDto(botId = botId, slug = botId, displayName = "리서치 봇", state = request.state ?: "paused"),
                    ),
                )
            }

            override suspend fun patchBotRoutine(botId: String, routineId: String, request: PatchBotRoutineRequestDto): Response<PatchBotRoutineResponseDto> {
                lastRoutinePaused = request.paused
                return Response.success(
                    PatchBotRoutineResponseDto(
                        routineId = routineId,
                        botId = botId,
                        paused = request.paused,
                        state = if (request.paused) "paused" else "enabled",
                    ),
                )
            }

            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, request: CompleteWorkflowHandoffRequestDto): Response<CompleteWorkflowHandoffResponseDto> =
                Response.success(
                    CompleteWorkflowHandoffResponseDto(
                        workflowRun = WorkflowRunDto(
                            workflowRunId = runId,
                            workflowId = "wf-brief",
                            botId = "bot-1",
                            status = "RUNNING",
                            stepCount = 3,
                            completedSteps = 2,
                            currentStepIndex = 2,
                        ),
                    ),
                )

            override suspend fun getConnectors(): Response<ConnectorsResponseDto> =
                Response.success(
                    ConnectorsResponseDto(
                        connectors = listOf(
                            ExternalConnectorStatusDto(
                                id = "c-1",
                                kind = "telegram",
                                label = "알림 봇",
                                transportMode = "polling",
                                state = "connected",
                                hasCredentials = true,
                            ),
                        ),
                    ),
                )

            override suspend fun getBotTemplates(botId: String?): Response<BotTemplatesResponseDto> =
                Response.success(
                    BotTemplatesResponseDto(
                        categories = listOf(BotTemplateCategoryDto("all", "전체")),
                        templates = listOf(
                            BotTemplateListingDto(
                                templateId = "web_research_brief",
                                packId = "web_research_brief",
                                galleryCategory = "personal_assistant",
                                titleKo = "웹 리서치·브리핑 봇",
                                summaryKo = "공개 웹을 읽고 출처와 함께 요약합니다.",
                            ),
                        ),
                    ),
                )

            override suspend fun getBotBrowserScreenshot(botId: String, artifactId: String): Response<ResponseBody> =
                Response.success(byteArrayOf(1, 2, 3).toResponseBody("image/png".toMediaType()))

            override suspend fun resolveBotBrowserWall(botId: String, request: ResolveBrowserWallRequestDto): Response<ResolveBrowserWallResponseDto> {
                lastWallAction = request.action
                return Response.success(ResolveBrowserWallResponseDto(ok = true, botId = botId, action = request.action))
            }
        }

        val ops = BotOperationsRepositoryImpl(hostRepo, api)
        val browser = BotBrowserRepositoryImpl(hostRepo, api)

        val detail = ops.loadBotDetail("bot-1").getOrThrow()
        assertTrue(detail.browserCapability.readEnabled)
        assertFalse(detail.browserCapability.interactEnabled)
        assertEquals(1, detail.routines.size)
        assertEquals(1, detail.workflows.size)
        assertEquals(WorkflowRunStatus.WAITING_HANDOFF, detail.workflows[0].status)
        assertEquals("외부 문서를 공유할까요?", detail.workflows[0].pendingHandoff?.questionOrGoal)

        val pausedBot = ops.toggleBotPaused("bot-1", true).getOrThrow()
        assertEquals("paused", lastBotState)
        assertTrue(pausedBot.isPaused)

        val pausedRoutine = ops.toggleRoutinePaused("bot-1", "rt-morning", true).getOrThrow()
        assertEquals(true, lastRoutinePaused)
        assertTrue(pausedRoutine.paused)

        val resumedWf = ops.completeWorkflowHandoff("wfr-1", "ho-1", approved = true).getOrThrow()
        assertEquals(WorkflowRunStatus.RUNNING, resumedWf.status)

        val connectors = ops.loadConnectors().getOrThrow()
        assertEquals(1, connectors.size)
        assertEquals(ExternalConnectorKind.TELEGRAM, connectors[0].kind)

        val (categories, templates) = ops.loadTemplates().getOrThrow()
        assertEquals(1, categories.size)
        assertEquals("web_research_brief", templates[0].templateId)

        val shotBytes = browser.loadScreenshot("bot-1", "art-1").getOrThrow()
        assertEquals(3, shotBytes.size)

        browser.resolveWall("bot-1", "finish", "run-1").getOrThrow()
        assertEquals("finish", lastWallAction)
    }

    @Test
    fun routineMetaAliasesAndNestedPatchResponseAndArchivedBotFilterWork() = runTest {
        val mapped = DeskMappers.mapBotRoutine(
            BotRoutineDto(
                routineId = "bot-1:uuid-1",
                state = "enabled",
                paused = true,
                watchDisabled = false,
                meta = com.agentflow.mobile.core.network.dto.BotRoutineMetaDto(
                    name = "매일 QA 점검",
                    scheduleExpr = "0 9 * * *",
                    scheduleKind = "cron",
                    timezone = "Asia/Seoul",
                ),
            ),
            botId = "bot-1",
        )
        assertEquals("매일 QA 점검", mapped.title)
        assertEquals("0 9 * * *", mapped.cron)
        assertEquals("cron", mapped.scheduleMode)
        assertEquals("Asia/Seoul", mapped.timezone)
        assertTrue(mapped.paused)

        val hostRepo = FakeHostRepository()
        val api = object : StubApiService() {
            override suspend fun patchBotRoutine(
                botId: String,
                routineId: String,
                request: PatchBotRoutineRequestDto,
            ): Response<PatchBotRoutineResponseDto> = Response.success(
                PatchBotRoutineResponseDto(
                    routine = BotRoutineDto(
                        routineId = routineId,
                        state = if (request.paused) "paused" else "enabled",
                        paused = request.paused,
                        watchDisabled = request.paused,
                        meta = com.agentflow.mobile.core.network.dto.BotRoutineMetaDto(
                            name = "매일 QA 점검",
                            scheduleExpr = "0 9 * * *",
                            scheduleKind = "cron",
                        ),
                    ),
                ),
            )
        }
        val ops = BotOperationsRepositoryImpl(hostRepo, api)
        val toggled = ops.toggleRoutinePaused("bot-1", "bot-1:uuid-1", true).getOrThrow()
        assertEquals("매일 QA 점검", toggled.title)
        assertEquals("0 9 * * *", toggled.cron)
        assertTrue(toggled.paused)
    }
}
