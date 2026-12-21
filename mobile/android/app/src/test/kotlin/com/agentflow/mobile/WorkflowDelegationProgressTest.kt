package com.agentflow.mobile.ui.screens

import com.agentflow.mobile.core.model.WorkflowDelegationProgress
import com.agentflow.mobile.core.model.WorkflowRunStatus
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.core.model.WorkflowStepKindRecord
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.WorkflowRunDto
import com.agentflow.mobile.core.network.dto.WorkflowRunsResponseDto
import com.agentflow.mobile.data.mapper.DeskMappers
import kotlinx.serialization.decodeFromString
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test

class WorkflowDelegationProgressTest {
    private val json = NetworkModule.provideJson()

    @Test
    fun legacyRunningWithoutProgress() {
        val raw = """
            {
              "workflowRunId": "wfr_legacy",
              "workflowId": "wf_1",
              "botId": "bot_1",
              "status": "RUNNING",
              "stepCount": 3,
              "completedSteps": 1,
              "currentStepIndex": 1,
              "updatedAt": 1764210000000
            }
        """.trimIndent()

        val dto = json.decodeFromString<WorkflowRunDto>(raw)
        val run = DeskMappers.mapWorkflowRun(dto)

        assertEquals(WorkflowRunStatus.RUNNING, run.status)
        assertNull(run.delegation)
        assertNull(run.verifiedStepIndexes)
        assertEquals("실행 중", workflowRunProgressLabel(run))
    }

    @Test
    fun runningWithPendingDelegation() {
        val raw = """
            {
              "workflowRunId": "wfr_pending",
              "workflowId": "wf_1",
              "botId": "bot_1",
              "status": "RUNNING",
              "stepCount": 3,
              "completedSteps": 1,
              "currentStepIndex": 1,
              "delegation": {
                "stepIndex": 1,
                "generation": 1,
                "delegationStatus": "PENDING",
                "verificationPending": false
              },
              "verifiedStepIndexes": []
            }
        """.trimIndent()

        val run = DeskMappers.mapWorkflowRun(json.decodeFromString<WorkflowRunDto>(raw))

        assertEquals(WorkflowRunStatus.RUNNING, run.status)
        assertNull(run.delegation?.afRunId)
        assertEquals("PENDING", run.delegation?.delegationStatus)
        assertFalse(run.delegation?.verificationPending ?: true)
        assertEquals("코딩 위임 제출 준비", workflowRunProgressLabel(run))
    }

    @Test
    fun runningWithVerificationPending() {
        val raw = """
            {
              "workflowRunId": "wfr_verify",
              "workflowId": "wf_1",
              "botId": "bot_1",
              "status": "RUNNING",
              "stepCount": 3,
              "completedSteps": 1,
              "currentStepIndex": 1,
              "delegation": {
                "stepIndex": 1,
                "generation": 2,
                "delegationStatus": "RUNNING",
                "afRunId": "af_run_42",
                "verificationPending": true
              },
              "verifiedStepIndexes": [0]
            }
        """.trimIndent()

        val run = DeskMappers.mapWorkflowRun(json.decodeFromString<WorkflowRunDto>(raw))

        assertEquals(WorkflowRunStatus.RUNNING, run.status)
        assertEquals("af_run_42", run.delegation?.afRunId)
        assertEquals(true, run.delegation?.verificationPending)
        assertEquals("코딩 완료 검증 대기", workflowRunProgressLabel(run))
    }

    @Test
    fun unknownNestedStatusPreservesRunning() {
        val raw = """
            {
              "workflowRunId": "wfr_future",
              "workflowId": "wf_1",
              "botId": "bot_1",
              "status": "RUNNING",
              "stepCount": 2,
              "completedSteps": 0,
              "currentStepIndex": 0,
              "delegation": {
                "stepIndex": 0,
                "generation": 1,
                "delegationStatus": "QUEUED_ON_REMOTE_RUNNER",
                "verificationPending": false
              }
            }
        """.trimIndent()

        val run = DeskMappers.mapWorkflowRun(json.decodeFromString<WorkflowRunDto>(raw))

        assertEquals(WorkflowRunStatus.RUNNING, run.status)
        assertEquals("QUEUED_ON_REMOTE_RUNNER", run.delegation?.delegationStatus)
        assertEquals("실행 중", workflowRunProgressLabel(run))
    }

    @Test
    fun unknownFieldsAreIgnored() {
        val raw = """
            {
              "workflows": [
                {
                  "workflowRunId": "wfr_extra",
                  "workflowId": "wf_1",
                  "botId": "bot_1",
                  "status": "RUNNING",
                  "stepCount": 3,
                  "completedSteps": 1,
                  "currentStepIndex": 1,
                  "futureTopLevel": {"nested": [1, 2, 3]},
                  "delegation": {
                    "stepIndex": 1,
                    "generation": 1,
                    "delegationStatus": "SUBMITTED",
                    "afRunId": "af_run_99",
                    "verificationPending": false,
                    "futureDelegationFlag": true
                  },
                  "verifiedStepIndexes": [0]
                }
              ],
              "futureEnvelope": "ignored"
            }
        """.trimIndent()

        val envelope = json.decodeFromString<WorkflowRunsResponseDto>(raw)
        val run = DeskMappers.mapWorkflowRun(envelope.workflows.single())

        assertEquals(WorkflowRunStatus.RUNNING, run.status)
        assertEquals("af_run_99", run.delegation?.afRunId)
        assertEquals(listOf(0), run.verifiedStepIndexes)
        assertEquals("코딩 실행 중", workflowRunProgressLabel(run))
    }

    @Test
    fun needsYouAndWaitingHandoffHaveDifferentLabels() {
        val waiting = WorkflowRunSummary(
            workflowRunId = "wfr_wait",
            workflowId = "wf_1",
            botId = "bot_1",
            status = WorkflowRunStatus.WAITING_HANDOFF,
            stepCount = 3,
            completedSteps = 1,
            currentStepIndex = 1,
        )
        val needsYou = waiting.copy(
            workflowRunId = "wfr_needs",
            status = WorkflowRunStatus.NEEDS_YOU,
            delegation = WorkflowDelegationProgress(
                stepIndex = 1,
                generation = 1,
                delegationStatus = "NEEDS_YOU",
                reason = "observation_unavailable",
            ),
        )

        val waitingLabel = workflowRunProgressLabel(waiting)
        val needsLabel = workflowRunProgressLabel(needsYou)

        assertEquals("승인 대기", waitingLabel)
        assertEquals("확인 필요", needsLabel)
        assertNotEquals(waitingLabel, needsLabel)
    }

    @Test
    fun verifiedIndexesSurviveMapping() {
        val singleStepRaw = """
            {
              "workflowRunId": "wfr_verified_single",
              "workflowId": "wf_1",
              "botId": "bot_1",
              "status": "SUCCEEDED",
              "stepCount": 1,
              "completedSteps": 1,
              "currentStepIndex": 1,
              "verifiedStepIndexes": [0]
            }
        """.trimIndent()
        val partialRaw = """
            {
              "workflowRunId": "wfr_verified_partial",
              "workflowId": "wf_1",
              "botId": "bot_1",
              "status": "SUCCEEDED",
              "stepCount": 2,
              "completedSteps": 2,
              "currentStepIndex": 2,
              "verifiedStepIndexes": [0]
            }
        """.trimIndent()

        val singleRun = DeskMappers.mapWorkflowRun(json.decodeFromString<WorkflowRunDto>(singleStepRaw))
        val partialRun = DeskMappers.mapWorkflowRun(json.decodeFromString<WorkflowRunDto>(partialRaw))

        assertEquals(WorkflowRunStatus.SUCCEEDED, singleRun.status)
        assertEquals(listOf(0), singleRun.verifiedStepIndexes)
        assertEquals("코딩 검증 완료", workflowRunProgressLabel(singleRun))
        assertEquals("기록상 완료 · 코딩 검증 미확인", workflowRunProgressLabel(partialRun))
        assertEquals(
            "코딩 검증 완료",
            workflowRunProgressLabel(
                partialRun,
                steps = listOf(
                    WorkflowStepKindRecord(stepIndex = 0, kind = "delegate_af"),
                    WorkflowStepKindRecord(stepIndex = 1, kind = "ask_owner"),
                ),
            ),
        )
        assertEquals(
            "기록상 완료 · 코딩 검증 미확인",
            workflowRunProgressLabel(
                partialRun,
                steps = listOf(
                    WorkflowStepKindRecord(stepIndex = 0, kind = "delegate_af"),
                    WorkflowStepKindRecord(stepIndex = 1, kind = "delegate_af"),
                ),
            ),
        )
    }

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
    fun approvalDoesNotIncreaseProgress() {
        val beforeApproval = WorkflowRunSummary(
            workflowRunId = "wfr_approve",
            workflowId = "wf_1",
            botId = "bot_1",
            status = WorkflowRunStatus.WAITING_HANDOFF,
            stepCount = 3,
            completedSteps = 1,
            currentStepIndex = 1,
        )
        val afterApprovalRaw = """
            {
              "workflowRunId": "wfr_approve",
              "workflowId": "wf_1",
              "botId": "bot_1",
              "status": "RUNNING",
              "stepCount": 3,
              "completedSteps": 1,
              "currentStepIndex": 1,
              "delegation": {
                "stepIndex": 1,
                "generation": 1,
                "delegationStatus": "PENDING",
                "verificationPending": false
              },
              "verifiedStepIndexes": []
            }
        """.trimIndent()

        val afterApproval = DeskMappers.mapWorkflowRun(json.decodeFromString<WorkflowRunDto>(afterApprovalRaw))

        assertEquals(beforeApproval.completedSteps, afterApproval.completedSteps)
        assertEquals(beforeApproval.progressFraction, afterApproval.progressFraction, 0.0001f)
        assertEquals(WorkflowRunStatus.RUNNING, afterApproval.status)
        assertEquals("코딩 위임 제출 준비", workflowRunProgressLabel(afterApproval))
    }

    @Test
    fun mismatchedStepDelegationFallsBackToGeneralRunning() {
        val staleStep = WorkflowRunSummary(
            workflowRunId = "wfr_stale_step",
            workflowId = "wf_1",
            botId = "bot_1",
            status = WorkflowRunStatus.RUNNING,
            stepCount = 3,
            completedSteps = 2,
            currentStepIndex = 2,
            delegation = WorkflowDelegationProgress(
                stepIndex = 1,
                generation = 1,
                delegationStatus = "RUNNING",
                verificationPending = true,
            ),
        )

        assertEquals("실행 중", workflowRunProgressLabel(staleStep))
    }

    @Test
    fun failedStepChecksActiveStepAndRunningPreservesTopLevelPrecedence() {
        val failedActive = WorkflowRunSummary(
            workflowRunId = "wfr_fail_active",
            workflowId = "wf_1",
            botId = "bot_1",
            status = WorkflowRunStatus.FAILED,
            stepCount = 2,
            completedSteps = 1,
            currentStepIndex = 1,
            delegation = WorkflowDelegationProgress(
                stepIndex = 1,
                generation = 1,
                delegationStatus = "FAILED",
            ),
        )
        val failedStale = failedActive.copy(
            workflowRunId = "wfr_fail_stale",
            delegation = WorkflowDelegationProgress(
                stepIndex = 0,
                generation = 1,
                delegationStatus = "FAILED",
            ),
        )
        val runningNestedTerminal = WorkflowRunSummary(
            workflowRunId = "wfr_run_nested_fail",
            workflowId = "wf_1",
            botId = "bot_1",
            status = WorkflowRunStatus.RUNNING,
            stepCount = 2,
            completedSteps = 0,
            currentStepIndex = 0,
            delegation = WorkflowDelegationProgress(
                stepIndex = 0,
                generation = 1,
                delegationStatus = "FAILED",
            ),
        )

        assertEquals("코딩 위임 실패", workflowRunProgressLabel(failedActive))
        assertEquals("실패", workflowRunProgressLabel(failedStale))
        assertEquals("실행 중", workflowRunProgressLabel(runningNestedTerminal))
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
