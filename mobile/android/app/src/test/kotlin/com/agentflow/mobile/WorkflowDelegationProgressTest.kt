package com.agentflow.mobile.ui.screens

import com.agentflow.mobile.core.model.WorkflowRunStatus
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.WorkflowRunsResponseDto
import com.agentflow.mobile.data.mapper.DeskMappers
import kotlinx.serialization.decodeFromString
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

class WorkflowDelegationProgressTest {
    private val json = NetworkModule.provideJson()

    @Test
    fun legacySuccessDoesNotClaimVerification() {
        val legacySuccess = WorkflowRunSummary(
            workflowRunId = "wfr_old_ok",
            workflowId = "wf_1",
            botId = "bot_1",
            status = WorkflowRunStatus.SUCCEEDED,
            stepCount = 2,
            completedSteps = 2,
            currentStepIndex = 2,
            delegation = null,
            verifiedStepIndexes = null,
        )
        val unverifiedDelegationSuccess = legacySuccess.copy(
            workflowRunId = "wfr_unverified",
            delegation = null,
            verifiedStepIndexes = emptyList(),
        )
        val invalidBoundsSuccess = legacySuccess.copy(
            workflowRunId = "wfr_oob",
            stepCount = 0,
            delegation = null,
            verifiedStepIndexes = listOf(0),
        )

        assertEquals("완료", workflowRunProgressLabel(legacySuccess))
        assertFalse(workflowRunProgressLabel(legacySuccess).contains("검증 완료"))
        assertEquals("기록상 완료 · 코딩 검증 미확인", workflowRunProgressLabel(unverifiedDelegationSuccess))
        assertEquals("기록상 완료 · 코딩 검증 미확인", workflowRunProgressLabel(invalidBoundsSuccess))
    }

    @Test
    fun malformedDelegationBlockDropsOnlyBlockWithoutBreakingList() {
        val raw = """
            {
              "workflows": [
                {
                  "workflowRunId": "wfr_partial",
                  "workflowId": "wf_1",
                  "botId": "bot_1",
                  "status": "RUNNING",
                  "stepCount": 2,
                  "completedSteps": 0,
                  "currentStepIndex": 0,
                  "delegation": {
                    "verificationPending": true
                  }
                }
              ]
            }
        """.trimIndent()

        val envelope = json.decodeFromString<WorkflowRunsResponseDto>(raw)
        val run = DeskMappers.mapWorkflowRun(envelope.workflows.single())

        assertEquals(WorkflowRunStatus.RUNNING, run.status)
        assertNull(run.delegation)
        assertEquals("실행 중", workflowRunProgressLabel(run))
    }
}
