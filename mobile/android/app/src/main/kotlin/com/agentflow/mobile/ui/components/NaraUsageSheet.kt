package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraBackHandler
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraPillSegmentedTabs
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageAccountGroup
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageBreakdownCard
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageBreakdownRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageDailyBarChart
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageDailyBarPoint
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageFilterChipRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageFilterOption
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageFilterToggleButton
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageLimitWindow
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageProviderCard
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageProviderGroup
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageRange
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageStaleBanner
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageTab
import com.agentflow.mobile.core.designsystem.components.nara.computeTimeRemainingPercent
import com.agentflow.mobile.core.designsystem.components.nara.formatStaleRefreshBanner
import com.agentflow.mobile.core.designsystem.components.nara.formatTokenCountKo
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LimitWindowRow
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.UsageSeriesItem
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.UsageTokenTotals
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.UiFormat
import java.time.DayOfWeek
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.temporal.TemporalAdjusters

internal const val NARA_USAGE_SHEET_ID = "nara-usage-sheet"

private enum class UsageLimitGrouping(val label: String) {
    BY_PROVIDER("프로바이더별"),
    BY_ACCOUNT("계정별"),
}

internal data class UsageProviderCardBuildResult(
    val groups: List<NaraUsageProviderGroup>,
    val availableProviders: List<NaraUsageFilterOption>,
    val staleNames: List<String>,
    val hasAnyPaceTick: Boolean,
    val cooldownSeconds: Long?,
)

private data class SeededAccount(
    val accountId: String,
    var accountLabel: String?,
    var state: String = "unknown",
    var unavailableReason: String? = null,
    var nextFetchAllowedAtEpochMs: Long? = null,
    var manualRefreshAllowed: Boolean = false,
    val windows: MutableList<LimitWindowRow> = mutableListOf(),
)

internal fun formatAccountLabelKo(accountId: String, accountLabel: String?): String {
    val explicit = accountLabel?.trim().orEmpty()
    if (explicit.isNotEmpty()) {
        return if (isDefaultAccountToken(explicit)) "내 계정" else explicit
    }
    val rawId = accountId.trim()
    return if (rawId.isEmpty() || isDefaultAccountToken(rawId)) "내 계정" else rawId
}

private fun isDefaultAccountToken(value: String): Boolean =
    value == "default" || value.startsWith("default:") || value.startsWith("host:")

internal fun buildUsageProviderGroups(
    snapshot: UsageSnapshot,
    hostLabel: String,
    nowEpochMs: Long,
    selectedProviderId: String?,
    providers: ProviderDirectory = ProviderDirectory(),
): UsageProviderCardBuildResult {
    val providerOrder = linkedMapOf<String, String>()
    fun registerProvider(rawId: String, rawName: String? = null) {
        val id = rawId.trim()
        if (id.isEmpty()) return
        val preferred = rawName?.trim()?.takeIf { it.isNotEmpty() }
            ?: providers.entries.firstOrNull { it.id.wire.equals(id, ignoreCase = true) }?.displayName
            ?: id
        if (!providerOrder.containsKey(id)) {
            providerOrder[id] = preferred
        }
    }

    snapshot.providerEntries.forEach { entry ->
        registerProvider(entry.provider, entry.displayName)
    }
    snapshot.windows.forEach { window ->
        registerProvider(resolveWindowProviderId(window))
    }
    snapshot.providerSeries.forEach { series ->
        registerProvider(series.provider.ifBlank { series.key }, series.label)
    }

    val windowsByProvider = snapshot.windows.groupBy(::resolveWindowProviderId)
    val entriesByProvider = snapshot.providerEntries.groupBy { it.provider.trim() }

    val availableProviders = buildList {
        add(NaraUsageFilterOption(id = "", label = "전체 AI"))
        providerOrder.forEach { (id, name) ->
            add(NaraUsageFilterOption(id = id, label = name))
        }
    }

    val staleNames = linkedSetOf<String>()
    val groups = mutableListOf<NaraUsageProviderGroup>()
    var hasAnyPaceTick = false

    providerOrder.forEach { (providerId, displayName) ->
        if (selectedProviderId != null && !selectedProviderId.equals(providerId, ignoreCase = true)) {
            return@forEach
        }
        val providerWindows = windowsByProvider[providerId].orEmpty()
        val providerEntries = entriesByProvider[providerId].orEmpty()

        val accountsMap = linkedMapOf<String, SeededAccount>()

        providerEntries.forEach { entry ->
            val accId = entry.accountId.trim().ifEmpty { "default" }
            val existing = accountsMap[accId]
            if (existing == null) {
                accountsMap[accId] = SeededAccount(
                    accountId = accId,
                    accountLabel = entry.accountLabel?.takeIf { it.isNotBlank() },
                    state = entry.state,
                    unavailableReason = entry.unavailableReason?.takeIf { it.isNotBlank() },
                    nextFetchAllowedAtEpochMs = entry.nextFetchAllowedAtEpochMs,
                    manualRefreshAllowed = entry.manualRefreshAllowed,
                )
            } else {
                if (existing.accountLabel.isNullOrBlank()) {
                    existing.accountLabel = entry.accountLabel?.takeIf { it.isNotBlank() }
                }
                if (existing.unavailableReason.isNullOrBlank()) {
                    existing.unavailableReason = entry.unavailableReason?.takeIf { it.isNotBlank() }
                }
                if (existing.state == "unknown" && entry.state != "unknown") {
                    existing.state = entry.state
                }
                if (existing.nextFetchAllowedAtEpochMs == null) {
                    existing.nextFetchAllowedAtEpochMs = entry.nextFetchAllowedAtEpochMs
                }
                existing.manualRefreshAllowed = existing.manualRefreshAllowed || entry.manualRefreshAllowed
            }
        }

        providerWindows.forEach { row ->
            val accId = resolveWindowAccountId(row)
            val seeded = accountsMap.getOrPut(accId) {
                SeededAccount(
                    accountId = accId,
                    accountLabel = row.accountLabel?.takeIf { it.isNotBlank() },
                )
            }
            if (seeded.accountLabel.isNullOrBlank()) {
                seeded.accountLabel = row.accountLabel?.takeIf { it.isNotBlank() }
            }
            seeded.windows.add(row)
        }

        val accounts = accountsMap.values.map { seeded ->
            val measuredMs = seeded.windows.mapNotNull { it.measuredAtEpochMs }.filter { it > 0L }.maxOrNull()
            val measuredLabel = measuredMs?.let { "${UiFormat.relativeAgo(nowEpochMs, it)} 확인" }.orEmpty()
            val isStale = seeded.windows.any { it.stale }
            if (isStale) {
                staleNames.add(hostLabel.ifBlank { displayName })
            }
            val mappedWindows = seeded.windows.map { row ->
                val remaining = row.remainingPercent
                val tick = computeTimeRemainingPercent(nowEpochMs, row.resetsAtEpochMs, row.windowMinutes)
                if (remaining != null && tick != null) {
                    hasAnyPaceTick = true
                }
                val rawLabel = row.rawLabel.ifBlank { row.label }
                val localizedWindowLabel = when {
                    rawLabel.equals("Weekly", ignoreCase = true) -> "이번 주"
                    rawLabel.equals("Daily", ignoreCase = true) -> "오늘"
                    rawLabel.equals("Monthly", ignoreCase = true) -> "이번 달"
                    rawLabel.equals("Hourly", ignoreCase = true) -> "1시간"
                    rawLabel.equals("Session", ignoreCase = true) -> "현재 세션"
                    else -> rawLabel
                }
                NaraUsageLimitWindow(
                    id = row.key.ifBlank { "$providerId:${seeded.accountId}:${row.rawLabel}" },
                    label = localizedWindowLabel,
                    remainingPercent = remaining,
                    resetsAtEpochMs = row.resetsAtEpochMs,
                    windowMinutes = row.windowMinutes,
                    isReached = row.isReached,
                    stale = row.stale,
                    measuredAtEpochMs = row.measuredAtEpochMs,
                )
            }
            val formattedReason = seeded.unavailableReason?.let(::formatUnavailableReasonKo)
            NaraUsageAccountGroup(
                accountId = seeded.accountId,
                accountLabel = formatAccountLabelKo(seeded.accountId, seeded.accountLabel),
                hostLabel = hostLabel,
                measuredAtLabel = measuredLabel,
                billingInactive = seeded.state == "billing_inactive",
                stale = isStale,
                windows = mappedWindows,
                unavailableReason = formattedReason,
                state = seeded.state,
                nextFetchAllowedAtEpochMs = seeded.nextFetchAllowedAtEpochMs,
                manualRefreshAllowed = seeded.manualRefreshAllowed,
            )
        }

        val fallbackReason = if (accounts.isEmpty()) {
            providerEntries.firstNotNullOfOrNull { it.unavailableReason }?.let(::formatUnavailableReasonKo)
        } else {
            null
        }

        if (accounts.isNotEmpty() || fallbackReason != null) {
            groups.add(
                NaraUsageProviderGroup(
                    providerId = providerId,
                    displayName = displayName,
                    unavailableReason = fallbackReason,
                    accounts = accounts,
                ),
            )
        }
    }

    if (snapshot.limitsFailed && staleNames.isEmpty() && snapshot.windows.isNotEmpty()) {
        staleNames.add(hostLabel.ifBlank { "현재 컴퓨터" })
    }

    return UsageProviderCardBuildResult(
        groups = groups,
        availableProviders = availableProviders,
        staleNames = staleNames.toList(),
        hasAnyPaceTick = hasAnyPaceTick,
        cooldownSeconds = computeAllCoolingDownSeconds(groups, nowEpochMs),
    )
}

internal fun computeAllCoolingDownSeconds(
    groups: List<NaraUsageProviderGroup>,
    nowEpochMs: Long,
): Long? {
    val activeAccounts = groups.flatMap { it.accounts }.filterNot { it.billingInactive }
    if (activeAccounts.isEmpty()) return null
    val allCoolingDown = activeAccounts.all { account ->
        !account.manualRefreshAllowed &&
            account.nextFetchAllowedAtEpochMs != null &&
            account.nextFetchAllowedAtEpochMs!! > nowEpochMs
    }
    if (!allCoolingDown) return null
    val earliestAllowed = activeAccounts.minOf { requireNotNull(it.nextFetchAllowedAtEpochMs) }
    return ((earliestAllowed - nowEpochMs + 999L) / 1000L).coerceAtLeast(1L)
}

internal fun resolveWindowProviderId(row: LimitWindowRow): String {
    val explicit = row.provider.trim()
    if (explicit.isNotEmpty()) return explicit
    val fromKey = row.key.substringBefore(':').trim()
    return fromKey.ifEmpty { "default" }
}

internal fun resolveWindowAccountId(row: LimitWindowRow): String {
    val explicit = row.accountId.trim()
    if (explicit.isNotEmpty()) return explicit
    val parts = row.key.split(':')
    return if (parts.size >= 3 && parts[1].isNotBlank()) parts[1].trim() else "default"
}

internal fun formatUnavailableReasonKo(code: String): String = when (code) {
    "manual_only" -> "자동 조회를 지원하지 않아요. 컴퓨터에서 직접 확인할 수 있어요."
    "auth_failed" -> "로그인 상태를 확인하지 못했어요."
    "not_supported" -> "이 AI는 한도 정보를 알려 주지 않아요."
    "identity_unverified" -> "계정 신원을 확인하지 못했어요. 다시 로그인해 주세요."
    "rate_limited" -> "조회가 잠시 제한됐어요. 조금 뒤에 다시 시도해 주세요."
    "fetch_failed" -> "한도 정보를 가져오지 못했어요. 잠시 뒤에 다시 시도해 주세요."
    else -> "한도 정보를 확인할 수 없어요."
}

internal data class UsageReportComputed(
    val totalValueText: String,
    val comparisonText: String?,
    val allUnpriced: Boolean,
    val hasPartialUnpriced: Boolean,
    val dailyPoints: List<NaraUsageDailyBarPoint>,
    val firstDayLabel: String,
    val lastDayLabel: String,
    val peakCaption: String?,
    val providerCards: List<UsageProviderBreakdownData>,
    val unmappedModelCard: UsageProviderBreakdownData?,
    val accountCard: UsageProviderBreakdownData?,
    val accountEmptyMessage: String?,
    val tokenInputText: String?,
    val tokenOutputText: String?,
    val tokenCacheText: String?,
)

internal data class UsageProviderBreakdownData(
    val providerId: String,
    val displayName: String,
    val headlineText: String?,
    val shareRatio: Float?,
    val rows: List<NaraUsageBreakdownRow>,
)

private data class SliceCostEvaluation(
    val knownCost: Double,
    val tokens: Long,
    val allUnpriced: Boolean,
    val hasPartialUnpriced: Boolean,
    val hasActivity: Boolean,
)

private fun knownDailyCostUsd(
    series: UsageSeriesItem,
    dayIndex: Int,
    totalDays: Int,
): Double? {
    val resolved = series.dailyResolvedCostUsd.getOrNull(dayIndex)?.takeIf(Double::isFinite)
    if (resolved != null) return resolved
    if (series.dailyCostUsd.size == totalDays) {
        val raw = series.dailyCostUsd[dayIndex]
        if (raw.isFinite() && raw > 0.0) return raw
    }
    return null
}

private fun evaluateSeriesSlice(
    series: UsageSeriesItem,
    sliceIndices: List<Int>,
    totalDays: Int,
    accountHasKnownCost: Boolean = false,
    accountHasUnpriced: Boolean = false,
    isFullRange: Boolean = false,
): SliceCostEvaluation {
    if (totalDays > 0 && sliceIndices.isEmpty()) {
        return SliceCostEvaluation(
            knownCost = 0.0,
            tokens = 0L,
            allUnpriced = false,
            hasPartialUnpriced = false,
            hasActivity = false,
        )
    }

    val status = series.costStatus.trim().lowercase()
    val fullRangePartialKnown = isFullRange &&
        status == "partial" &&
        (series.turns <= 0 || series.turns > series.unpricedTurns)

    val hasResolvedDaily = totalDays > 0 &&
        series.dailyResolvedCostUsd.size == totalDays &&
        series.dailyTokens.size == totalDays
    if (hasResolvedDaily) {
        var tokensInSlice = 0L
        var knownCost = 0.0
        var hasKnownCost = accountHasKnownCost || fullRangePartialKnown
        var hasUnpricedDay = accountHasUnpriced || fullRangePartialKnown
        for (idx in sliceIndices) {
            val dayTokens = series.dailyTokens[idx].coerceAtLeast(0L)
            tokensInSlice += dayTokens
            val resolved = series.dailyResolvedCostUsd[idx]?.takeIf { it.isFinite() }
            if (resolved != null) {
                knownCost += resolved
                hasKnownCost = true
            } else {
                val mixedKnownCost = knownDailyCostUsd(series, idx, totalDays)
                if (mixedKnownCost != null) {
                    knownCost += mixedKnownCost
                    hasKnownCost = true
                    hasUnpricedDay = true
                } else if (dayTokens > 0L) {
                    hasUnpricedDay = true
                }
            }
        }
        val hasActivity = tokensInSlice > 0L || hasKnownCost || hasUnpricedDay
        val allUnpriced = hasActivity && !hasKnownCost
        return SliceCostEvaluation(
            knownCost = knownCost,
            tokens = tokensInSlice,
            allUnpriced = allUnpriced,
            hasPartialUnpriced = !allUnpriced && hasUnpricedDay,
            hasActivity = hasActivity,
        )
    }

    val hasRawDaily = totalDays > 0 &&
        series.dailyCostUsd.size == totalDays &&
        series.dailyTokens.size == totalDays
    if (hasRawDaily) {
        val tokensInSlice = sliceIndices.sumOf { series.dailyTokens[it].coerceAtLeast(0L) }
        val rawCostInSlice = sliceIndices.sumOf {
            series.dailyCostUsd[it].takeIf(Double::isFinite)?.coerceAtLeast(0.0) ?: 0.0
        }
        val hasSliceUsage = tokensInSlice > 0L || rawCostInSlice > 0.0
        val fullyUnpriced = (status == "unknown" || (series.turns > 0 && series.unpricedTurns >= series.turns)) &&
            rawCostInSlice <= 0.0 &&
            !accountHasKnownCost &&
            !fullRangePartialKnown
        val hasKnown = rawCostInSlice > 0.0 ||
            accountHasKnownCost ||
            fullRangePartialKnown ||
            (!fullyUnpriced && (status == "reported" || status == "estimated") && tokensInSlice > 0L)
        val knownCost = if (fullyUnpriced) 0.0 else rawCostInSlice
        val hasUnpriced = accountHasUnpriced ||
            fullRangePartialKnown ||
            (hasSliceUsage && (status == "partial" || status == "unknown" || series.unpricedTurns > 0))
        val hasActivity = hasSliceUsage || hasKnown || accountHasUnpriced
        val allUnpriced = hasActivity && !hasKnown && (fullyUnpriced || hasUnpriced)
        return SliceCostEvaluation(
            knownCost = knownCost,
            tokens = tokensInSlice,
            allUnpriced = allUnpriced,
            hasPartialUnpriced = !allUnpriced && hasUnpriced && hasActivity,
            hasActivity = hasActivity,
        )
    }

    if (totalDays > 0 && series.dailyTokens.size == totalDays) {
        val tokensInSlice = sliceIndices.sumOf { series.dailyTokens[it].coerceAtLeast(0L) }
        val hasKnown = accountHasKnownCost || fullRangePartialKnown
        val hasUnpriced = accountHasUnpriced || fullRangePartialKnown
        val hasActivity = tokensInSlice > 0L || hasKnown || hasUnpriced
        val allUnpriced = hasActivity && !hasKnown
        return SliceCostEvaluation(
            knownCost = 0.0,
            tokens = tokensInSlice,
            allUnpriced = allUnpriced,
            hasPartialUnpriced = !allUnpriced && hasUnpriced,
            hasActivity = hasActivity,
        )
    }

    if (totalDays > 0) {
        return SliceCostEvaluation(
            knownCost = 0.0,
            tokens = 0L,
            allUnpriced = false,
            hasPartialUnpriced = false,
            hasActivity = false,
        )
    }

    val unpriced = status == "unknown" || status == "partial" || (series.turns > 0 && series.unpricedTurns >= series.turns) || series.unpricedTurns > 0 || accountHasUnpriced
    val rawKnown = series.resolvedCostUsd ?: series.costUsd
    val hasKnown = series.resolvedCostUsd != null || rawKnown > 0.0 || accountHasKnownCost || fullRangePartialKnown || (status != "unknown" && series.turns > series.unpricedTurns)
    val allUnpriced = (unpriced || status == "unknown") && !hasKnown
    val knownCost = if (allUnpriced) 0.0 else rawKnown
    val hasActivity = series.tokens > 0L || hasKnown || knownCost > 0.0 || unpriced
    return SliceCostEvaluation(
        knownCost = knownCost,
        tokens = series.tokens,
        allUnpriced = allUnpriced && hasActivity,
        hasPartialUnpriced = !allUnpriced && unpriced && hasActivity,
        hasActivity = hasActivity,
    )
}

private data class CalendarRanges(
    val currentStart: LocalDate,
    val currentEnd: LocalDate,
    val previousStart: LocalDate,
    val previousEnd: LocalDate,
    val previousLabel: String,
)

private fun calendarRangesFor(range: NaraUsageRange, today: LocalDate): CalendarRanges = when (range) {
    NaraUsageRange.DAY -> CalendarRanges(
        currentStart = today,
        currentEnd = today,
        previousStart = today.minusDays(1),
        previousEnd = today.minusDays(1),
        previousLabel = "어제",
    )
    NaraUsageRange.WEEK -> {
        val weekStart = today.with(TemporalAdjusters.previousOrSame(DayOfWeek.MONDAY))
        CalendarRanges(
            currentStart = weekStart,
            currentEnd = today,
            previousStart = weekStart.minusWeeks(1),
            previousEnd = weekStart.minusDays(1),
            previousLabel = "지난주",
        )
    }
    NaraUsageRange.MONTH -> {
        val monthStart = today.withDayOfMonth(1)
        val prevMonth = today.minusMonths(1)
        CalendarRanges(
            currentStart = monthStart,
            currentEnd = today,
            previousStart = prevMonth.withDayOfMonth(1),
            previousEnd = prevMonth.withDayOfMonth(prevMonth.lengthOfMonth()),
            previousLabel = "지난달",
        )
    }
}

internal fun computeUsageReportSection(
    snapshot: UsageSnapshot,
    tab: NaraUsageTab,
    range: NaraUsageRange,
    selectedProviderId: String?,
    providers: ProviderDirectory = ProviderDirectory(),
    nowEpochMs: Long = System.currentTimeMillis(),
    zoneId: ZoneId = ZoneId.systemDefault(),
): UsageReportComputed {
    val isCost = tab == NaraUsageTab.COST
    val totalDays = snapshot.allDays.size
    val today = Instant.ofEpochMilli(nowEpochMs).atZone(zoneId).toLocalDate()
    val ranges = calendarRangesFor(range, today)

    val parsedDays = snapshot.allDays.mapIndexedNotNull { idx, iso ->
        runCatching { LocalDate.parse(iso) }.getOrNull()?.let { idx to it }
    }
    val currIndices = parsedDays
        .filter { (_, date) -> !date.isBefore(ranges.currentStart) && !date.isAfter(ranges.currentEnd) }
        .map { it.first }
    val prevIndices = parsedDays
        .filter { (_, date) -> !date.isBefore(ranges.previousStart) && !date.isAfter(ranges.previousEnd) }
        .map { it.first }

    val currDayStrings = currIndices.map { snapshot.allDays[it] }

    val filteredProviders = snapshot.providerSeries.filter { series ->
        selectedProviderId == null ||
            series.provider.equals(selectedProviderId, ignoreCase = true) ||
            series.key.equals(selectedProviderId, ignoreCase = true)
    }

    val filteredModels = snapshot.modelSeries.filter { model ->
        selectedProviderId == null ||
            (model.provider.isNotBlank() && model.provider.equals(selectedProviderId, ignoreCase = true))
    }

    fun providerDisplayName(item: UsageSeriesItem): String =
        providers.entries.firstOrNull { it.id.wire.equals(item.provider.ifBlank { item.key }, ignoreCase = true) }?.displayName
            ?: item.label.ifBlank { item.key }

    val isFullRange = totalDays == 0 || currIndices.size == totalDays

    val accountBreakdown = computeAccountBreakdown(
        snapshot = snapshot,
        isCost = isCost,
        selectedProviderId = selectedProviderId,
        currDayStrings = currDayStrings.toSet(),
        hasAllDays = totalDays > 0,
        isFullRange = isFullRange,
        providers = providers,
    )

    val providerEvaluations = filteredProviders.map { series ->
        val providerKey = series.provider.ifBlank { series.key }.trim().lowercase()
        series to evaluateSeriesSlice(
            series = series,
            sliceIndices = currIndices,
            totalDays = totalDays,
            accountHasKnownCost = providerKey in accountBreakdown.knownCostProviders,
            accountHasUnpriced = providerKey in accountBreakdown.unpricedProviders,
            isFullRange = isFullRange,
        )
    }

    val visibleEvaluations = if (totalDays > 0) {
        providerEvaluations.filter { it.second.hasActivity }
    } else {
        providerEvaluations
    }

    val emptyForFilter = selectedProviderId != null && filteredProviders.isEmpty()
    val fallbackTotals = snapshot.tokenTotals.takeIf { isFullRange }
    val overallAmount = snapshot.totalCostUsd?.takeIf { isFullRange && it.isFinite() }
    val fallbackStatus = fallbackTotals?.costStatus?.trim()?.lowercase().orEmpty()
    val selectedDays = if (isCost && !isFullRange && selectedProviderId == null && filteredProviders.isEmpty()) {
        currDayStrings.mapNotNull { snapshot.dailyTotals[it] }
    } else {
        emptyList()
    }
    val selectedAmounts = selectedDays.mapNotNull { it.knownAmount() }
    val fallbackKnownCost = when {
        fallbackTotals?.resolvedCostUsd?.isFinite() == true -> fallbackTotals.resolvedCostUsd
        overallAmount != null && (fallbackStatus != "unknown" || overallAmount > 0.0) -> overallAmount
        accountBreakdown.hasKnownCost -> accountBreakdown.knownCostTotal
        selectedAmounts.isNotEmpty() -> selectedAmounts.sum()
        else -> fallbackTotals?.knownAmount()
    }
    val fallbackHasUnpriced = filteredProviders.isEmpty() && (
        fallbackTotals?.hasUnpricedAmount() == true ||
            accountBreakdown.unpricedProviders.isNotEmpty() ||
            selectedDays.any { it.hasUnpricedAmount() } ||
            (!isFullRange && currIndices.isNotEmpty() && !accountBreakdown.hasKnownCost &&
                selectedDays.size < currIndices.size)
        )
    val fallbackAllUnpriced = isCost &&
        !emptyForFilter &&
        filteredProviders.isEmpty() &&
        fallbackKnownCost == null &&
        (totalDays == 0 || fallbackHasUnpriced)
    val fallbackPartialUnpriced = isCost &&
        !emptyForFilter &&
        filteredProviders.isEmpty() &&
        fallbackKnownCost != null &&
        fallbackHasUnpriced

    val allUnpriced = isCost && (
        (visibleEvaluations.isNotEmpty() && visibleEvaluations.all { it.second.allUnpriced }) ||
            fallbackAllUnpriced
        )
    val hasPartialUnpriced = isCost && !allUnpriced && (
        visibleEvaluations.any { it.second.allUnpriced || it.second.hasPartialUnpriced } ||
            fallbackPartialUnpriced
        )

    val grandTotalCost = when {
        emptyForFilter -> 0.0
        filteredProviders.isNotEmpty() -> visibleEvaluations.filterNot { it.second.allUnpriced }.sumOf { it.second.knownCost }
        fallbackKnownCost != null -> fallbackKnownCost
        else -> 0.0
    }
    val grandTotalTokens = when {
        emptyForFilter -> 0L
        filteredProviders.isNotEmpty() -> visibleEvaluations.sumOf { it.second.tokens }
        totalDays == 0 -> snapshot.tokenTotals?.totalTokens ?: 0L
        else -> 0L
    }

    val totalValueText = when {
        isCost && emptyForFilter -> UiFormat.usd(0.0)
        isCost && allUnpriced -> "가격을 몰라요"
        isCost -> UiFormat.usd(grandTotalCost)
        else -> formatTokenCountKo(grandTotalTokens)
    }

    val prevComparison = if (prevIndices.isNotEmpty() && filteredProviders.isNotEmpty()) {
        val prevEvals = filteredProviders.map { evaluateSeriesSlice(it, prevIndices, totalDays) }
        val prevActive = prevEvals.filter { it.hasActivity }
        if (prevActive.isEmpty()) {
            null
        } else if (isCost) {
            val prevAllUnpriced = prevActive.all { it.allUnpriced }
            if (prevAllUnpriced) null else "${ranges.previousLabel} ${UiFormat.usd(prevActive.filterNot { it.allUnpriced }.sumOf { it.knownCost })}"
        } else {
            "${ranges.previousLabel} ${formatTokenCountKo(prevActive.sumOf { it.tokens })}"
        }
    } else {
        null
    }

    val periodFallbackLabel = when (range) {
        NaraUsageRange.DAY -> shortDayLabel(today.toString())
        NaraUsageRange.WEEK, NaraUsageRange.MONTH ->
            "${shortDayLabel(ranges.currentStart.toString())}부터 ${shortDayLabel(today.toString())}까지"
    }

    val comparisonText = when {
        isCost && allUnpriced -> null
        prevComparison != null -> prevComparison
        else -> periodFallbackLabel
    }

    val canDrawResolvedCostDaily = isCost && filteredProviders.isNotEmpty() && filteredProviders.all {
        it.dailyResolvedCostUsd.size == totalDays
    }
    val canDrawRawCostDaily = isCost && filteredProviders.isNotEmpty() && filteredProviders.all {
        it.dailyResolvedCostUsd.isEmpty() && it.dailyCostUsd.size == totalDays
    }
    val canDrawTokenDaily = !isCost && filteredProviders.isNotEmpty() && filteredProviders.all {
        it.dailyTokens.size == totalDays
    }

    val dailyPoints = if (currIndices.isEmpty() || range == NaraUsageRange.DAY || allUnpriced || emptyForFilter) {
        emptyList()
    } else if (canDrawResolvedCostDaily) {
        currIndices.map { dayIndex ->
            val sum = filteredProviders.sumOf { series ->
                knownDailyCostUsd(series, dayIndex, totalDays) ?: 0.0
            }
            NaraUsageDailyBarPoint(label = shortDayLabel(snapshot.allDays[dayIndex]), value = sum)
        }
    } else if (canDrawRawCostDaily) {
        currIndices.map { dayIndex ->
            val sum = filteredProviders.sumOf { it.dailyCostUsd[dayIndex] }
            NaraUsageDailyBarPoint(label = shortDayLabel(snapshot.allDays[dayIndex]), value = sum)
        }
    } else if (canDrawTokenDaily) {
        currIndices.map { dayIndex ->
            val sum = filteredProviders.sumOf { it.dailyTokens[dayIndex] }.toDouble()
            NaraUsageDailyBarPoint(label = shortDayLabel(snapshot.allDays[dayIndex]), value = sum)
        }
    } else {
        emptyList()
    }

    val peak = dailyPoints.maxByOrNull { it.value }?.takeIf { it.value > 0.0 }
    val peakCaption = peak?.let {
        val formatted = if (isCost) UiFormat.usd(it.value) else formatTokenCountKo(it.value.toLong())
        "가장 많은 날은 ${it.label}, ${formatted}이에요."
    }

    val matchedModelKeys = mutableSetOf<String>()

    val cards = if (isCost) {
        visibleEvaluations.map { (series, eval) ->
            val providerId = series.provider.ifBlank { series.key }
            val modelsForProvider = filteredModels.filter {
                it.provider.isNotBlank() && it.provider.equals(providerId, ignoreCase = true)
            }
            val modelRows = modelsForProvider.mapNotNull { model ->
                val modelEval = evaluateSeriesSlice(model, currIndices, totalDays, isFullRange = isFullRange)
                if (totalDays > 0 && !modelEval.hasActivity) return@mapNotNull null
                matchedModelKeys.add(model.key)
                NaraUsageBreakdownRow(
                    label = model.label,
                    valueText = if (modelEval.allUnpriced) "가격 모름" else UiFormat.usd(modelEval.knownCost),
                    isMuted = modelEval.allUnpriced,
                )
            }
            val share = if (!eval.allUnpriced && grandTotalCost > 0.0) (eval.knownCost / grandTotalCost).toFloat() else null
            UsageProviderBreakdownData(
                providerId = series.key,
                displayName = providerDisplayName(series),
                headlineText = if (eval.allUnpriced) "가격을 몰라요" else UiFormat.usd(eval.knownCost),
                shareRatio = share,
                rows = modelRows,
            )
        }
    } else {
        visibleEvaluations.map { (series, eval) ->
            val providerId = series.provider.ifBlank { series.key }
            val modelsForProvider = filteredModels.filter {
                it.provider.isNotBlank() && it.provider.equals(providerId, ignoreCase = true)
            }
            val modelRows = modelsForProvider.mapNotNull { model ->
                val modelEval = evaluateSeriesSlice(model, currIndices, totalDays)
                if (totalDays > 0 && !modelEval.hasActivity) return@mapNotNull null
                matchedModelKeys.add(model.key)
                NaraUsageBreakdownRow(
                    label = model.label,
                    valueText = formatTokenCountKo(modelEval.tokens),
                )
            }
            val share = if (grandTotalTokens > 0L) (eval.tokens.toFloat() / grandTotalTokens.toFloat()) else null
            UsageProviderBreakdownData(
                providerId = series.key,
                displayName = providerDisplayName(series),
                headlineText = formatTokenCountKo(eval.tokens),
                shareRatio = share,
                rows = modelRows,
            )
        }
    }

    val unmappedModelCard = if (selectedProviderId == null) {
        val unmappedRows = filteredModels
            .filter { it.key !in matchedModelKeys }
            .mapNotNull { model ->
                val modelEval = evaluateSeriesSlice(model, currIndices, totalDays, isFullRange = isFullRange)
                if (totalDays > 0 && !modelEval.hasActivity) return@mapNotNull null
                NaraUsageBreakdownRow(
                    label = model.label,
                    valueText = when {
                        isCost && modelEval.allUnpriced -> "가격 모름"
                        isCost -> UiFormat.usd(modelEval.knownCost)
                        else -> formatTokenCountKo(modelEval.tokens)
                    },
                    isMuted = isCost && modelEval.allUnpriced,
                )
            }
        if (unmappedRows.isNotEmpty()) {
            UsageProviderBreakdownData(
                providerId = "unmapped-models",
                displayName = if (cards.isEmpty()) "모델별 내역" else "기타 모델",
                headlineText = null,
                shareRatio = null,
                rows = unmappedRows,
            )
        } else {
            null
        }
    } else {
        null
    }

    val periodTotals = if (!isCost && selectedProviderId == null) {
        val matchedDays = currDayStrings.mapNotNull { snapshot.dailyTotals[it] }
        when {
            matchedDays.isNotEmpty() -> Triple(
                matchedDays.sumOf { it.inputTokens },
                matchedDays.sumOf { it.outputTokens },
                matchedDays.sumOf { it.cacheTokens },
            )
            snapshot.dailyTotals.isEmpty() && snapshot.tokenTotals != null && (totalDays == 0 || currIndices.size == totalDays) ->
                Triple(
                    snapshot.tokenTotals!!.inputTokens,
                    snapshot.tokenTotals!!.outputTokens,
                    snapshot.tokenTotals!!.cacheTokens,
                )
            else -> null
        }
    } else {
        null
    }

    val accountCard = accountBreakdown.card
    val accountEmptyMessage = accountBreakdown.emptyMessage
    val accountHasPartialUnpriced = accountBreakdown.hasPartialUnpriced

    return UsageReportComputed(
        totalValueText = totalValueText,
        comparisonText = comparisonText,
        allUnpriced = allUnpriced,
        hasPartialUnpriced = hasPartialUnpriced || accountHasPartialUnpriced,
        dailyPoints = dailyPoints,
        firstDayLabel = dailyPoints.firstOrNull()?.label.orEmpty(),
        lastDayLabel = dailyPoints.lastOrNull()?.label.orEmpty(),
        peakCaption = peakCaption,
        providerCards = cards,
        unmappedModelCard = unmappedModelCard,
        accountCard = accountCard,
        accountEmptyMessage = accountEmptyMessage,
        tokenInputText = periodTotals?.let { formatTokenCountKo(it.first) },
        tokenOutputText = periodTotals?.let { formatTokenCountKo(it.second) },
        tokenCacheText = periodTotals?.let { formatTokenCountKo(it.third) },
    )
}

private fun UsageTokenTotals.hasUnpricedAmount(): Boolean =
    costStatus.trim().lowercase() in setOf("partial", "unknown") || unpricedTurns > 0 ||
        (resolvedCostUsd == null && costUsd == null && (turns > 0 || totalTokens > 0L))

private fun UsageTokenTotals.knownAmount(): Double? {
    resolvedCostUsd?.takeIf(Double::isFinite)?.let { return it }
    val status = costStatus.trim().lowercase()
    val raw = costUsd?.takeIf(Double::isFinite)
    return when {
        raw != null && raw > 0.0 -> raw
        status == "unknown" -> null
        status == "partial" -> raw ?: 0.0
        unpricedTurns > 0 && turns <= unpricedTurns -> null
        else -> raw
    }
}

private data class AccountBreakdownResult(
    val card: UsageProviderBreakdownData?,
    val emptyMessage: String?,
    val hasPartialUnpriced: Boolean = false,
    val hasKnownCost: Boolean = false,
    val knownCostTotal: Double = 0.0,
    val knownCostProviders: Set<String> = emptySet(),
    val unpricedProviders: Set<String> = emptySet(),
)

private data class AccountAggregateEntry(
    val provider: String,
    val accountId: String,
    val label: String,
    var tokens: Long = 0L,
    var knownCost: Double = 0.0,
    var hasKnownCost: Boolean = false,
    var hasUnpriced: Boolean = false,
)

private fun computeAccountBreakdown(
    snapshot: UsageSnapshot,
    isCost: Boolean,
    selectedProviderId: String?,
    currDayStrings: Set<String>,
    hasAllDays: Boolean,
    isFullRange: Boolean,
    providers: ProviderDirectory,
): AccountBreakdownResult {
    fun matchesProvider(provider: String): Boolean =
        selectedProviderId == null || provider.equals(selectedProviderId, ignoreCase = true)

    fun displayAccountLabel(provider: String, accountId: String, rawLabel: String): String {
        val accLabel = formatAccountLabelKo(accountId, rawLabel.takeIf { it.isNotBlank() && it != accountId })
        if (selectedProviderId != null) return accLabel
        val providerLabel = providers.entries
            .firstOrNull { it.id.wire.equals(provider, ignoreCase = true) }
            ?.displayName
            ?: provider
        return if (providerLabel.isBlank()) accLabel else "$providerLabel · $accLabel"
    }

    val hasMultipleAccounts = snapshot.providerEntries
        .filter { matchesProvider(it.provider) }
        .groupBy { it.provider.trim().lowercase() }
        .values
        .any { entries -> entries.map { it.accountId }.distinct().size > 1 }

    val dailyRows = snapshot.dailyByAccount
    val summaryBuckets = snapshot.byAccount

    if (dailyRows == null && summaryBuckets == null) {
        return AccountBreakdownResult(
            card = null,
            emptyMessage = if (hasMultipleAccounts) "계정별 집계 정보가 없어요." else null,
        )
    }

    val aggregates = linkedMapOf<String, AccountAggregateEntry>()
    fun record(provider: String, accountId: String, label: String, totals: UsageTokenTotals) {
        val key = "${provider.trim().lowercase()}:${accountId.trim()}"
        val entry = aggregates.getOrPut(key) {
            AccountAggregateEntry(
                provider = provider.trim(),
                accountId = accountId.trim(),
                label = label,
            )
        }
        entry.tokens += totals.totalTokens.coerceAtLeast(0L)
        val status = totals.costStatus.trim().lowercase()
        val resolved = totals.resolvedCostUsd?.takeIf(Double::isFinite)
        val rawCost = totals.costUsd?.takeIf(Double::isFinite)
        val unpriced = status == "unknown" || status == "partial" || totals.unpricedTurns > 0
        when {
            resolved != null -> {
                entry.knownCost += resolved
                entry.hasKnownCost = true
                if (unpriced) entry.hasUnpriced = true
            }
            unpriced -> {
                if (rawCost != null && (rawCost > 0.0 || (status != "unknown" && totals.turns > totals.unpricedTurns))) {
                    entry.knownCost += rawCost
                    entry.hasKnownCost = true
                }
                entry.hasUnpriced = true
            }
            rawCost != null && (totals.turns > 0 || rawCost > 0.0) -> {
                entry.knownCost += rawCost
                entry.hasKnownCost = true
            }
            totals.turns > 0 -> entry.hasUnpriced = true
        }
    }

    val hasDailyRows = !dailyRows.isNullOrEmpty()
    if (hasDailyRows) {
        dailyRows!!.filter { row ->
            matchesProvider(row.provider) && (!hasAllDays || row.date in currDayStrings)
        }.forEach { row ->
            record(row.provider, row.accountId, row.label, row.totals)
        }
    } else if (!summaryBuckets.isNullOrEmpty() && isFullRange) {
        summaryBuckets.filter { bucket -> matchesProvider(bucket.provider) }.forEach { bucket ->
            record(bucket.provider, bucket.accountId, bucket.label, bucket.totals)
        }
    }

    if (aggregates.isEmpty()) {
        val hasSummaryFallback = !summaryBuckets.isNullOrEmpty()
        val emptyMsg = when {
            !hasDailyRows && !isFullRange && hasSummaryFallback -> "이 기간의 계정별 집계 정보가 없어요."
            hasMultipleAccounts -> "이 기간의 계정별 사용 기록이 없어요."
            else -> null
        }
        return AccountBreakdownResult(card = null, emptyMessage = emptyMsg)
    }

    val entries = aggregates.values.toList()
    val rows = entries.map { entry ->
        val valueText: String
        val muted: Boolean
        if (isCost) {
            when {
                entry.hasKnownCost && entry.hasUnpriced -> {
                    valueText = "${UiFormat.usd(entry.knownCost)} (일부)"
                    muted = false
                }
                entry.hasKnownCost -> {
                    valueText = UiFormat.usd(entry.knownCost)
                    muted = false
                }
                entry.hasUnpriced -> {
                    valueText = "가격 모름"
                    muted = true
                }
                else -> {
                    valueText = "기록 없음"
                    muted = true
                }
            }
        } else {
            valueText = formatTokenCountKo(entry.tokens)
            muted = false
        }
        NaraUsageBreakdownRow(
            label = displayAccountLabel(entry.provider, entry.accountId, entry.label),
            valueText = valueText,
            isMuted = muted,
        )
    }

    val anyKnown = entries.any { it.hasKnownCost }
    val anyUnpriced = entries.any { it.hasUnpriced }
    val partialUnpriced = isCost && anyKnown && anyUnpriced
    val headlineText = if (isCost) {
        when {
            partialUnpriced -> "확인된 비용 ${UiFormat.usd(entries.sumOf { it.knownCost })}"
            anyKnown -> UiFormat.usd(entries.sumOf { it.knownCost })
            anyUnpriced -> "가격을 몰라요"
            else -> "기록 없음"
        }
    } else {
        formatTokenCountKo(entries.sumOf { it.tokens })
    }

    val knownCostProviders = entries
        .filter { it.hasKnownCost }
        .map { it.provider.trim().lowercase() }
        .toSet()
    val unpricedProviders = entries
        .filter { it.hasUnpriced }
        .map { it.provider.trim().lowercase() }
        .toSet()

    val knownCostTotal = entries.filter { it.hasKnownCost }.sumOf { it.knownCost }

    return AccountBreakdownResult(
        card = UsageProviderBreakdownData(
            providerId = "by-account",
            displayName = "계정별",
            headlineText = headlineText,
            shareRatio = null,
            rows = rows,
        ),
        emptyMessage = null,
        hasPartialUnpriced = partialUnpriced,
        hasKnownCost = anyKnown,
        knownCostTotal = knownCostTotal,
        knownCostProviders = knownCostProviders,
        unpricedProviders = unpricedProviders,
    )
}

private fun shortDayLabel(isoDate: String): String =
    runCatching { LocalDate.parse(isoDate).let { "${it.monthValue}월 ${it.dayOfMonth}일" } }.getOrDefault(isoDate)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun NaraUsageSheet(
    state: Loadable<UsageSnapshot>,
    activeHost: HostProfile?,
    providers: ProviderDirectory,
    nowEpochMs: Long,
    isRefreshing: Boolean,
    isOffline: Boolean,
    onRefresh: () -> Unit,
    onOpenSettings: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    refreshError: String? = null,
    asFullScreen: Boolean = false,
    authExpired: Boolean = false,
    onOpenPairing: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    var selectedTab by rememberSaveable { mutableStateOf(NaraUsageTab.LIMITS) }
    var selectedRange by rememberSaveable { mutableStateOf(NaraUsageRange.WEEK) }
    var selectedLimitGrouping by rememberSaveable { mutableStateOf(UsageLimitGrouping.BY_PROVIDER) }
    var filtersExpanded by rememberSaveable { mutableStateOf(false) }
    var selectedProviderId by rememberSaveable { mutableStateOf<String?>(null) }
    var expandedAccounts by rememberSaveable { mutableStateOf(emptyList<String>()) }

    val isUnpaired = activeHost == null
    val isTemporaryOffline = !isUnpaired && !authExpired && isOffline
    val isNetworkBlocked = isUnpaired || authExpired || isTemporaryOffline

    val activeHostLabel = activeHost?.displayName?.ifBlank { UiFormat.hostLabel(activeHost.baseUrl) }.orEmpty()
    val loadedSnapshot = (state as? Loadable.Loaded)?.value

    val providerBuild = remember(loadedSnapshot, activeHostLabel, nowEpochMs, selectedProviderId, providers) {
        loadedSnapshot?.let {
            buildUsageProviderGroups(
                snapshot = it,
                hostLabel = activeHostLabel,
                nowEpochMs = nowEpochMs,
                selectedProviderId = selectedProviderId,
                providers = providers,
            )
        }
    }

    val hasActiveFilter = selectedProviderId != null
    val currentProviderLabel = providerBuild?.availableProviders?.firstOrNull { it.id == selectedProviderId.orEmpty() }?.label ?: "전체 AI"
    val staleBannerMessage = if (!isNetworkBlocked && loadedSnapshot != null) {
        when {
            !refreshError.isNullOrBlank() ->
                "사용량을 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요. (${refreshError.trim()})"
            providerBuild?.staleNames?.isNotEmpty() == true ->
                formatStaleRefreshBanner(providerBuild.staleNames)
            loadedSnapshot.limitsFailed && loadedSnapshot.windows.isEmpty() ->
                "${activeHostLabel.ifBlank { "현재 컴퓨터" }} 한도를 불러오지 못했어요."
            else -> null
        }
    } else {
        null
    }
    val limitCooldownSeconds = if (selectedTab == NaraUsageTab.LIMITS) {
        providerBuild?.cooldownSeconds
    } else {
        null
    }

    val controller = if (asFullScreen) null else LocalNaraSheetController.current
    val currentOnDismiss by rememberUpdatedState {
        filtersExpanded = false
        onDismiss()
    }
    var admitted by remember(controller) { mutableStateOf(controller == null) }
    DisposableEffect(controller) {
        if (controller != null) {
            admitted = controller.openSheet(NARA_USAGE_SHEET_ID) { currentOnDismiss() }
        }
        onDispose {
            if (controller != null && admitted) {
                controller.clearSheetSlot(NARA_USAGE_SHEET_ID)
            }
        }
    }
    if (!admitted) return

    val dismissAction: () -> Unit = {
        if (controller != null) controller.closeSheet(NARA_USAGE_SHEET_ID) else currentOnDismiss()
    }

    val body: @Composable () -> Unit = {
        if (!asFullScreen) {
            LocalNaraBackHandler.current?.invoke(true, dismissAction)
        }
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = NaraTouchMetrics.touchTarget),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                NaraPillSegmentedTabs(
                    options = NaraUsageTab.entries.map { it to it.label },
                    selectedOption = selectedTab,
                    onSelect = { selectedTab = it },
                    modifier = Modifier.weight(1f),
                    optionTagPrefix = "nara-usage-tab",
                    outerPadding = AgentFlowSpacing.s1u,
                    itemMinHeight = NaraTouchMetrics.touchTarget,
                    compactTypography = true,
                )
                NaraUsageFilterToggleButton(
                    expanded = filtersExpanded,
                    hasActiveFilter = hasActiveFilter,
                    contentDescriptionText = "거르기, 지금 ${activeHostLabel.ifBlank { "현재 컴퓨터" }}, $currentProviderLabel",
                    onClick = { filtersExpanded = !filtersExpanded },
                )
                if (!asFullScreen) {
                    IconButton(
                        onClick = dismissAction,
                        modifier = Modifier.size(NaraTouchMetrics.touchTarget),
                    ) {
                        Icon(
                            imageVector = DsIcons.Close,
                            contentDescription = "닫기",
                            tint = tokens.fg2,
                            modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                        )
                    }
                }
            }
            if (filtersExpanded) {
                Column(
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    modifier = Modifier.testTag("nara-usage-filters"),
                ) {
                    if (activeHostLabel.isNotBlank()) {
                        Text(
                            text = activeHostLabel,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(horizontal = AgentFlowSpacing.s1u),
                        )
                    }
                    val aiOptions = providerBuild?.availableProviders.orEmpty().ifEmpty {
                        listOf(NaraUsageFilterOption(id = "", label = "전체 AI"))
                    }
                    NaraUsageFilterChipRow(
                        options = aiOptions,
                        selectedId = selectedProviderId,
                        onSelect = { selectedProviderId = it },
                        tagPrefix = "nara-usage-ai",
                    )
                }
            }
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f, fill = false)
                    .verticalScroll(rememberScrollState())
                    .padding(bottom = AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
            when {
                isUnpaired -> {
                    NaraNote(
                        title = "연결된 Nara가 없어요",
                        reason = "기기를 연결하면 사용량과 한도를 확인할 수 있어요.",
                        actionLabel = if (onOpenPairing != null) "기기 연결" else null,
                        onAction = onOpenPairing,
                    )
                }
                authExpired -> {
                    NaraReconnectionNote(
                        draftCleared = false,
                        onReconnect = onOpenPairing ?: onRefresh,
                    )
                }
                isTemporaryOffline -> {
                    NaraNote(
                        title = "연결이 끊겼어요",
                        reason = "다시 연결되면 최신 사용량을 보여 줘요.",
                        actionLabel = "다시 시도",
                        onAction = onRefresh,
                    )
                }
            }

            when {
                isNetworkBlocked && loadedSnapshot == null -> Unit
                state is Loadable.Idle || state is Loadable.Loading -> {
                    UsageLoadingSkeleton()
                }
                state is Loadable.Failed -> {
                    NaraNote(
                        title = "사용량을 불러오지 못했어요",
                        reason = state.message,
                        actionLabel = "다시 불러오기",
                        onAction = onRefresh,
                        isError = true,
                    )
                }
                loadedSnapshot != null && selectedTab == NaraUsageTab.LIMITS -> {
                    val result = requireNotNull(providerBuild)
                    if (result.groups.isEmpty()) {
                        NaraNote(
                            title = if (selectedProviderId != null) {
                                "고른 AI의 한도 정보가 없어요"
                            } else {
                                "관측된 구독 한도가 없어요"
                            },
                            reason = "프로바이더가 한도를 알려 주면 여기에서 보여 줘요.",
                        )
                    } else {
                        val accountCards = remember(result.groups) {
                            result.groups.flatMap { group ->
                                group.accounts.map { account ->
                                    val lowest = account.lowestWindow()?.remainingPercent ?: Int.MAX_VALUE
                                    Triple(
                                        lowest,
                                        NaraUsageProviderGroup(
                                            providerId = group.providerId,
                                            displayName = "${account.accountLabel} · ${group.displayName}",
                                            unavailableReason = group.unavailableReason,
                                            accounts = listOf(account),
                                        ),
                                        account.accountId,
                                    )
                                }
                            }.sortedBy { it.first }.map { it.second }
                        }
                        if (accountCards.size > 1) {
                            NaraPillSegmentedTabs(
                                options = UsageLimitGrouping.entries.map { it to it.label },
                                selectedOption = selectedLimitGrouping,
                                onSelect = { selectedLimitGrouping = it },
                                modifier = Modifier.fillMaxWidth(),
                                itemMinHeight = NaraTouchMetrics.touchTarget,
                                optionTagPrefix = "nara-usage-grouping",
                            )
                        }
                        val displayedGroups = if (selectedLimitGrouping == UsageLimitGrouping.BY_ACCOUNT && accountCards.size > 1) {
                            accountCards
                        } else {
                            result.groups
                        }
                        displayedGroups.forEach { group ->
                            NaraUsageProviderCard(
                                group = group,
                                nowEpochMs = nowEpochMs,
                                warnRemainingPercent = loadedSnapshot.warnRemainingPercent,
                                expandedAccountKeys = expandedAccounts.toSet(),
                                onToggleAccount = { key ->
                                    expandedAccounts = if (key in expandedAccounts) {
                                        expandedAccounts - key
                                    } else {
                                        expandedAccounts + key
                                    }
                                },
                                showHostInAccountMeta = true,
                            )
                        }
                        if (result.hasAnyPaceTick) {
                            Text(
                                text = "세로 눈금은 초기화까지 남은 시간이에요. 막대가 눈금보다 길면 여유가 있어요.",
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg3,
                            )
                        }
                    }
                }
                loadedSnapshot != null -> {
                    val report = remember(loadedSnapshot, selectedTab, selectedRange, selectedProviderId, providers, nowEpochMs) {
                        computeUsageReportSection(
                            snapshot = loadedSnapshot,
                            tab = selectedTab,
                            range = selectedRange,
                            selectedProviderId = selectedProviderId,
                            providers = providers,
                            nowEpochMs = nowEpochMs,
                        )
                    }

                    NaraPillSegmentedTabs(
                        options = NaraUsageRange.entries.map { it to it.label },
                        selectedOption = selectedRange,
                        onSelect = { selectedRange = it },
                        modifier = Modifier.fillMaxWidth(),
                        itemMinHeight = NaraTouchMetrics.touchTarget,
                        optionTagPrefix = "nara-usage-range",
                    )

                    Column(
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                        modifier = Modifier.testTag("nara-usage-report-total"),
                    ) {
                        Text(
                            text = report.totalValueText,
                            style = MaterialTheme.typography.headlineMedium.copy(fontWeight = FontWeight.SemiBold),
                            color = tokens.fg,
                        )
                        if (!report.comparisonText.isNullOrBlank()) {
                            Text(
                                text = report.comparisonText,
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg3,
                            )
                        }
                    }

                    if (selectedTab == NaraUsageTab.TOKENS && report.tokenInputText != null) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(AgentFlowRadius.lg))
                                .background(tokens.lift)
                                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            TokenMetricCell(label = "입력", value = report.tokenInputText)
                            TokenMetricCell(label = "출력", value = report.tokenOutputText.orEmpty())
                            TokenMetricCell(label = "캐시", value = report.tokenCacheText.orEmpty())
                        }
                    }

                    if (report.dailyPoints.isNotEmpty()) {
                        NaraUsageDailyBarChart(
                            points = report.dailyPoints,
                            firstLabel = report.firstDayLabel,
                            lastLabel = report.lastDayLabel,
                            caption = report.peakCaption,
                        )
                    }

                    if (report.providerCards.isEmpty() && report.unmappedModelCard == null && report.accountCard == null) {
                        NaraNote(
                            title = "여기에는 아직 사용 기록이 없어요",
                            reason = "다른 AI나 기간을 골라 확인해 보세요.",
                        )
                    } else {
                        report.providerCards.forEach { card ->
                            NaraUsageBreakdownCard(
                                providerId = card.providerId,
                                displayName = card.displayName,
                                headlineValue = card.headlineText,
                                shareRatio = card.shareRatio,
                                rows = card.rows,
                            )
                        }
                        report.unmappedModelCard?.let { card ->
                            NaraUsageBreakdownCard(
                                providerId = card.providerId,
                                displayName = card.displayName,
                                headlineValue = card.headlineText,
                                shareRatio = card.shareRatio,
                                rows = card.rows,
                            )
                        }
                        report.accountCard?.let { card ->
                            NaraUsageBreakdownCard(
                                providerId = card.providerId,
                                displayName = card.displayName,
                                headlineValue = card.headlineText,
                                shareRatio = card.shareRatio,
                                rows = card.rows,
                                showBadge = false,
                                testTag = "nara-usage-account-breakdown",
                            )
                        }
                    }

                    report.accountEmptyMessage?.let { message ->
                        Text(
                            text = message,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                            modifier = Modifier.testTag("nara-usage-account-breakdown-unavailable"),
                        )
                    }

                    if (report.hasPartialUnpriced) {
                        Text(
                            text = "가격을 모르는 모델은 합계에서 뺐어요.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                        )
                    }
                    if (selectedTab == NaraUsageTab.COST && loadedSnapshot.isApiEquivalent) {
                        Text(
                            text = "구독은 API 값으로 셈했어요.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                        )
                    }
                    if (selectedTab == NaraUsageTab.TOKENS) {
                        Text(
                            text = "캐시는 앞에서 읽은 글을 다시 쓴 양이에요.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                        )
                    }
                }
            }

            if (staleBannerMessage != null) {
                NaraUsageStaleBanner(message = staleBannerMessage)
            }

            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                UsageFooterActionRow(
                    label = if (isRefreshing) "다시 재는 중" else "다시 재기",
                    subtitle = if (!isRefreshing && !isNetworkBlocked) {
                        limitCooldownSeconds?.let { "${it}초 뒤에 다시 잴 수 있어요" }
                    } else {
                        null
                    },
                    leading = {
                        if (isRefreshing) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(18.dp),
                                strokeWidth = AgentFlowBorder.thick,
                                color = tokens.fg2,
                            )
                        } else {
                            Icon(
                                imageVector = DsIcons.Retry,
                                contentDescription = null,
                                tint = if (isNetworkBlocked || limitCooldownSeconds != null) tokens.fg4 else tokens.fg2,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    },
                    enabled = !isNetworkBlocked && !isRefreshing && limitCooldownSeconds == null,
                    onClick = onRefresh,
                    modifier = Modifier.testTag("nara-usage-refresh-row"),
                )
                UsageFooterActionRow(
                    label = "한도와 경고",
                    leading = {
                        Icon(
                            imageVector = DsIcons.Bell,
                            contentDescription = null,
                            tint = tokens.fg2,
                            modifier = Modifier.size(20.dp),
                        )
                    },
                    trailing = {
                        Icon(
                            imageVector = DsIcons.Chevron,
                            contentDescription = null,
                            tint = tokens.fg4,
                            modifier = Modifier.size(16.dp),
                        )
                    },
                    enabled = true,
                    onClick = {
                        filtersExpanded = false
                        if (!asFullScreen) onDismiss()
                        onOpenSettings()
                    },
                    modifier = Modifier.testTag("nara-usage-settings-row"),
                )
            }
            Spacer(modifier = Modifier.height(AgentFlowSpacing.s1u))
        }
        }
    }
    if (asFullScreen) {
        Column(
            modifier = modifier
                .fillMaxSize()
                .background(tokens.bg)
                .testTag("nara-usage-screen"),
        ) {
            NaraHead(
                title = "사용량",
                onBack = dismissAction,
            )
            body()
        }
    } else {
        AgentFlowModalBottomSheet(
            onDismissRequest = dismissAction,
            modifier = modifier.testTag("nara-usage-sheet"),
            containerColor = tokens.bg,
            contentWindowInsets = { WindowInsets(0) },
        ) {
            body()
        }
    }
}

@Composable
private fun TokenMetricCell(label: String, value: String) {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
        Text(label, style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
        Text(value, style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold), color = tokens.fg)
    }
}

@Composable
private fun UsageLoadingSkeleton() {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("nara-usage-loading"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        repeat(2) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 104.dp)
                    .clip(RoundedCornerShape(AgentFlowRadius.xl))
                    .background(tokens.lift),
            )
        }
    }
}

@Composable
private fun UsageFooterActionRow(
    label: String,
    leading: @Composable () -> Unit,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .clip(RoundedCornerShape(AgentFlowRadius.md))
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        leading()
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = label,
                style = MaterialTheme.typography.bodyMedium,
                color = if (enabled) tokens.fg else tokens.fg4,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (!subtitle.isNullOrBlank()) {
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        trailing?.invoke()
    }
}
