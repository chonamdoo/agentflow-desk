package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.ExternalConnectorState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.BotApprovalDto
import com.agentflow.mobile.core.model.RoutineWriteSpec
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
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffRequestDto
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffResponseDto
import com.agentflow.mobile.core.network.dto.ExternalConnectorStatusDto
import com.agentflow.mobile.core.network.dto.OutboundSendPreviewDto
import com.agentflow.mobile.core.network.dto.PatchBotRequestDto
import com.agentflow.mobile.core.network.dto.PatchBotResponseDto
import com.agentflow.mobile.core.network.dto.PatchBotRoutineRequestDto
import com.agentflow.mobile.core.network.dto.PatchBotRoutineResponseDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallRequestDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallResponseDto
import com.agentflow.mobile.data.mapper.DeskMappers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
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
}
