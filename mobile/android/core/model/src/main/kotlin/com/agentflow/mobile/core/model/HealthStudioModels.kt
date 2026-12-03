package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.nio.charset.StandardCharsets

/** Supported time-window presets for bot and skill health summaries (server bounds: 1..=90 days). */
enum class HealthWindowOption(
    val days: Int,
    val labelKo: String,
    val testTagSuffix: String,
) {
    DAYS_7(7, "7일", "7d"),
    DAYS_14(14, "14일", "14d"),
    DAYS_30(30, "30일", "30d"),
    DAYS_90(90, "90일", "90d"),
    ;

    companion object {
        val DEFAULT: HealthWindowOption = DAYS_7
    }
}

enum class BotHealthStatus(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    HEALTHY("healthy", "정상", StatusTone.DONE),
    DEGRADED("degraded", "주의", StatusTone.NEEDS),
    FAILING("failing", "실패", StatusTone.FAILED),
    IDLE("idle", "쉬는 중", StatusTone.IDLE),
    ;

    companion object {
        fun fromWire(raw: String?): BotHealthStatus = when (raw?.trim()?.lowercase()) {
            "healthy" -> HEALTHY
            "degraded" -> DEGRADED
            "failing" -> FAILING
            else -> IDLE
        }
    }
}

@Immutable
data class BotHealthEntry(
    val botId: String,
    val slug: String,
    val displayName: String,
    val state: String,
    val pinnedSkillCount: Int,
    val totalAssistantMessages: Long,
    val doneCount: Long,
    val failedCount: Long,
    val openCount: Long,
    val successRate: Double?,
    val usageTurns: Long,
    val inputTokens: Long,
    val cacheReadTokens: Long,
    val cacheWriteTokens: Long,
    val cacheHitRatio: Double?,
    val estimatedCostUsd: Double,
    val healthStatus: BotHealthStatus,
)

@Immutable
data class SkillHealthEntry(
    val skillId: String,
    val pinnedBotCount: Int,
    val bundledPresent: Boolean,
    val activeBots: List<String>,
    val healthyBots: Int,
    val failingBots: Int,
)

@Immutable
data class BotSkillHealthTotals(
    val windowDays: Int,
    val totalBots: Int,
    val healthyBots: Int,
    val degradedBots: Int,
    val failingBots: Int,
    val idleBots: Int,
    val totalPinnedSkills: Int,
    val openOrphanedMessages: Long,
    val overallCacheHitRatio: Double?,
)

@Immutable
data class BotSkillHealthSummary(
    val schemaVersion: String,
    val generatedAt: String,
    val windowDays: Int,
    val bundledSkillCount: Int,
    val summary: BotSkillHealthTotals,
    val bots: List<BotHealthEntry>,
    val skills: List<SkillHealthEntry>,
) {
    val totalEstimatedCostUsd: Double
        get() = bots.sumOf { if (it.estimatedCostUsd.isFinite() && it.estimatedCostUsd > 0.0) it.estimatedCostUsd else 0.0 }

    val attentionBots: List<BotHealthEntry>
        get() = bots.filter {
            it.healthStatus == BotHealthStatus.FAILING || it.healthStatus == BotHealthStatus.DEGRADED
        }

    val failingSkills: List<SkillHealthEntry>
        get() = skills.filter { it.failingBots > 0 || !it.bundledPresent }
}

enum class ReproSurface(
    val wire: String,
    val labelKo: String,
) {
    WEB("web", "웹"),
    GPUI("gpui", "데스크톱"),
    API("api", "서버 API"),
    IOS("ios", "iOS"),
    ANDROID("android", "Android"),
    ;

    companion object {
        fun fromWire(raw: String?): ReproSurface = when (raw?.trim()?.lowercase()) {
            "web" -> WEB
            "gpui" -> GPUI
            "ios" -> IOS
            "android" -> ANDROID
            "api" -> API
            else -> WEB
        }
    }
}

enum class IncidentSeverity(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    CRITICAL("critical", "치명", StatusTone.FAILED),
    HIGH("high", "높음", StatusTone.NEEDS),
    MEDIUM("medium", "보통", StatusTone.RUNNING),
    LOW("low", "낮음", StatusTone.IDLE),
    ;

    companion object {
        fun fromWire(raw: String?): IncidentSeverity = when (raw?.trim()?.lowercase()) {
            "critical" -> CRITICAL
            "high" -> HIGH
            "medium" -> MEDIUM
            else -> LOW
        }
    }
}

enum class ReproApprovalStatus(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    AWAITING_OWNER_APPROVAL("awaiting_owner_approval", "사람 승인 대기", StatusTone.NEEDS),
    APPROVED_FOR_SANDBOX("approved_for_sandbox", "계획 승인됨", StatusTone.DONE),
    REJECTED("rejected", "거절됨", StatusTone.REFUSAL),
    ;

    companion object {
        fun fromWire(raw: String?): ReproApprovalStatus = when (raw?.trim()?.lowercase()) {
            "approved_for_sandbox" -> APPROVED_FOR_SANDBOX
            "rejected" -> REJECTED
            else -> AWAITING_OWNER_APPROVAL
        }
    }
}

@Immutable
data class ParsedIncidentSignals(
    val httpStatuses: List<Int>,
    val errorClasses: List<String>,
    val routes: List<String>,
    val selectors: List<String>,
    val candidateRefs: List<String>,
    val featureMapJourneys: List<String>,
) {
    val hasAnySignal: Boolean
        get() = httpStatuses.isNotEmpty() ||
            errorClasses.isNotEmpty() ||
            routes.isNotEmpty() ||
            selectors.isNotEmpty() ||
            candidateRefs.isNotEmpty() ||
            featureMapJourneys.isNotEmpty()
}

@Immutable
data class ReproStepSpec(
    val stepIndex: Int,
    val id: String,
    val title: String,
    val tool: String,
    val targetRef: String?,
    val actionSummary: String,
    val readOnly: Boolean,
    val requiresApproval: Boolean,
    val maxDurationSec: Int,
)

@Immutable
data class ReproEvidenceReceipt(
    val specSha256: String,
    val redactionApplied: Boolean,
    val redactedFieldCount: Int,
    val paidLlmCalls: Int,
    val autoMutate: Boolean,
    val notAfRunDone: Boolean,
    val verifiedScope: List<String>,
    val unverifiedScope: List<String>,
)

@Immutable
data class OncallReproPlan(
    val schemaVersion: String,
    val planId: String,
    val createdAt: String,
    val updatedAt: String,
    val title: String,
    val incidentSummary: String,
    val surface: ReproSurface,
    val severity: IncidentSeverity,
    val baselineRef: String,
    val targetRef: String,
    val affectedRoute: String?,
    val targetUrl: String?,
    val executionMode: String,
    val approvalStatus: ReproApprovalStatus,
    val decisionActor: String?,
    val decisionReason: String?,
    val decidedAt: String?,
    val signals: ParsedIncidentSignals,
    val steps: List<ReproStepSpec>,
    val evidenceReceipt: ReproEvidenceReceipt,
)

@Immutable
data class OncallReproRunsReport(
    val schemaVersion: String,
    val generatedAt: String,
    val total: Int,
    val awaitingApproval: Int,
    val approved: Int,
    val rejected: Int,
    val runs: List<OncallReproPlan>,
)

@Immutable
data class CreateOncallReproPlanDraft(
    val title: String,
    val incidentSummary: String,
    val errorLog: String = "",
    val surface: ReproSurface = ReproSurface.WEB,
    val baselineRef: String = DEFAULT_BASELINE_REF,
    val targetRef: String = DEFAULT_TARGET_REF,
    val affectedRoute: String = "",
) {
    companion object {
        const val DEFAULT_BASELINE_REF = "HEAD~1"
        const val DEFAULT_TARGET_REF = "main"
    }
}

enum class HillClimbVerdict(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    PASS("PASS", "개선 통과", StatusTone.DONE),
    ESCALATE_STEP_BACK("ESCALATE_STEP_BACK", "상한 도달 · 재검토", StatusTone.NEEDS),
    BLOCKED_ARCH_GAP("BLOCKED_ARCH_GAP", "구조 개선 필요", StatusTone.FAILED),
    BENCHMARK_TAMPERED("BENCHMARK_TAMPERED", "봉인 검증 실패", StatusTone.FAILED),
    BUDGET_EXCEEDED("BUDGET_EXCEEDED", "예산 상한 도달", StatusTone.REFUSAL),
    UNKNOWN("UNKNOWN", "확인 필요", StatusTone.IDLE),
    ;

    companion object {
        fun fromWire(raw: String?): HillClimbVerdict = when (raw?.trim()?.uppercase()) {
            "PASS" -> PASS
            "ESCALATE_STEP_BACK" -> ESCALATE_STEP_BACK
            "BLOCKED_ARCH_GAP" -> BLOCKED_ARCH_GAP
            "BENCHMARK_TAMPERED" -> BENCHMARK_TAMPERED
            "BUDGET_EXCEEDED" -> BUDGET_EXCEEDED
            else -> UNKNOWN
        }
    }
}

@Immutable
data class HillClimbRoundSummary(
    val roundNumber: Int,
    val candidateLabel: String,
    val incumbentScore: Double,
    val candidateScore: Double,
    val scoreDelta: Double,
    val accepted: Boolean,
    val reason: String,
    val estimatedCostUsd: Double,
)

@Immutable
data class HillClimbRunSummary(
    val runId: String,
    val skillId: String,
    val skillVersion: String,
    val rawVerdict: String,
    val verdict: HillClimbVerdict,
    val baselineScore: Double,
    val bestScore: Double,
    val skillLift: Double,
    val roundsExecuted: Int,
    val maxRounds: Int,
    val hardMaxRoundsCap: Int,
    val cumulativeRoundsUsed: Int,
    val paidLlmCalls: Int,
    val benchmarkSha256: String?,
    val blindAbWinner: String?,
    val requiresOwnerApprovalToSwapPin: Boolean,
    val updatedAt: String?,
    val rounds: List<HillClimbRoundSummary>,
) {
    val blindAbWinnerLabelKo: String
        get() = when (blindAbWinner?.trim()?.lowercase()) {
            "candidate" -> "후보안 우세"
            "incumbent" -> "기존안 유지"
            else -> "비교 대기"
        }
}

@Immutable
data class HillClimbRunsReport(
    val schemaVersion: String,
    val generatedAt: String,
    val hardMaxRoundsCap: Int,
    val offlineLayerZeroDefault: Boolean,
    val totalRuns: Int,
    val passingRuns: Int,
    val escalatedRuns: Int,
    val runs: List<HillClimbRunSummary>,
) {
    companion object {
        const val HARD_MAX_ROUNDS_CAP = 3
    }
}

/** Client-side validator mirroring server git-ref and payload-size rules for on-call repro drafts. */
object HealthStudioValidator {
    const val MAX_GIT_REF_LEN = 64
    const val MAX_INCIDENT_TEXT_BYTES = 32 * 1024

    fun validateSafeGitRef(raw: String): String? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() || trimmed.length > MAX_GIT_REF_LEN) {
            return "기준 커밋 또는 비교 대상은 1~64자 사이로 입력해 주세요."
        }
        val hasForbiddenEdgeOrPattern = trimmed.startsWith('-') ||
            trimmed.startsWith('/') ||
            trimmed.startsWith('.') ||
            trimmed.startsWith('^') ||
            trimmed.startsWith('~') ||
            trimmed.endsWith('/') ||
            trimmed.endsWith('.') ||
            trimmed.endsWith(".lock") ||
            trimmed.endsWith('~') ||
            trimmed.endsWith('^') ||
            trimmed.contains("..") ||
            trimmed.contains("//") ||
            trimmed.contains("@{") ||
            trimmed.contains('\\') ||
            trimmed.contains("~~") ||
            trimmed.contains("^^")
        if (hasForbiddenEdgeOrPattern) {
            return "기준 커밋 또는 비교 대상 이름 형식이 올바르지 않습니다."
        }
        val hasBadComponent = trimmed.split('/').any { component ->
            component.isEmpty() || component.startsWith('.') || component.endsWith(".lock")
        }
        if (hasBadComponent) {
            return "기준 커밋 또는 비교 대상 경로 구성이 올바르지 않습니다."
        }
        val validChars = trimmed.all { ch ->
            ch in 'a'..'z' ||
                ch in 'A'..'Z' ||
                ch in '0'..'9' ||
                ch == '.' ||
                ch == '_' ||
                ch == '-' ||
                ch == '/' ||
                ch == '~' ||
                ch == '^'
        }
        if (!validChars) {
            return "기준 커밋 또는 비교 대상에는 영문, 숫자, ., _, -, /, ~, ^만 사용할 수 있습니다."
        }
        return null
    }

    fun validateReproPlanDraft(draft: CreateOncallReproPlanDraft): String? {
        val title = draft.title.trim()
        val summary = draft.incidentSummary.trim()
        val log = draft.errorLog.trim()
        if (title.isEmpty() && summary.isEmpty() && log.isEmpty()) {
            return "장애 제목, 요약, 오류 신호 중 하나 이상을 입력해 주세요."
        }
        val baseRef = draft.baselineRef.trim().ifEmpty { CreateOncallReproPlanDraft.DEFAULT_BASELINE_REF }
        validateSafeGitRef(baseRef)?.let { return "기준 커밋: $it" }

        val targetRef = draft.targetRef.trim().ifEmpty { CreateOncallReproPlanDraft.DEFAULT_TARGET_REF }
        validateSafeGitRef(targetRef)?.let { return "비교 대상: $it" }

        val totalBytes = title.toByteArray(StandardCharsets.UTF_8).size +
            summary.toByteArray(StandardCharsets.UTF_8).size +
            log.toByteArray(StandardCharsets.UTF_8).size +
            draft.affectedRoute.trim().toByteArray(StandardCharsets.UTF_8).size
        if (totalBytes > MAX_INCIDENT_TEXT_BYTES) {
            return "입력 내용이 허용 크기(32KB)를 넘었습니다. 핵심 로그만 추려 다시 입력해 주세요."
        }
        return null
    }
}
