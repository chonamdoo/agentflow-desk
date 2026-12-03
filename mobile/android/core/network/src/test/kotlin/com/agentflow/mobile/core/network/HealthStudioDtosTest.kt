package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.BotSkillHealthSummaryDto
import com.agentflow.mobile.core.network.dto.CreateOncallReproPlanRequestDto
import com.agentflow.mobile.core.network.dto.HillClimbRunsResponseDto
import com.agentflow.mobile.core.network.dto.OncallReproPlanEnvelopeDto
import com.agentflow.mobile.core.network.dto.OncallReproRunsResponseDto
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HealthStudioDtosTest {

    private val json = NetworkModule.provideJson()

    @Test
    fun parsesBotSkillHealthSummaryPayloadAndIgnoresUnknownKeys() {
        val raw = """
            {
              "schemaVersion": "bot-skill-health/1",
              "generatedAt": "2026-12-03T08:00:00Z",
              "windowDays": 30,
              "bundledSkillCount": 14,
              "futureField": "ignored",
              "summary": {
                "windowDays": 30,
                "totalBots": 2,
                "healthyBots": 1,
                "degradedBots": 0,
                "failingBots": 1,
                "idleBots": 0,
                "totalPinnedSkills": 3,
                "openOrphanedMessages": 2,
                "overallCacheHitRatio": 0.625
              },
              "bots": [
                {
                  "botId": "bot-1",
                  "slug": "ops-bot",
                  "displayName": "운영 봇",
                  "state": "active",
                  "pinnedSkillCount": 2,
                  "totalAssistantMessages": 10,
                  "doneCount": 9,
                  "failedCount": 1,
                  "openCount": 0,
                  "successRate": 0.9,
                  "usageTurns": 12,
                  "inputTokens": 4500,
                  "cacheReadTokens": 7500,
                  "cacheWriteTokens": 500,
                  "cacheHitRatio": 0.6,
                  "estimatedCostUsd": 0.1234,
                  "healthStatus": "healthy"
                },
                {
                  "botId": "bot-2",
                  "slug": "idle-bot",
                  "displayName": "대기 봇",
                  "state": "paused",
                  "pinnedSkillCount": 1,
                  "totalAssistantMessages": 0,
                  "doneCount": 0,
                  "failedCount": 0,
                  "openCount": 0,
                  "successRate": null,
                  "usageTurns": 0,
                  "inputTokens": 0,
                  "cacheReadTokens": 0,
                  "cacheWriteTokens": 0,
                  "cacheHitRatio": null,
                  "estimatedCostUsd": 0.0,
                  "healthStatus": "idle"
                }
              ],
              "skills": [
                {
                  "skillId": "skill-triage",
                  "pinnedBotCount": 2,
                  "bundledPresent": true,
                  "activeBots": ["bot-1"],
                  "healthyBots": 1,
                  "failingBots": 0
                }
              ]
            }
        """.trimIndent()

        val dto = json.decodeFromString(BotSkillHealthSummaryDto.serializer(), raw)

        assertEquals("bot-skill-health/1", dto.schemaVersion)
        assertEquals(30, dto.windowDays)
        assertEquals(14, dto.bundledSkillCount)
        assertEquals(2, dto.summary.totalBots)
        assertEquals(0.625, dto.summary.overallCacheHitRatio ?: -1.0, 0.0001)
        assertEquals(2, dto.bots.size)
        assertEquals("healthy", dto.bots[0].healthStatus)
        assertNull(dto.bots[1].successRate)
        assertNull(dto.bots[1].cacheHitRatio)
        assertEquals(1, dto.skills.size)
        assertEquals("skill-triage", dto.skills[0].skillId)
        assertTrue(dto.skills[0].bundledPresent)
    }

    @Test
    fun parsesOncallReproRunsAndPlanEnvelopePayload() {
        val raw = """
            {
              "schemaVersion": "oncall-repro/1",
              "generatedAt": "2026-12-03T08:10:00Z",
              "total": 1,
              "awaitingApproval": 1,
              "approved": 0,
              "rejected": 0,
              "runs": [
                {
                  "schemaVersion": "oncall-repro/1",
                  "planId": "repro_abc123",
                  "createdAt": "2026-12-03T08:09:00Z",
                  "updatedAt": "2026-12-03T08:09:00Z",
                  "title": "봇 화면 503 장애",
                  "incidentSummary": "헬스 API 503 반환",
                  "surface": "android",
                  "severity": "high",
                  "baselineRef": "HEAD~1",
                  "targetRef": "main",
                  "affectedRoute": "/api/bots/health-summary",
                  "targetUrl": null,
                  "executionMode": "read_only_sandbox_plan",
                  "approvalStatus": "awaiting_owner_approval",
                  "decisionActor": null,
                  "decisionReason": null,
                  "decidedAt": null,
                  "signals": {
                    "httpStatuses": [503],
                    "errorClasses": ["ServiceUnavailable"],
                    "routes": ["/api/bots/health-summary"],
                    "selectors": [],
                    "candidateRefs": ["main"],
                    "featureMapJourneys": ["health_studio"]
                  },
                  "steps": [
                    {
                      "stepIndex": 1,
                      "id": "step-1",
                      "title": "기준 커밋 비교",
                      "tool": "git_diff_readonly",
                      "targetRef": "HEAD~1",
                      "actionSummary": "변경 파일 목록 확인",
                      "readOnly": true,
                      "requiresApproval": true,
                      "maxDurationSec": 30
                    }
                  ],
                  "evidenceReceipt": {
                    "specSha256": "deadbeef1234",
                    "redactionApplied": true,
                    "redactedFieldCount": 2,
                    "paidLlmCalls": 0,
                    "autoMutate": false,
                    "notAfRunDone": true,
                    "verifiedScope": ["redaction", "git_ref_validation"],
                    "unverifiedScope": ["live_sandbox_execution"]
                  }
                }
              ]
            }
        """.trimIndent()

        val dto = json.decodeFromString(OncallReproRunsResponseDto.serializer(), raw)

        assertEquals(1, dto.total)
        assertEquals(1, dto.awaitingApproval)
        val plan = dto.runs.single()
        assertEquals("repro_abc123", plan.planId)
        assertEquals("android", plan.surface)
        assertEquals("high", plan.severity)
        assertEquals("awaiting_owner_approval", plan.approvalStatus)
        assertEquals(listOf(503), plan.signals.httpStatuses)
        assertEquals(1, plan.steps.size)
        assertTrue(plan.evidenceReceipt.redactionApplied)
        assertEquals(2, plan.evidenceReceipt.redactedFieldCount)
        assertFalse(plan.evidenceReceipt.autoMutate)
        assertTrue(plan.evidenceReceipt.notAfRunDone)

        val envelopeRaw = """{"plan": {"planId": "repro_new", "title": "새 계획", "incidentSummary": "요약"}}"""
        val envelope = json.decodeFromString(OncallReproPlanEnvelopeDto.serializer(), envelopeRaw)
        assertEquals("repro_new", envelope.plan?.planId)
    }

    @Test
    fun serializesCreateOncallReproPlanRequestOmittingNullOptionalFields() {
        val request = CreateOncallReproPlanRequestDto(
            title = "로그인 오류",
            incidentSummary = "500 응답 발생",
            errorLog = null,
            surface = "web",
            baselineRef = "HEAD~1",
            targetRef = "main",
            affectedRoute = null,
        )

        val encoded = json.encodeToString(CreateOncallReproPlanRequestDto.serializer(), request)

        assertTrue(encoded.contains("\"title\":\"로그인 오류\""))
        assertTrue(encoded.contains("\"baselineRef\":\"HEAD~1\""))
        assertFalse(encoded.contains("\"errorLog\""))
        assertFalse(encoded.contains("\"affectedRoute\""))
    }

    @Test
    fun parsesHillClimbRunsResponsePayload() {
        val raw = """
            {
              "schemaVersion": "hill-climb-summary/1",
              "generatedAt": "2026-12-03T08:15:00Z",
              "hardMaxRoundsCap": 3,
              "offlineLayerZeroDefault": true,
              "totalRuns": 1,
              "passingRuns": 1,
              "escalatedRuns": 0,
              "runs": [
                {
                  "runId": "hc-20261203-01",
                  "skillId": "skill-review",
                  "skillVersion": "1.2.0",
                  "verdict": "PASS",
                  "baselineScore": 0.72,
                  "bestScore": 0.86,
                  "skillLift": 0.14,
                  "roundsExecuted": 2,
                  "maxRounds": 3,
                  "hardMaxRoundsCap": 3,
                  "cumulativeRoundsUsed": 2,
                  "paidLlmCalls": 0,
                  "benchmarkSha256": "abc999",
                  "blindAbWinner": "candidate",
                  "requiresOwnerApprovalToSwapPin": true,
                  "updatedAt": "2026-12-03T08:14:00Z",
                  "rounds": [
                    {
                      "roundNumber": 1,
                      "candidateLabel": "prompt_refinement_1",
                      "incumbentScore": 0.72,
                      "candidateScore": 0.80,
                      "scoreDelta": 0.08,
                      "accepted": true,
                      "reason": "strict_monotonic_gain",
                      "estimatedCostUsd": 0.0
                    }
                  ]
                }
              ]
            }
        """.trimIndent()

        val dto = json.decodeFromString(HillClimbRunsResponseDto.serializer(), raw)

        assertEquals(3, dto.hardMaxRoundsCap)
        assertTrue(dto.offlineLayerZeroDefault)
        assertEquals(1, dto.passingRuns)
        val run = dto.runs.single()
        assertEquals("PASS", run.verdict)
        assertEquals(0.14, run.skillLift, 0.0001)
        assertEquals("candidate", run.blindAbWinner)
        assertTrue(run.requiresOwnerApprovalToSwapPin)
        assertEquals(1, run.rounds.size)
        assertTrue(run.rounds[0].accepted)
    }
}
