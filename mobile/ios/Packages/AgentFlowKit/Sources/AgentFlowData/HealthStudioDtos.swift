import AgentFlowDomain
import Foundation

public struct BotHealthEntryDTO: Decodable, Sendable {
    public let botId: String
    public let slug: String
    public let displayName: String
    public let state: String
    public let pinnedSkillCount: Int
    public let totalAssistantMessages: Int
    public let doneCount: Int
    public let failedCount: Int
    public let openCount: Int
    public let successRate: Double?
    public let usageTurns: Int
    public let inputTokens: Int
    public let cacheReadTokens: Int
    public let cacheWriteTokens: Int
    public let cacheHitRatio: Double?
    public let estimatedCostUsd: Double
    public let healthStatus: String
}

public struct SkillHealthEntryDTO: Decodable, Sendable {
    public let skillId: String
    public let pinnedBotCount: Int
    public let bundledPresent: Bool
    public let activeBots: [String]
    public let healthyBots: Int
    public let failingBots: Int
}

public struct BotSkillHealthTotalsDTO: Decodable, Sendable {
    public let windowDays: Int
    public let totalBots: Int
    public let healthyBots: Int
    public let degradedBots: Int
    public let failingBots: Int
    public let idleBots: Int
    public let totalPinnedSkills: Int
    public let openOrphanedMessages: Int
    public let overallCacheHitRatio: Double?
}

public struct BotSkillHealthSummaryDTO: Decodable, Sendable {
    public let schemaVersion: String
    public let generatedAt: String
    public let windowDays: Int
    public let bundledSkillCount: Int
    public let summary: BotSkillHealthTotalsDTO
    public let bots: [BotHealthEntryDTO]
    public let skills: [SkillHealthEntryDTO]
}

public struct ParsedIncidentSignalsDTO: Decodable, Sendable {
    public let httpStatuses: [Int]
    public let errorClasses: [String]
    public let routes: [String]
    public let selectors: [String]
    public let candidateRefs: [String]
    public let featureMapJourneys: [String]
}

public struct ReproStepSpecDTO: Decodable, Sendable {
    public let stepIndex: Int
    public let id: String
    public let title: String
    public let tool: String
    public let targetRef: String?
    public let actionSummary: String
    public let readOnly: Bool
    public let requiresApproval: Bool
    public let maxDurationSec: Int
}

public struct ReproEvidenceReceiptDTO: Decodable, Sendable {
    public let specSha256: String
    public let redactionApplied: Bool
    public let redactedFieldCount: Int
    public let paidLlmCalls: Int
    public let autoMutate: Bool
    public let notAfRunDone: Bool
    public let verifiedScope: [String]
    public let unverifiedScope: [String]
}

public struct OncallReproPlanDTO: Decodable, Sendable {
    public let schemaVersion: String
    public let planId: String
    public let createdAt: String
    public let updatedAt: String
    public let title: String
    public let incidentSummary: String
    public let surface: String
    public let severity: String
    public let baselineRef: String
    public let targetRef: String
    public let affectedRoute: String?
    public let targetUrl: String?
    public let executionMode: String
    public let approvalStatus: String
    public let decisionActor: String?
    public let decisionReason: String?
    public let decidedAt: String?
    public let signals: ParsedIncidentSignalsDTO
    public let steps: [ReproStepSpecDTO]
    public let evidenceReceipt: ReproEvidenceReceiptDTO
}

public struct OncallReproRunsResponseDTO: Decodable, Sendable {
    public let schemaVersion: String
    public let generatedAt: String
    public let total: Int
    public let awaitingApproval: Int
    public let approved: Int
    public let rejected: Int
    public let runs: [OncallReproPlanDTO]
}

public struct OncallReproPlanEnvelopeDTO: Decodable, Sendable {
    public let plan: OncallReproPlanDTO
}

public struct CreateOncallReproPlanRequestDTO: Encodable, Sendable {
    public let title: String
    public let incidentSummary: String
    public let errorLog: String?
    public let surface: String
    public let baselineRef: String
    public let targetRef: String
    public let affectedRoute: String?
    public let targetUrl: String?

    public init(from input: CreateOncallReproPlanInput) {
        self.title = input.title
        self.incidentSummary = input.incidentSummary
        self.errorLog = input.errorLog
        self.surface = input.surface.rawValue
        self.baselineRef = input.baselineRef
        self.targetRef = input.targetRef
        self.affectedRoute = input.affectedRoute
        self.targetUrl = input.targetUrl
    }
}

public struct HillClimbRoundSummaryDTO: Decodable, Sendable {
    public let roundNumber: Int
    public let candidateLabel: String
    public let incumbentScore: Double
    public let candidateScore: Double
    public let scoreDelta: Double
    public let accepted: Bool
    public let reason: String
    public let estimatedCostUsd: Double
}

public struct HillClimbRunSummaryDTO: Decodable, Sendable {
    public let runId: String
    public let skillId: String
    public let skillVersion: String
    public let verdict: String
    public let baselineScore: Double
    public let bestScore: Double
    public let skillLift: Double
    public let roundsExecuted: Int
    public let maxRounds: Int
    public let hardMaxRoundsCap: Int
    public let cumulativeRoundsUsed: Int
    public let paidLlmCalls: Int
    public let benchmarkSha256: String?
    public let blindAbWinner: String?
    public let requiresOwnerApprovalToSwapPin: Bool
    public let updatedAt: String?
    public let rounds: [HillClimbRoundSummaryDTO]
}

public struct HillClimbRunsResponseDTO: Decodable, Sendable {
    public let schemaVersion: String
    public let generatedAt: String
    public let hardMaxRoundsCap: Int
    public let offlineLayerZeroDefault: Bool
    public let totalRuns: Int
    public let passingRuns: Int
    public let escalatedRuns: Int
    public let runs: [HillClimbRunSummaryDTO]
}

public enum HealthStudioDtoMapper {
    public static func mapHealthSummary(_ dto: BotSkillHealthSummaryDTO) throws -> BotSkillHealthSummary {
        let mappedBots = try dto.bots.map { bot -> BotHealthEntry in
            guard let status = BotHealthStatus(rawValue: bot.healthStatus) else {
                throw DomainError.networkFailure("알 수 없는 봇 건강 상태입니다: \(bot.healthStatus)")
            }
            return BotHealthEntry(
                botId: bot.botId,
                slug: bot.slug,
                displayName: bot.displayName,
                state: bot.state,
                pinnedSkillCount: max(0, bot.pinnedSkillCount),
                totalAssistantMessages: max(0, bot.totalAssistantMessages),
                doneCount: max(0, bot.doneCount),
                failedCount: max(0, bot.failedCount),
                openCount: max(0, bot.openCount),
                successRate: sanitizeRatio(bot.successRate),
                usageTurns: max(0, bot.usageTurns),
                inputTokens: max(0, bot.inputTokens),
                cacheReadTokens: max(0, bot.cacheReadTokens),
                cacheWriteTokens: max(0, bot.cacheWriteTokens),
                cacheHitRatio: sanitizeRatio(bot.cacheHitRatio),
                estimatedCostUsd: sanitizeNonNegative(bot.estimatedCostUsd),
                healthStatus: status
            )
        }
        let mappedSkills = dto.skills.map { skill in
            SkillHealthEntry(
                skillId: skill.skillId,
                pinnedBotCount: max(0, skill.pinnedBotCount),
                bundledPresent: skill.bundledPresent,
                activeBots: skill.activeBots,
                healthyBots: max(0, skill.healthyBots),
                failingBots: max(0, skill.failingBots)
            )
        }
        let totals = BotSkillHealthTotals(
            windowDays: max(1, dto.summary.windowDays),
            totalBots: max(0, dto.summary.totalBots),
            healthyBots: max(0, dto.summary.healthyBots),
            degradedBots: max(0, dto.summary.degradedBots),
            failingBots: max(0, dto.summary.failingBots),
            idleBots: max(0, dto.summary.idleBots),
            totalPinnedSkills: max(0, dto.summary.totalPinnedSkills),
            openOrphanedMessages: max(0, dto.summary.openOrphanedMessages),
            overallCacheHitRatio: sanitizeRatio(dto.summary.overallCacheHitRatio)
        )
        return BotSkillHealthSummary(
            schemaVersion: dto.schemaVersion,
            generatedAt: dto.generatedAt,
            windowDays: max(1, dto.windowDays),
            bundledSkillCount: max(0, dto.bundledSkillCount),
            summary: totals,
            bots: mappedBots,
            skills: mappedSkills
        )
    }

    public static func mapReproRuns(_ dto: OncallReproRunsResponseDTO) throws -> OncallReproRunsSnapshot {
        let runs = try dto.runs.map(mapReproPlan)
        return OncallReproRunsSnapshot(
            schemaVersion: dto.schemaVersion,
            generatedAt: dto.generatedAt,
            total: max(0, dto.total),
            awaitingApproval: max(0, dto.awaitingApproval),
            approved: max(0, dto.approved),
            rejected: max(0, dto.rejected),
            runs: runs
        )
    }

    public static func mapReproPlan(_ dto: OncallReproPlanDTO) throws -> OncallReproPlan {
        guard dto.evidenceReceipt.notAfRunDone else {
            throw DomainError.networkFailure("온콜 재현 계획은 완료 판정을 대체할 수 없습니다.")
        }
        guard let surface = ReproSurface(rawValue: dto.surface) else {
            throw DomainError.networkFailure("알 수 없는 재현 대상 표면입니다: \(dto.surface)")
        }
        guard let severity = IncidentSeverity(rawValue: dto.severity) else {
            throw DomainError.networkFailure("알 수 없는 장애 심각도입니다: \(dto.severity)")
        }
        guard let approvalStatus = ReproApprovalStatus(rawValue: dto.approvalStatus) else {
            throw DomainError.networkFailure("알 수 없는 재현 승인 상태입니다: \(dto.approvalStatus)")
        }
        let signals = ParsedIncidentSignals(
            httpStatuses: dto.signals.httpStatuses,
            errorClasses: dto.signals.errorClasses,
            routes: dto.signals.routes,
            selectors: dto.signals.selectors,
            candidateRefs: dto.signals.candidateRefs,
            featureMapJourneys: dto.signals.featureMapJourneys
        )
        let steps = dto.steps.map { step in
            ReproStepSpec(
                stepIndex: max(1, step.stepIndex),
                id: step.id,
                title: step.title,
                tool: step.tool,
                targetRef: step.targetRef,
                actionSummary: step.actionSummary,
                readOnly: step.readOnly,
                requiresApproval: step.requiresApproval,
                maxDurationSec: max(0, step.maxDurationSec)
            )
        }
        let receipt = ReproEvidenceReceipt(
            specSha256: dto.evidenceReceipt.specSha256,
            redactionApplied: dto.evidenceReceipt.redactionApplied,
            redactedFieldCount: max(0, dto.evidenceReceipt.redactedFieldCount),
            paidLlmCalls: max(0, dto.evidenceReceipt.paidLlmCalls),
            autoMutate: dto.evidenceReceipt.autoMutate,
            notAfRunDone: dto.evidenceReceipt.notAfRunDone,
            verifiedScope: dto.evidenceReceipt.verifiedScope,
            unverifiedScope: dto.evidenceReceipt.unverifiedScope
        )
        return OncallReproPlan(
            schemaVersion: dto.schemaVersion,
            planId: dto.planId,
            createdAt: dto.createdAt,
            updatedAt: dto.updatedAt,
            title: dto.title,
            incidentSummary: dto.incidentSummary,
            surface: surface,
            severity: severity,
            baselineRef: dto.baselineRef,
            targetRef: dto.targetRef,
            affectedRoute: dto.affectedRoute,
            targetUrl: dto.targetUrl,
            executionMode: dto.executionMode,
            approvalStatus: approvalStatus,
            decisionActor: dto.decisionActor,
            decisionReason: dto.decisionReason,
            decidedAt: dto.decidedAt,
            signals: signals,
            steps: steps,
            evidenceReceipt: receipt
        )
    }

    public static func mapHillClimbRuns(_ dto: HillClimbRunsResponseDTO) -> HillClimbRunsSnapshot {
        let cap = max(1, min(dto.hardMaxRoundsCap, HealthStudioConstants.maxHillClimbRounds))
        let runs = dto.runs.map { run in
            let runCap = max(1, min(run.hardMaxRoundsCap, HealthStudioConstants.maxHillClimbRounds))
            let rounds = run.rounds.prefix(runCap).map { round in
                HillClimbRoundSummary(
                    roundNumber: max(1, round.roundNumber),
                    candidateLabel: round.candidateLabel,
                    incumbentScore: sanitizeScore(round.incumbentScore),
                    candidateScore: sanitizeScore(round.candidateScore),
                    scoreDelta: sanitizeDelta(round.scoreDelta),
                    accepted: round.accepted,
                    reason: round.reason,
                    estimatedCostUsd: sanitizeNonNegative(round.estimatedCostUsd)
                )
            }
            return HillClimbRunSummary(
                runId: run.runId,
                skillId: run.skillId,
                skillVersion: run.skillVersion,
                verdict: run.verdict,
                baselineScore: sanitizeScore(run.baselineScore),
                bestScore: sanitizeScore(run.bestScore),
                skillLift: sanitizeDelta(run.skillLift),
                roundsExecuted: max(0, min(run.roundsExecuted, runCap)),
                maxRounds: max(1, min(run.maxRounds, runCap)),
                hardMaxRoundsCap: runCap,
                cumulativeRoundsUsed: max(0, run.cumulativeRoundsUsed),
                paidLlmCalls: max(0, run.paidLlmCalls),
                benchmarkSha256: run.benchmarkSha256,
                blindAbWinner: run.blindAbWinner,
                requiresOwnerApprovalToSwapPin: run.requiresOwnerApprovalToSwapPin,
                updatedAt: run.updatedAt,
                rounds: rounds
            )
        }
        return HillClimbRunsSnapshot(
            schemaVersion: dto.schemaVersion,
            generatedAt: dto.generatedAt,
            hardMaxRoundsCap: cap,
            offlineLayerZeroDefault: dto.offlineLayerZeroDefault,
            totalRuns: max(0, dto.totalRuns),
            passingRuns: max(0, dto.passingRuns),
            escalatedRuns: max(0, dto.escalatedRuns),
            runs: runs
        )
    }

    private static func sanitizeRatio(_ raw: Double?) -> Double? {
        guard let raw, raw.isFinite else { return nil }
        return min(max(raw, 0.0), 1.0)
    }

    private static func sanitizeScore(_ raw: Double) -> Double {
        guard raw.isFinite else { return 0.0 }
        return min(max(raw, 0.0), 1.0)
    }

    private static func sanitizeDelta(_ raw: Double) -> Double {
        guard raw.isFinite else { return 0.0 }
        return raw
    }

    private static func sanitizeNonNegative(_ raw: Double) -> Double {
        guard raw.isFinite, raw > 0 else { return 0.0 }
        return raw
    }
}
