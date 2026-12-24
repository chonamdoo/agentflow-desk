package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.CreateOncallReproPlanDraft
import com.agentflow.mobile.core.model.IncidentSeverity
import com.agentflow.mobile.core.model.ReproApprovalStatus
import com.agentflow.mobile.core.model.ReproSurface
import com.agentflow.mobile.core.network.dto.CreateOncallReproPlanRequestDto
import com.agentflow.mobile.core.network.dto.OncallReproPlanDto
import com.agentflow.mobile.core.network.dto.OncallReproPlanEnvelopeDto
import com.agentflow.mobile.core.network.dto.ReproEvidenceReceiptDto
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class HealthStudioRepositoryImplTest {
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
}
