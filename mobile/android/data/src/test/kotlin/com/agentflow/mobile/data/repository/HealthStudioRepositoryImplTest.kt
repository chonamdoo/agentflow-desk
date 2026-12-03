package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotHealthStatus
import com.agentflow.mobile.core.model.CreateOncallReproPlanDraft
import com.agentflow.mobile.core.model.HillClimbVerdict
import com.agentflow.mobile.core.model.IncidentSeverity
import com.agentflow.mobile.core.model.ReproApprovalStatus
import com.agentflow.mobile.core.model.ReproSurface
import com.agentflow.mobile.core.network.dto.BotHealthEntryDto
import com.agentflow.mobile.core.network.dto.BotSkillHealthSummaryDto
import com.agentflow.mobile.core.network.dto.BotSkillHealthTotalsDto
import com.agentflow.mobile.core.network.dto.CreateOncallReproPlanRequestDto
import com.agentflow.mobile.core.network.dto.HillClimbRoundSummaryDto
import com.agentflow.mobile.core.network.dto.HillClimbRunSummaryDto
import com.agentflow.mobile.core.network.dto.HillClimbRunsResponseDto
import com.agentflow.mobile.core.network.dto.OncallReproPlanDto
import com.agentflow.mobile.core.network.dto.OncallReproPlanEnvelopeDto
import com.agentflow.mobile.core.network.dto.OncallReproRunsResponseDto
import com.agentflow.mobile.core.network.dto.ReproEvidenceReceiptDto
import com.agentflow.mobile.core.network.dto.SkillHealthEntryDto
import com.agentflow.mobile.domain.repository.HealthStudioException
import com.agentflow.mobile.domain.repository.HealthStudioFailureKind
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.SerializationException
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class HealthStudioRepositoryImplTest {

    private fun jsonError(status: Int, code: String, message: String = "error"): Response<Nothing> =
        Response.error(
            status,
            """{"error":{"code":"$code","message":"$message"}}""".toResponseBody("application/json".toMediaType()),
        )

    @Test
    fun fetchBotSkillHealthSummaryClampsDaysAndSanitizesNumbers() = runTest {
        var requestedDays = -1
        val api = object : StubApiService() {
            override suspend fun getBotSkillHealthSummary(days: Int): Response<BotSkillHealthSummaryDto> {
                requestedDays = days
                return Response.success(
                    BotSkillHealthSummaryDto(
                        windowDays = days,
                        bundledSkillCount = 8,
                        summary = BotSkillHealthTotalsDto(
                            windowDays = days,
                            totalBots = 2,
                            healthyBots = 1,
                            failingBots = 1,
                            overallCacheHitRatio = Double.NaN,
                        ),
                        bots = listOf(
                            BotHealthEntryDto(
                                botId = "b-1",
                                slug = "coder",
                                displayName = "",
                                state = "active",
                                successRate = 1.5,
                                cacheHitRatio = -0.2,
                                estimatedCostUsd = Double.POSITIVE_INFINITY,
                                healthStatus = "failing",
                            ),
                        ),
                        skills = listOf(
                            SkillHealthEntryDto(
                                skillId = "sk-1",
                                pinnedBotCount = 1,
                                bundledPresent = false,
                                activeBots = listOf("b-1"),
                                healthyBots = 0,
                                failingBots = 1,
                            ),
                        ),
                    ),
                )
            }
        }
        val repo = HealthStudioRepositoryImpl(FakeHostRepository(), api)

        val result = repo.fetchBotSkillHealthSummary(days = 365)

        assertTrue(result.isSuccess)
        assertEquals(90, requestedDays)
        val summary = result.getOrThrow()
        assertEquals(90, summary.windowDays)
        assertNull(summary.summary.overallCacheHitRatio)
        val bot = summary.bots.single()
        assertEquals("coder", bot.displayName)
        assertEquals(BotHealthStatus.FAILING, bot.healthStatus)
        assertEquals(1.0, bot.successRate ?: -1.0, 0.0001)
        assertEquals(0.0, bot.cacheHitRatio ?: -1.0, 0.0001)
        assertEquals(0.0, bot.estimatedCostUsd, 0.0001)
        assertEquals(1, summary.failingSkills.size)
    }

    @Test
    fun fetchOncallReproRunsMapsCapabilityUnavailable503Cleanly() = runTest {
        val api = object : StubApiService() {
            override suspend fun getOncallReproRuns(limit: Int): Response<OncallReproRunsResponseDto> =
                Response.error(
                    503,
                    """{"error":{"code":"capability_unavailable","message":"AFDESK_B_OFF=1"}}"""
                        .toResponseBody("application/json".toMediaType()),
                )
        }
        val repo = HealthStudioRepositoryImpl(FakeHostRepository(), api)

        val result = repo.fetchOncallReproRuns()

        assertTrue(result.isFailure)
        val err = result.exceptionOrNull() as HealthStudioException
        assertEquals(HealthStudioFailureKind.CAPABILITY_UNAVAILABLE, err.kind)
        assertEquals("capability_unavailable", err.code)
        assertEquals(503, err.httpStatus)
        assertTrue(err.message.contains("꺼져 있습니다"))
    }

    @Test
    fun createOncallReproPlanFailsFastOnInvalidDraftWithoutCallingApi() = runTest {
        var apiCalled = false
        val api = object : StubApiService() {
            override suspend fun createOncallReproPlan(
                request: CreateOncallReproPlanRequestDto,
            ): Response<OncallReproPlanEnvelopeDto> {
                apiCalled = true
                return Response.success(OncallReproPlanEnvelopeDto())
            }
        }
        val repo = HealthStudioRepositoryImpl(FakeHostRepository(), api)

        val emptyResult = repo.createOncallReproPlan(
            CreateOncallReproPlanDraft(title = "  ", incidentSummary = "", errorLog = ""),
        )
        assertTrue(emptyResult.isFailure)
        assertEquals(false, apiCalled)
        assertEquals(
            HealthStudioFailureKind.VALIDATION,
            (emptyResult.exceptionOrNull() as HealthStudioException).kind,
        )

        val badRefResult = repo.createOncallReproPlan(
            CreateOncallReproPlanDraft(
                title = "500 오류",
                incidentSummary = "요약",
                baselineRef = "../escape",
            ),
        )
        assertTrue(badRefResult.isFailure)
        assertEquals(false, apiCalled)
        assertEquals(
            HealthStudioFailureKind.VALIDATION,
            (badRefResult.exceptionOrNull() as HealthStudioException).kind,
        )
    }

    @Test
    fun createOncallReproPlanHandles403ForbiddenAnd401Unauthorized() = runTest {
        val forbiddenApi = object : StubApiService() {
            override suspend fun createOncallReproPlan(
                request: CreateOncallReproPlanRequestDto,
            ): Response<OncallReproPlanEnvelopeDto> = Response.error(
                403,
                """{"error":{"code":"forbidden","message":"mobile:readonly"}}"""
                    .toResponseBody("application/json".toMediaType()),
            )
        }
        val forbiddenRepo = HealthStudioRepositoryImpl(FakeHostRepository(), forbiddenApi)
        val draft = CreateOncallReproPlanDraft(
            title = "503 오류",
            incidentSummary = "재현 초안",
            surface = ReproSurface.ANDROID,
        )

        val forbiddenResult = forbiddenRepo.createOncallReproPlan(draft)
        assertTrue(forbiddenResult.isFailure)
        val err = forbiddenResult.exceptionOrNull() as HealthStudioException
        assertEquals(HealthStudioFailureKind.FORBIDDEN, err.kind)
        assertEquals(403, err.httpStatus)

        val unauthorizedApi = object : StubApiService() {
            override suspend fun createOncallReproPlan(
                request: CreateOncallReproPlanRequestDto,
            ): Response<OncallReproPlanEnvelopeDto> = Response.error(
                401,
                """{"error":{"code":"unauthorized","message":"expired"}}"""
                    .toResponseBody("application/json".toMediaType()),
            )
        }
        val unauthorizedRepo = HealthStudioRepositoryImpl(FakeHostRepository(), unauthorizedApi)
        val unauthorizedResult = unauthorizedRepo.createOncallReproPlan(draft)
        assertTrue(unauthorizedResult.exceptionOrNull() is UnauthorizedSessionException)
    }

    @Test
    fun createOncallReproPlanMapsCreatedPlanAndRedactionReceipt() = runTest {
        var sentRequest: CreateOncallReproPlanRequestDto? = null
        val api = object : StubApiService() {
            override suspend fun createOncallReproPlan(
                request: CreateOncallReproPlanRequestDto,
            ): Response<OncallReproPlanEnvelopeDto> {
                sentRequest = request
                return Response.success(
                    OncallReproPlanEnvelopeDto(
                        plan = OncallReproPlanDto(
                            planId = "plan-77",
                            title = request.title,
                            incidentSummary = request.incidentSummary,
                            surface = "android",
                            severity = "critical",
                            baselineRef = request.baselineRef ?: "HEAD~1",
                            targetRef = request.targetRef ?: "main",
                            approvalStatus = "awaiting_owner_approval",
                            evidenceReceipt = ReproEvidenceReceiptDto(
                                specSha256 = "sha-77",
                                redactionApplied = true,
                                redactedFieldCount = 1,
                                paidLlmCalls = 0,
                                autoMutate = false,
                                notAfRunDone = true,
                            ),
                        ),
                    ),
                )
            }
        }
        val repo = HealthStudioRepositoryImpl(FakeHostRepository(), api)

        val result = repo.createOncallReproPlan(
            CreateOncallReproPlanDraft(
                title = "  Android 크래시  ",
                incidentSummary = "  탭 전환 시 오류  ",
                errorLog = "HTTP 503",
                surface = ReproSurface.ANDROID,
                baselineRef = "HEAD~2",
                targetRef = "feat/195",
                affectedRoute = "/bots",
            ),
        )

        assertTrue(result.isSuccess)
        assertEquals("Android 크래시", sentRequest?.title)
        assertEquals("android", sentRequest?.surface)
        assertEquals("HEAD~2", sentRequest?.baselineRef)
        assertEquals("feat/195", sentRequest?.targetRef)
        val plan = result.getOrThrow()
        assertEquals("plan-77", plan.planId)
        assertEquals(ReproSurface.ANDROID, plan.surface)
        assertEquals(IncidentSeverity.CRITICAL, plan.severity)
        assertEquals(ReproApprovalStatus.AWAITING_OWNER_APPROVAL, plan.approvalStatus)
        assertTrue(plan.evidenceReceipt.redactionApplied)
    }

    @Test
    fun fetchHillClimbRunsEnforcesHardRoundCapAndMapsVerdict() = runTest {
        val api = object : StubApiService() {
            override suspend fun getHillClimbRuns(limit: Int): Response<HillClimbRunsResponseDto> =
                Response.success(
                    HillClimbRunsResponseDto(
                        hardMaxRoundsCap = 9,
                        totalRuns = 1,
                        passingRuns = 0,
                        escalatedRuns = 1,
                        runs = listOf(
                            HillClimbRunSummaryDto(
                                runId = "hc-1",
                                skillId = "skill-alpha",
                                skillVersion = "1.0.0",
                                verdict = "ESCALATE_STEP_BACK",
                                baselineScore = 0.6,
                                bestScore = 0.65,
                                skillLift = 0.05,
                                roundsExecuted = 5,
                                maxRounds = 5,
                                hardMaxRoundsCap = 5,
                                cumulativeRoundsUsed = 3,
                                blindAbWinner = "candidate",
                                requiresOwnerApprovalToSwapPin = true,
                                rounds = List(5) { idx ->
                                    HillClimbRoundSummaryDto(
                                        roundNumber = idx + 1,
                                        candidateLabel = "cand-${idx + 1}",
                                        incumbentScore = 0.6,
                                        candidateScore = 0.65,
                                        scoreDelta = 0.05,
                                        accepted = idx == 0,
                                    )
                                },
                            ),
                        ),
                    ),
                )
        }
        val repo = HealthStudioRepositoryImpl(FakeHostRepository(), api)

        val report = repo.fetchHillClimbRuns().getOrThrow()

        assertEquals(3, report.hardMaxRoundsCap)
        val run = report.runs.single()
        assertEquals(HillClimbVerdict.ESCALATE_STEP_BACK, run.verdict)
        assertEquals(3, run.roundsExecuted)
        assertEquals(3, run.rounds.size)
        assertEquals("후보안 우세", run.blindAbWinnerLabelKo)
    }

    @Test
    fun failsWithHostNotConnectedWhenNoHostIsPaired() = runTest {
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = null
        val repo = HealthStudioRepositoryImpl(hostRepo, StubApiService())

        val result = repo.fetchBotSkillHealthSummary()

        assertTrue(result.exceptionOrNull() is HostNotConnectedException)
    }

    @Test
    fun mapsBootHold409AndSanitizesNetworkAndSerializationExceptions() = runTest {
        val bootHoldApi = object : StubApiService() {
            override suspend fun createOncallReproPlan(
                request: CreateOncallReproPlanRequestDto,
            ): Response<OncallReproPlanEnvelopeDto> = Response.error(
                409,
                """{"error":{"code":"host_boot_hold","message":"boot hold"}}"""
                    .toResponseBody("application/json".toMediaType()),
            )
        }
        val draft = CreateOncallReproPlanDraft(title = "장애", incidentSummary = "요약")
        val bootHoldResult = HealthStudioRepositoryImpl(FakeHostRepository(), bootHoldApi)
            .createOncallReproPlan(draft)
        val bootHoldErr = bootHoldResult.exceptionOrNull() as HealthStudioException
        assertEquals(HealthStudioFailureKind.BOOT_HOLD, bootHoldErr.kind)
        assertEquals(409, bootHoldErr.httpStatus)

        val ioApi = object : StubApiService() {
            override suspend fun getBotSkillHealthSummary(days: Int): Response<BotSkillHealthSummaryDto> {
                throw IOException("Failed to connect to /100.64.0.1:4141")
            }
        }
        val ioErr = HealthStudioRepositoryImpl(FakeHostRepository(), ioApi)
            .fetchBotSkillHealthSummary()
            .exceptionOrNull() as HealthStudioException
        assertEquals(HealthStudioFailureKind.SERVER_OR_NETWORK, ioErr.kind)
        assertEquals("network_error", ioErr.code)
        assertTrue(ioErr.message.contains("네트워크"))
        assertTrue(!ioErr.message.contains("100.64.0.1"))

        val serializationApi = object : StubApiService() {
            override suspend fun getHillClimbRuns(limit: Int): Response<HillClimbRunsResponseDto> {
                throw SerializationException("Unexpected JSON token at offset 12")
            }
        }
        val serErr = HealthStudioRepositoryImpl(FakeHostRepository(), serializationApi)
            .fetchHillClimbRuns()
            .exceptionOrNull() as HealthStudioException
        assertEquals(HealthStudioFailureKind.SERVER_OR_NETWORK, serErr.kind)
        assertEquals("invalid_response", serErr.code)
        assertTrue(serErr.message.contains("응답 형식"))
    }
}
