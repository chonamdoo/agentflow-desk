package com.agentflow.mobile.core.model

data class SubscriptionLimit(
    val provider: String,
    val accountId: String,
    val displayName: String,
    val accountLabel: String?,
    val source: String,
    val state: String,
    val remainingPercent: Int?,
    val observedAtEpochMs: Long?,
    val resetsAtEpochMs: Long?,
    val windowId: String?,
)

data class SessionIdleCompactionInfo(
    val owner: String? = null,
    val source: String? = null,
    val minUsedPercent: Int? = null,
    val minUsedTokens: Long? = null,
    val cacheLifetimeMs: Long? = null,
    val wouldTrigger: Boolean? = null,
    val blockedReason: String? = null,
    val idleCompactCount: Long = 0L,
)

data class SessionCompactionInfo(
    val owner: String? = null,
    val source: String? = null,
    val inheritedFrom: String? = null,
    val thresholdPercent: Int? = null,
    val thresholdTokens: Long? = null,
    val wouldTrigger: Boolean? = null,
    val recentMessagesWindow: Int? = null,
    val scope: String? = null,
    val conversationId: String? = null,
    val autoCompactCount: Long = 0L,
    val manualCompactCount: Long = 0L,
    val totalCompactCount: Long = 0L,
    val deskCompactCount: Long = 0L,
    val providerCompactCount: Long = 0L,
    val countStatus: String? = null,
    val idle: SessionIdleCompactionInfo? = null,
)

data class ComposerUsage(
    val used: Long?,
    val remaining: Long?,
    val capacity: Long?,
    val percent: Double?,
    val model: String? = null,
    val compactionOwner: String? = null,
    val compaction: SessionCompactionInfo? = null,
)

data class ComposerDirectoryItem(
    val name: String,
    val kind: String = KIND_SKILL,
    val description: String = "",
    val provider: String? = null,
    val argumentHint: String? = null,
) {
    val isSkill: Boolean
        get() = kind == KIND_SKILL

    val isFile: Boolean
        get() = kind == KIND_FILE

    val stableKey: String
        get() = "$kind:$name"

    val displayToken: String
        get() = when (kind) {
            KIND_SKILL -> "/skill:$name"
            KIND_FILE -> "@$name"
            else -> "/$name"
        }

    companion object {
        const val KIND_SKILL = "skill"
        const val KIND_COMMAND = "command"
        const val KIND_FILE = "file"
    }
}

sealed interface ComposerDirectoryTarget {
    val hasFiles: Boolean
        get() = this is Project || this is Session

    val isValid: Boolean
        get() = when (this) {
            Home -> true
            is Project -> isValidTargetId(projectId)
            is Session -> isValidTargetId(sessionId)
            is Bot -> isValidTargetId(botId)
        }

    data object Home : ComposerDirectoryTarget
    data class Project(val projectId: String) : ComposerDirectoryTarget
    data class Session(val sessionId: String) : ComposerDirectoryTarget
    data class Bot(val botId: String) : ComposerDirectoryTarget

    companion object {
        fun isValidTargetId(id: String): Boolean =
            id.isNotEmpty() &&
                id != "." &&
                id != ".." &&
                id.none { ch ->
                    ch == '/' ||
                        ch == '\\' ||
                        ch == '?' ||
                        ch == '#' ||
                        ch.isWhitespace() ||
                        ch.isISOControl() ||
                        Character.getType(ch) == Character.FORMAT.toInt()
                }

        private val RESERVED_SLASH_COMMANDS = setOf(
            "compact",
            "restore",
            "btw",
            "side",
            "side-chat",
            "skill",
            "dry-run",
        )

        fun isReservedSlashCommand(name: String): Boolean =
            name.substringBefore(':').lowercase() in RESERVED_SLASH_COMMANDS

        fun isSafeSkillSlug(name: String): Boolean =
            name.isNotEmpty() &&
                name.length <= 64 &&
                name.all { ch ->
                    (ch in 'a'..'z') || (ch in 'A'..'Z') || (ch in '0'..'9') || ch == '-' || ch == '_'
                }

        fun isSafeSlashCommandName(name: String): Boolean =
            name.isNotEmpty() &&
                name.length <= 128 &&
                !isReservedSlashCommand(name) &&
                name.split(':').all(::isSafeSkillSlug)

        fun normalizeProviderId(raw: String?): String? {
            val cleaned = raw?.trim()?.lowercase().orEmpty()
            if (cleaned.isEmpty() || cleaned.length > 64) return null
            val first = cleaned[0]
            if (!((first in 'a'..'z') || (first in '0'..'9'))) return null
            if (cleaned.any { ch -> !((ch in 'a'..'z') || (ch in '0'..'9') || ch == '-' || ch == '_') }) {
                return null
            }
            return cleaned
        }
    }
}

enum class LimitLevel { OK, WARNING, LIMITED }

data class LimitWindowRow(
    val label: String,
    val usedPercent: Int?,
    val level: LimitLevel,
    val resetsAtEpochMs: Long?,
    val stale: Boolean,
    val key: String = "",
    val measuredAtEpochMs: Long? = null,
    val windowMinutes: Int? = null,
    val provider: String = "",
    val accountId: String = "",
    val accountLabel: String? = null,
    val rawLabel: String = label,
) {
    val remainingPercent: Int?
        get() = usedPercent?.let { (100 - it).coerceIn(0, 100) }

    val isReached: Boolean
        get() = level == LimitLevel.LIMITED || remainingPercent == 0
}

enum class BudgetLevel(val labelKo: String) {
    OK("정상"),
    WARNING("한도 근접"),
    EXCEEDED("한도 초과"),
}

data class BudgetRow(
    val label: String,
    val periodLabel: String,
    val warnAtPercent: Int,
    val level: BudgetLevel,
    val spentUsd: Double,
    val limitUsd: Double,
)

data class UsageTokenTotals(
    val inputTokens: Long = 0L,
    val outputTokens: Long = 0L,
    val cacheReadTokens: Long = 0L,
    val cacheWriteTokens: Long = 0L,
    val reasoningTokens: Long = 0L,
    val totalTokens: Long = 0L,
    val costUsd: Double? = null,
    val resolvedCostUsd: Double? = null,
    val costStatus: String = "",
    val unpricedTurns: Int = 0,
    val turns: Int = 0,
) {
    val cacheTokens: Long
        get() = cacheReadTokens + cacheWriteTokens
}

data class UsageSeriesItem(
    val key: String,
    val label: String,
    val provider: String = "",
    val costUsd: Double = 0.0,
    val resolvedCostUsd: Double? = null,
    val costStatus: String = "",
    val unpricedTurns: Int = 0,
    val tokens: Long = 0L,
    val turns: Int = 0,
    val dailyCostUsd: List<Double> = emptyList(),
    val dailyResolvedCostUsd: List<Double?> = emptyList(),
    val dailyTokens: List<Long> = emptyList(),
)

data class UsageProviderEntry(
    val provider: String,
    val displayName: String,
    val accountId: String = "",
    val accountLabel: String? = null,
    val state: String = "unknown",
    val unavailableReason: String? = null,
    val nextFetchAllowedAtEpochMs: Long? = null,
    val minIntervalSeconds: Int? = null,
    val manualRefreshAllowed: Boolean = false,
)

data class UsageAccountBucket(
    val key: String,
    val hostId: String? = null,
    val provider: String,
    val accountId: String,
    val label: String,
    val accountSource: String? = null,
    val totals: UsageTokenTotals,
)

data class UsageDailyAccountRow(
    val date: String,
    val hostId: String? = null,
    val provider: String,
    val accountId: String,
    val label: String,
    val accountSource: String? = null,
    val totals: UsageTokenTotals,
)

data class UsageSnapshot(
    val rangeLabel: String,
    val timezone: String,
    val totalCostUsd: Double?,
    val perDayUsd: Double?,
    val estimatedCostUsd: Double?,
    val billingLabel: String,
    val isApiEquivalent: Boolean,
    /** Last 14 local days, oldest first. */
    val dailyCostUsd: List<Double>,
    val dailyLabels: List<String>,
    val windows: List<LimitWindowRow>,
    val budgets: List<BudgetRow>,
    val warnRemainingPercent: Int = 20,
    val providerEntries: List<UsageProviderEntry> = emptyList(),
    val limitsFailed: Boolean = false,
    val tokenTotals: UsageTokenTotals? = null,
    val previousTotals: UsageTokenTotals? = null,
    val providerSeries: List<UsageSeriesItem> = emptyList(),
    val modelSeries: List<UsageSeriesItem> = emptyList(),
    val allDays: List<String> = emptyList(),
    val dailyTotals: Map<String, UsageTokenTotals> = emptyMap(),
    val byAccount: List<UsageAccountBucket>? = null,
    val dailyByAccount: List<UsageDailyAccountRow>? = null,
)

enum class IncidentVisibility {
    SHAREABLE,
    PRIVATE,
}

data class IncidentDraftRow(
    val draftId: String,
    val contractId: String,
    val reasonCode: String,
    val ownerRepoLabel: String,
    val occurrenceCount: Int?,
    val statusLabel: String,
    val linkedIssue: String?,
    val isPrivate: Boolean,
    val visibility: IncidentVisibility = if (isPrivate) IncidentVisibility.PRIVATE else IncidentVisibility.SHAREABLE,
    val explicitReasonCode: String? = null,
    val title: String? = null,
    val summary: String? = null,
) {
    fun formatHeadline(): String =
        listOf(contractId, reasonCode).filter { it.isNotBlank() }.joinToString(" · ")

    fun formatMetaLabel(): String {
        val countLabel = occurrenceCount?.let { "발생 ${it}건" } ?: "발생 횟수 미확인"
        return if (ownerRepoLabel.isBlank()) countLabel else "$ownerRepoLabel · $countLabel"
    }
}

data class IncidentOverview(
    val shareable: List<IncidentDraftRow>,
    val privateDrafts: List<IncidentDraftRow>,
    val unobservedCount: Int,
    val envOnlyCount: Int,
    /** Whether the host can publish to an external tracker; the phone only reads either way. */
    val publishSupported: Boolean,
)
