package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable

@Serializable
data class BotHealthEntryDto(
    val botId: String = "",
    val slug: String = "",
    val displayName: String = "",
    val state: String = "",
    val pinnedSkillCount: Int = 0,
    val totalAssistantMessages: Long = 0L,
    val doneCount: Long = 0L,
    val failedCount: Long = 0L,
    val openCount: Long = 0L,
    val successRate: Double? = null,
    val usageTurns: Long = 0L,
    val inputTokens: Long = 0L,
    val cacheReadTokens: Long = 0L,
    val cacheWriteTokens: Long = 0L,
    val cacheHitRatio: Double? = null,
    val estimatedCostUsd: Double = 0.0,
    val healthStatus: String = "idle",
)

@Serializable
data class SkillHealthEntryDto(
    val skillId: String = "",
    val pinnedBotCount: Int = 0,
    val bundledPresent: Boolean = false,
    val activeBots: List<String> = emptyList(),
    val healthyBots: Int = 0,
    val failingBots: Int = 0,
)

@Serializable
data class BotSkillHealthTotalsDto(
    val windowDays: Int = 7,
    val totalBots: Int = 0,
    val healthyBots: Int = 0,
    val degradedBots: Int = 0,
    val failingBots: Int = 0,
    val idleBots: Int = 0,
    val totalPinnedSkills: Int = 0,
    val openOrphanedMessages: Long = 0L,
    val overallCacheHitRatio: Double? = null,
)

@Serializable
data class BotSkillHealthSummaryDto(
    val schemaVersion: String = "bot-skill-health/1",
    val generatedAt: String = "",
    val windowDays: Int = 7,
    val bundledSkillCount: Int = 0,
    val summary: BotSkillHealthTotalsDto = BotSkillHealthTotalsDto(),
    val bots: List<BotHealthEntryDto> = emptyList(),
    val skills: List<SkillHealthEntryDto> = emptyList(),
)

@Serializable
data class ParsedIncidentSignalsDto(
    val httpStatuses: List<Int> = emptyList(),
    val errorClasses: List<String> = emptyList(),
    val routes: List<String> = emptyList(),
    val selectors: List<String> = emptyList(),
    val candidateRefs: List<String> = emptyList(),
    val featureMapJourneys: List<String> = emptyList(),
)

@Serializable
data class ReproStepSpecDto(
    val stepIndex: Int = 0,
    val id: String = "",
    val title: String = "",
    val tool: String = "",
    val targetRef: String? = null,
    val actionSummary: String = "",
    val readOnly: Boolean = true,
    val requiresApproval: Boolean = true,
    val maxDurationSec: Int = 30,
)

@Serializable
data class ReproEvidenceReceiptDto(
    val specSha256: String = "",
    val redactionApplied: Boolean = false,
    val redactedFieldCount: Int = 0,
    val paidLlmCalls: Int = 0,
    val autoMutate: Boolean = false,
    val notAfRunDone: Boolean = true,
    val verifiedScope: List<String> = emptyList(),
    val unverifiedScope: List<String> = emptyList(),
)

@Serializable
data class OncallReproPlanDto(
    val schemaVersion: String = "oncall-repro/1",
    val planId: String = "",
    val createdAt: String = "",
    val updatedAt: String = "",
    val title: String = "",
    val incidentSummary: String = "",
    val surface: String = "web",
    val severity: String = "medium",
    val baselineRef: String = "HEAD~1",
    val targetRef: String = "main",
    val affectedRoute: String? = null,
    val targetUrl: String? = null,
    val executionMode: String = "read_only_sandbox_plan",
    val approvalStatus: String = "awaiting_owner_approval",
    val decisionActor: String? = null,
    val decisionReason: String? = null,
    val decidedAt: String? = null,
    val signals: ParsedIncidentSignalsDto = ParsedIncidentSignalsDto(),
    val steps: List<ReproStepSpecDto> = emptyList(),
    val evidenceReceipt: ReproEvidenceReceiptDto = ReproEvidenceReceiptDto(),
)

@Serializable
data class OncallReproRunsResponseDto(
    val schemaVersion: String = "oncall-repro/1",
    val generatedAt: String = "",
    val total: Int = 0,
    val awaitingApproval: Int = 0,
    val approved: Int = 0,
    val rejected: Int = 0,
    val runs: List<OncallReproPlanDto> = emptyList(),
)

@Serializable
data class CreateOncallReproPlanRequestDto(
    val title: String,
    val incidentSummary: String,
    val errorLog: String? = null,
    val surface: String? = null,
    val baselineRef: String? = null,
    val targetRef: String? = null,
    val affectedRoute: String? = null,
)

@Serializable
data class OncallReproPlanEnvelopeDto(
    val plan: OncallReproPlanDto? = null,
)

@Serializable
data class HillClimbRoundSummaryDto(
    val roundNumber: Int = 0,
    val candidateLabel: String = "",
    val incumbentScore: Double = 0.0,
    val candidateScore: Double = 0.0,
    val scoreDelta: Double = 0.0,
    val accepted: Boolean = false,
    val reason: String = "",
    val estimatedCostUsd: Double = 0.0,
)

@Serializable
data class HillClimbRunSummaryDto(
    val runId: String = "",
    val skillId: String = "",
    val skillVersion: String = "1.0.0",
    val verdict: String = "UNKNOWN",
    val baselineScore: Double = 0.0,
    val bestScore: Double = 0.0,
    val skillLift: Double = 0.0,
    val roundsExecuted: Int = 0,
    val maxRounds: Int = 3,
    val hardMaxRoundsCap: Int = 3,
    val cumulativeRoundsUsed: Int = 0,
    val paidLlmCalls: Int = 0,
    val benchmarkSha256: String? = null,
    val blindAbWinner: String? = null,
    val requiresOwnerApprovalToSwapPin: Boolean = true,
    val updatedAt: String? = null,
    val rounds: List<HillClimbRoundSummaryDto> = emptyList(),
)

@Serializable
data class HillClimbRunsResponseDto(
    val schemaVersion: String = "hill-climb-summary/1",
    val generatedAt: String = "",
    val hardMaxRoundsCap: Int = 3,
    val offlineLayerZeroDefault: Boolean = true,
    val totalRuns: Int = 0,
    val passingRuns: Int = 0,
    val escalatedRuns: Int = 0,
    val runs: List<HillClimbRunSummaryDto> = emptyList(),
)
