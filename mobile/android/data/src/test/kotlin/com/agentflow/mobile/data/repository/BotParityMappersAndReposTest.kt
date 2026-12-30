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
import com.agentflow.mobile.core.model.RoutineWriteSpec
import com.agentflow.mobile.core.model.SchedulePreviewException
import com.agentflow.mobile.core.model.SchedulePreviewFailureKind
import com.agentflow.mobile.core.model.SchedulePreviewRequest
import com.agentflow.mobile.core.network.dto.BotRoutineDto
import com.agentflow.mobile.core.network.dto.CreateBotRoutineRequestDto
import com.agentflow.mobile.core.network.dto.CreateBotRoutineResponseDto
import com.agentflow.mobile.core.network.dto.DeleteBotRoutineResponseDto
import com.agentflow.mobile.core.network.dto.ParseScheduleRequestDto
import com.agentflow.mobile.core.network.dto.ParseScheduleResponseDto
import com.agentflow.mobile.core.network.dto.RunBotRoutineRequestDto
import com.agentflow.mobile.core.network.dto.RunBotRoutineResponseDto
import com.agentflow.mobile.core.network.dto.ScheduleCalendarResponseDto
import com.agentflow.mobile.core.network.dto.ScheduleUpcomingDto
import com.agentflow.mobile.core.network.dto.BotRoutineMetaDto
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
import com.agentflow.mobile.core.network.dto.SchedulePreviewRequestDto
import com.agentflow.mobile.core.network.dto.SchedulePreviewResponseDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallRequestDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowDefinitionDto
import com.agentflow.mobile.core.network.dto.WorkflowDefinitionsResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowHandoffDto
import com.agentflow.mobile.core.network.dto.WorkflowRunDto
import com.agentflow.mobile.core.network.dto.WorkflowRunStepsResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowRunsResponseDto
import com.agentflow.mobile.data.mapper.DeskMappers
import java.io.IOException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class BotParityMappersAndReposTest {
    @Test
    fun mapsOutboundSendPreviewOnApprovalsAndBotDetailAndConnectorsAndTemplates() {
        val approval = DeskMappers.mapApproval(
            dto = BotApprovalDto(
                approvalId = "apr-send-1",
                status = "pending",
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
                scopes = listOf("channels:read", "chat:write"),
                boundBotCount = 2,
            ),
        )
        assertEquals(ExternalConnectorKind.SLACK, connector.kind)
        assertEquals(ExternalConnectorState.CONNECTED, connector.state)
        assertEquals("아웃바운드 소켓", connector.transportLabelKo)
        assertEquals(listOf("channels:read", "chat:write"), connector.scopes)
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
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, request: CompleteWorkflowHandoffRequestDto, includeDelegation: Int): Response<CompleteWorkflowHandoffResponseDto> {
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

            override suspend fun getWorkflowRuns(botId: String?, status: String?, limit: Int?, includeDelegation: Int): Response<WorkflowRunsResponseDto> =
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

            override suspend fun getWorkflowRunSteps(runId: String, includeDelegation: Int): Response<WorkflowRunStepsResponseDto> =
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
                val isPaused = request.paused == true
                lastRoutinePaused = isPaused
                return Response.success(
                    PatchBotRoutineResponseDto(
                        routineId = routineId,
                        botId = botId,
                        paused = isPaused,
                        state = if (isPaused) "paused" else "enabled",
                    ),
                )
            }

            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, request: CompleteWorkflowHandoffRequestDto, includeDelegation: Int): Response<CompleteWorkflowHandoffResponseDto> =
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
                meta = BotRoutineMetaDto(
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
            ): Response<PatchBotRoutineResponseDto> {
                val isPaused = request.paused == true
                return Response.success(
                    PatchBotRoutineResponseDto(
                        routine = BotRoutineDto(
                            routineId = routineId,
                            state = if (isPaused) "paused" else "enabled",
                            paused = isPaused,
                            watchDisabled = isPaused,
                            meta = BotRoutineMetaDto(
                                name = "매일 QA 점검",
                                scheduleExpr = "0 9 * * *",
                                scheduleKind = "cron",
                            ),
                        ),
                    ),
                )
            }
        }
        val ops = BotOperationsRepositoryImpl(hostRepo, api)
        val toggled = ops.toggleRoutinePaused("bot-1", "bot-1:uuid-1", true).getOrThrow()
        assertEquals("매일 QA 점검", toggled.title)
        assertEquals("0 9 * * *", toggled.cron)
        assertTrue(toggled.paused)
    }

    @Test
    fun scheduleCalendarParseCrudAndRunNowRoundTrip() = runTest {
        val hostRepo = FakeHostRepository()
        var createdDeepDrill = false
        var deletedId: String? = null
        val api = object : StubApiService() {
            override suspend fun getScheduleCalendar(
                tzOffsetMinutes: Int,
                upcomingLimit: Int,
            ): Response<ScheduleCalendarResponseDto> = Response.success(
                ScheduleCalendarResponseDto(
                    timezone = "Asia/Seoul",
                    routines = listOf(
                        BotRoutineDto(
                            routineId = "bot-1:rt-deep",
                            botId = "bot-1",
                            botName = "기능 감시 봇",
                            title = "업스트림 기능 비교",
                            promptMd = "신규 기능 비교 및 반영 제안",
                            scheduleMode = "daily",
                            timeOfDay = "22:00",
                            cron = "0 22 * * *",
                            scheduleSummary = "매일 22:00",
                            deepDrill = true,
                            paused = false,
                        ),
                    ),
                    upcoming = listOf(
                        ScheduleUpcomingDto(
                            routineId = "bot-1:rt-deep",
                            botId = "bot-1",
                            botName = "기능 감시 봇",
                            title = "업스트림 기능 비교",
                            scheduledAtMs = 1_796_400_000_000L,
                            status = "upcoming",
                            scheduleSummary = "매일 22:00",
                        ),
                    ),
                ),
            )

            override suspend fun parseSchedule(
                request: ParseScheduleRequestDto,
            ): Response<ParseScheduleResponseDto> = Response.success(
                ParseScheduleResponseDto(
                    title = "업스트림 기능 비교 분석",
                    promptMd = request.text,
                    scheduleMode = "daily",
                    timeOfDay = "22:00",
                    cron = "0 22 * * *",
                    timezone = "Asia/Seoul",
                    deepDrill = true,
                    scheduleSummary = "매일 22:00",
                ),
            )

            override suspend fun createBotRoutine(
                botId: String,
                request: CreateBotRoutineRequestDto,
            ): Response<CreateBotRoutineResponseDto> {
                createdDeepDrill = request.deepDrill
                return Response.success(
                    CreateBotRoutineResponseDto(
                        routineId = "$botId:rt-new",
                        botId = botId,
                        routine = BotRoutineDto(
                            routineId = "$botId:rt-new",
                            botId = botId,
                            title = request.title,
                            promptMd = request.promptMd,
                            cron = request.cron,
                            deepDrill = request.deepDrill,
                            paused = request.paused,
                        ),
                    ),
                )
            }

            override suspend fun deleteBotRoutine(
                botId: String,
                routineId: String,
            ): Response<DeleteBotRoutineResponseDto> {
                deletedId = routineId
                return Response.success(DeleteBotRoutineResponseDto(ok = true, deleted = true))
            }

            override suspend fun runBotRoutine(
                botId: String,
                routineId: String,
                request: RunBotRoutineRequestDto,
            ): Response<RunBotRoutineResponseDto> = Response.success(
                RunBotRoutineResponseDto(runId = "run-live-1", state = "RUNNING"),
            )
        }

        val ops = BotOperationsRepositoryImpl(hostRepo, api)
        val cal = ops.loadScheduleCalendar(540).getOrThrow()
        assertEquals(1, cal.routines.size)
        assertTrue(cal.routines.first().deepDrill)
        assertEquals("기능 감시 봇", cal.routines.first().botName)
        assertEquals(1, cal.upcoming.size)

        val parsed = ops.parseNaturalLanguageSchedule("매일 밤 10시 딥드릴로 업스트림 기능 비교 분석", 540).getOrThrow()
        assertTrue(parsed.deepDrill)
        assertEquals("0 22 * * *", parsed.cron)

        val created = ops.createRoutine(
            "bot-1",
            RoutineWriteSpec(
                title = parsed.title,
                promptMd = parsed.promptMd,
                cron = parsed.cron,
                deepDrill = true,
            ),
        ).getOrThrow()
        assertTrue(createdDeepDrill)
        assertTrue(created.deepDrill)

        val runId = ops.runRoutineNow("bot-1", created.routineId).getOrThrow()
        assertEquals("run-live-1", runId)

        ops.deleteRoutine("bot-1", created.routineId).getOrThrow()
        assertEquals(created.routineId, deletedId)

        val explicitOff = DeskMappers.mapBotRoutine(
            BotRoutineDto(
                routineId = "bot-1:rt-off",
                botId = "bot-1",
                title = "단일 패스 루틴",
                deepDrill = false,
                botExecutionMode = "rewrite_and_execute",
            ),
            "bot-1",
        )
        assertFalse(explicitOff.deepDrill)
    }

    @Test
    fun flexibleDaysOfWeekDecodesStringsAndIntsAndUpdateOmitsUnchangedFields() = runTest {
        val json = kotlinx.serialization.json.Json { ignoreUnknownKeys = true }
        val fromStrings = json.decodeFromString(
            BotRoutineDto.serializer(),
            """{"routineId":"rt-s","daysOfWeek":["fri","mon","wed","sun","일","7"]}""",
        )
        assertEquals(listOf(0, 1, 3, 5), fromStrings.daysOfWeek)

        val fromInts = json.decodeFromString(
            BotRoutineDto.serializer(),
            """{"routineId":"rt-i","daysOfWeek":[5,1,3,7]}""",
        )
        assertEquals(listOf(0, 1, 3, 5), fromInts.daysOfWeek)

        val hostRepo = FakeHostRepository()
        var capturedPatch: PatchBotRoutineRequestDto? = null
        val api = object : StubApiService() {
            override suspend fun patchBotRoutine(
                botId: String,
                routineId: String,
                request: PatchBotRoutineRequestDto,
            ): Response<PatchBotRoutineResponseDto> {
                capturedPatch = request
                return Response.success(
                    PatchBotRoutineResponseDto(
                        routineId = routineId,
                        botId = botId,
                        paused = true,
                        state = "paused",
                    ),
                )
            }
        }
        val ops = BotOperationsRepositoryImpl(hostRepo, api)
        ops.updateRoutine(
            botId = "bot-1",
            routineId = "rt-1",
            spec = RoutineWriteSpec(
                title = "제목만 변경",
                promptMd = "지침 유지",
                scheduleMode = "interval",
                timeOfDay = null,
                cron = null,
                timezone = "Asia/Seoul",
                paused = false,
                includePaused = false,
                includeSchedule = false,
                includeTimezone = false,
                includeDeepDrill = false,
            ),
        ).getOrThrow()
        assertEquals(null, capturedPatch?.paused)
        assertEquals(null, capturedPatch?.scheduleMode)
        assertEquals(null, capturedPatch?.timeOfDay)
        assertEquals(null, capturedPatch?.daysOfWeek)
        assertEquals(null, capturedPatch?.dayOfMonth)
        assertEquals(null, capturedPatch?.cron)
        assertEquals(null, capturedPatch?.timezone)
        assertEquals(null, capturedPatch?.timezoneRule)
        assertEquals(null, capturedPatch?.intervalMinutes)
        assertEquals(null, capturedPatch?.intervalHours)
        assertEquals(null, capturedPatch?.deepDrill)

        val legacyMapped = DeskMappers.mapBotRoutine(
            BotRoutineDto(routineId = "rt-leg", botId = "bot-1", title = "기존"),
            "bot-1",
        )
        assertEquals(null, legacyMapped.timezoneRule)
        assertEquals("legacy", legacyMapped.resolvedTimezoneRule)
        assertFalse(legacyMapped.isLocalTimezoneRule)

        ops.updateRoutine(
            botId = "bot-1",
            routineId = "rt-1",
            spec = RoutineWriteSpec(
                title = "무시됨",
                promptMd = "무시됨",
                timezoneRule = "local",
                includePaused = false,
                includeSchedule = false,
                includeTimezone = false,
                includeTimezoneRule = true,
                includeDeepDrill = false,
                includeMetadata = false,
            ),
        ).getOrThrow()
        assertEquals("local", capturedPatch?.timezoneRule)
        assertEquals(null, capturedPatch?.title)
        assertEquals(null, capturedPatch?.promptMd)
        assertEquals(null, capturedPatch?.paused)

        val capturedPreview = mutableListOf<SchedulePreviewRequestDto>()
        var previewStatus = 200
        var previewBody = SchedulePreviewResponseDto(
            timezoneRule = "local",
            timezone = "Asia/Seoul",
            nextRunsMs = listOf(1_000L, 2_000L, 3_000L),
        )
        var previewThrowsIo = false
        val previewApi = object : StubApiService() {
            override suspend fun previewSchedule(
                request: SchedulePreviewRequestDto,
            ): Response<SchedulePreviewResponseDto> {
                capturedPreview += request
                if (previewThrowsIo) throw java.io.IOException("network down")
                return if (previewStatus == 200) {
                    Response.success(previewBody)
                } else {
                    Response.error(
                        previewStatus,
                        """{"error":{"code":"not_found"}}""".toResponseBody("application/json".toMediaType()),
                    )
                }
            }
        }
        val previewOps = BotOperationsRepositoryImpl(hostRepo, previewApi)
        val okDaily = previewOps.previewSchedule(
            SchedulePreviewRequest(
                timezone = "Asia/Seoul",
                scheduleMode = "daily",
                timeOfDay = "09:00",
                daysOfWeek = listOf("1"),
                dayOfMonth = 15,
                intervalMinutes = 30,
                cron = "0 9 * * *",
            ),
        ).getOrThrow()
        assertEquals(listOf(1_000L, 2_000L, 3_000L), okDaily.nextRunsMs)
        assertEquals("09:00", capturedPreview.last().timeOfDay)
        assertEquals(null, capturedPreview.last().daysOfWeek)
        assertEquals(null, capturedPreview.last().dayOfMonth)
        assertEquals(null, capturedPreview.last().intervalMinutes)
        assertEquals(null, capturedPreview.last().cron)

        previewBody = SchedulePreviewResponseDto(
            timezoneRule = "local",
            timezone = "Asia/Kolkata",
            nextRunsMs = listOf(5_000L),
        )
        previewOps.previewSchedule(
            SchedulePreviewRequest(
                timezone = "Asia/Kolkata",
                scheduleMode = "weekly",
                timeOfDay = "09:00",
                daysOfWeek = listOf("3", "1", "7"),
            ),
        ).getOrThrow()
        assertEquals(listOf("3", "1", "0"), capturedPreview.last().daysOfWeek)

        previewBody = SchedulePreviewResponseDto(
            timezoneRule = "local",
            timezone = "UTC",
            nextRunsMs = listOf(5_000L, 4_000L),
        )
        val badOrder = previewOps.previewSchedule(
            SchedulePreviewRequest(timezone = "UTC", scheduleMode = "custom", cron = "*/15 2 * * *"),
        ).exceptionOrNull() as SchedulePreviewException
        assertEquals(SchedulePreviewFailureKind.INVALID, badOrder.kind)

        previewStatus = 404
        val oldServer = previewOps.previewSchedule(
            SchedulePreviewRequest(timezone = "UTC", scheduleMode = "interval", intervalMinutes = 30),
        ).exceptionOrNull() as SchedulePreviewException
        assertEquals(SchedulePreviewFailureKind.UNSUPPORTED, oldServer.kind)
        assertEquals(30, capturedPreview.last().intervalMinutes)
        assertEquals(null, capturedPreview.last().intervalHours)

        previewStatus = 200
        previewThrowsIo = true
        val offline = previewOps.previewSchedule(
            SchedulePreviewRequest(timezone = "UTC", scheduleMode = "custom", cron = "0 9 * * *"),
        ).exceptionOrNull() as SchedulePreviewException
        assertEquals(SchedulePreviewFailureKind.OFFLINE, offline.kind)

        val readonlyRepo = FakeHostRepository().also {
            it.activeProfile.value = it.activeProfile.value?.copy(scope = "mobile:readonly")
        }
        val readonlyOps = BotOperationsRepositoryImpl(readonlyRepo, previewApi)
        val beforeCalls = capturedPreview.size
        val forbidden = readonlyOps.previewSchedule(
            SchedulePreviewRequest(timezone = "UTC", scheduleMode = "custom", cron = "0 9 * * *"),
        ).exceptionOrNull() as SchedulePreviewException
        assertEquals(SchedulePreviewFailureKind.FORBIDDEN, forbidden.kind)
        assertEquals(beforeCalls, capturedPreview.size)

        listOf("UTC+05:30", "+01:00", "CET", "KST", "Etc/GMT-9").forEach { fixedTz ->
            val rejected = previewOps.previewSchedule(
                SchedulePreviewRequest(timezone = fixedTz, scheduleMode = "daily", timeOfDay = "09:00"),
            ).exceptionOrNull() as SchedulePreviewException
            assertEquals(SchedulePreviewFailureKind.INVALID, rejected.kind)
        }
        assertEquals(beforeCalls, capturedPreview.size)
    }

    @Test
    fun loadBotDetailKeepsSurvivingRunsAndMetadataWhenOneParallelStepFails() = runTest {
        val hostRepo = FakeHostRepository()
        val api = object : StubApiService() {
            override suspend fun getBotDetail(botId: String): Response<BotDetailResponseDto> =
                Response.success(
                    BotDetailResponseDto(
                        bot = BotDto(botId = botId, slug = botId, displayName = "리서치 봇", state = "active"),
                        capabilities = listOf(BotCapabilityDto(botId = botId, capability = "browser.read")),
                        routines = listOf(
                            BotRoutineDto(
                                routineId = "rt-1",
                                title = "아침 브리핑",
                                cron = "0 8 * * 1-5",
                                state = "enabled",
                                nextRunAtMs = 1_764_210_000_000L,
                            ),
                        ),
                    ),
                )

            override suspend fun getBotWorkflowDefinitions(botId: String): Response<WorkflowDefinitionsResponseDto> =
                throw IOException("definitions unavailable")

            override suspend fun getWorkflowRuns(
                botId: String?,
                status: String?,
                limit: Int?,
                includeDelegation: Int,
            ): Response<WorkflowRunsResponseDto> = Response.success(
                WorkflowRunsResponseDto(
                    workflows = listOf(
                        WorkflowRunDto(
                            workflowRunId = "wfr-fail",
                            workflowId = "wf-brief",
                            botId = botId ?: "bot-1",
                            status = "WAITING_HANDOFF",
                            stepCount = 2,
                            completedSteps = 1,
                            currentStepIndex = 1,
                        ),
                        WorkflowRunDto(
                            workflowRunId = "wfr-ok",
                            workflowId = "wf-brief",
                            botId = botId ?: "bot-1",
                            status = "WAITING_HANDOFF",
                            stepCount = 2,
                            completedSteps = 1,
                            currentStepIndex = 1,
                        ),
                    ),
                ),
            )

            override suspend fun getWorkflowRunSteps(
                runId: String,
                includeDelegation: Int,
            ): Response<WorkflowRunStepsResponseDto> {
                if (runId == "wfr-fail") {
                    throw IOException("steps unavailable")
                }
                return Response.success(
                    WorkflowRunStepsResponseDto(
                        handoffs = listOf(
                            WorkflowHandoffDto(
                                handoffId = "ho-ok",
                                workflowRunId = runId,
                                stepIndex = 1,
                                kind = "ask_owner",
                                goalJson = """{"question":"계속 진행할까요?"}""",
                                state = "dispatched",
                            ),
                        ),
                    ),
                )
            }
        }

        val detail = BotOperationsRepositoryImpl(hostRepo, api).loadBotDetail("bot-1").getOrThrow()
        assertEquals(1, detail.routines.size)
        assertEquals(2, detail.workflows.size)
        assertNull(detail.workflows.first { it.workflowRunId == "wfr-fail" }.pendingHandoff)
        assertEquals("ho-ok", detail.workflows.first { it.workflowRunId == "wfr-ok" }.pendingHandoff?.handoffId)
    }
}
