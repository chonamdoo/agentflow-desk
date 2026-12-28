package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraPillSegmentedTabs
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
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
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LimitWindowRow
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.UsageSeriesItem
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.UiFormat
import java.time.LocalDate
import kotlin.math.max

internal const val NARA_USAGE_SHEET_ID = "nara-usage-sheet"

internal data class UsageProviderCardBuildResult(
    val groups: List<NaraUsageProviderGroup>,
    val availableProviders: List<NaraUsageFilterOption>,
    val staleNames: List<String>,
    val hasAnyPaceTick: Boolean,
)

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
        val id = resolveWindowProviderId(window)
        registerProvider(id)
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

        val accountsMap = linkedMapOf<String, MutableList<LimitWindowRow>>()
        val accountLabels = linkedMapOf<String, String>()
        val billingInactiveAccounts = linkedSetOf<String>()

        providerEntries.forEach { entry ->
            val accId = entry.accountId.ifBlank { "default" }
            if (entry.state == "billing_inactive") {
                billingInactiveAccounts.add(accId)
                accountsMap.getOrPut(accId) { mutableListOf() }
                accountLabels.putIfAbsent(accId, entry.accountLabel?.takeIf { it.isNotBlank() } ?: accId)
            }
        }

        providerWindows.forEach { row ->
            val accId = resolveWindowAccountId(row)
            accountsMap.getOrPut(accId) { mutableListOf() }.add(row)
            val label = row.accountLabel?.takeIf { it.isNotBlank() }
                ?: providerEntries.firstOrNull { it.accountId == accId }?.accountLabel?.takeIf { it.isNotBlank() }
                ?: accId
            accountLabels.putIfAbsent(accId, label)
        }

        val accounts = accountsMap.map { (accId, rows) ->
            val measuredMs = rows.mapNotNull { it.measuredAtEpochMs }.filter { it > 0L }.maxOrNull()
            val measuredLabel = measuredMs?.let { "${UiFormat.relativeAgo(nowEpochMs, it)} 확인" }.orEmpty()
            val isStale = rows.any { it.stale }
            if (isStale) {
                staleNames.add(hostLabel.ifBlank { displayName })
            }
            val mappedWindows = rows.map { row ->
                val remaining = row.remainingPercent
                val tick = computeTimeRemainingPercent(nowEpochMs, row.resetsAtEpochMs, row.windowMinutes)
                if (remaining != null && tick != null) {
                    hasAnyPaceTick = true
                }
                NaraUsageLimitWindow(
                    id = row.key.ifBlank { "$providerId:$accId:${row.rawLabel}" },
                    label = row.rawLabel.ifBlank { row.label },
                    remainingPercent = remaining,
                    resetsAtEpochMs = row.resetsAtEpochMs,
                    windowMinutes = row.windowMinutes,
                    isReached = row.isReached,
                    stale = row.stale,
                    measuredAtEpochMs = row.measuredAtEpochMs,
                )
            }
            NaraUsageAccountGroup(
                accountId = accId,
                accountLabel = accountLabels[accId].orEmpty().ifBlank { "기본 계정" },
                hostLabel = hostLabel,
                measuredAtLabel = measuredLabel,
                billingInactive = accId in billingInactiveAccounts,
                stale = isStale,
                windows = mappedWindows,
            )
        }

        val unavailableReason = if (accounts.isEmpty()) {
            providerEntries.firstNotNullOfOrNull { it.unavailableReason }?.let(::formatUnavailableReasonKo)
        } else {
            null
        }

        if (accounts.isNotEmpty() || unavailableReason != null) {
            groups.add(
                NaraUsageProviderGroup(
                    providerId = providerId,
                    displayName = displayName,
                    unavailableReason = unavailableReason,
                    accounts = accounts,
                ),
            )
        }
    }

    if (snapshot.limitsFailed && staleNames.isEmpty()) {
        staleNames.add(hostLabel.ifBlank { "현재 컴퓨터" })
    }

    return UsageProviderCardBuildResult(
        groups = groups,
        availableProviders = availableProviders,
        staleNames = staleNames.toList(),
        hasAnyPaceTick = hasAnyPaceTick,
    )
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
    val tokenInputText: String?,
    val tokenOutputText: String?,
    val tokenCacheText: String?,
)

internal data class UsageProviderBreakdownData(
    val providerId: String,
    val displayName: String,
    val headlineText: String,
    val shareRatio: Float?,
    val rows: List<NaraUsageBreakdownRow>,
)

internal fun computeUsageReportSection(
    snapshot: UsageSnapshot,
    tab: NaraUsageTab,
    range: NaraUsageRange,
    selectedProviderId: String?,
    providers: ProviderDirectory = ProviderDirectory(),
): UsageReportComputed {
    val isCost = tab == NaraUsageTab.COST
    val totalDays = snapshot.allDays.size
    val sliceCount = if (totalDays > 0) minOf(range.days, totalDays) else 0
    val startIndex = (totalDays - sliceCount).coerceAtLeast(0)
    val slicedDays = if (sliceCount > 0) snapshot.allDays.subList(startIndex, totalDays) else emptyList()

    val filteredProviders = snapshot.providerSeries.filter { series ->
        selectedProviderId == null ||
            series.provider.equals(selectedProviderId, ignoreCase = true) ||
            series.key.equals(selectedProviderId, ignoreCase = true)
    }

    val filteredModels = snapshot.modelSeries.filter { model ->
        selectedProviderId == null ||
            (model.provider.isNotBlank() && model.provider.equals(selectedProviderId, ignoreCase = true))
    }

    val hasDailyAligned = sliceCount > 0 && filteredProviders.isNotEmpty() && filteredProviders.all { series ->
        if (isCost) {
            series.dailyCostUsd.size == totalDays
        } else {
            series.dailyTokens.size == totalDays
        }
    }

    fun providerDisplayName(item: UsageSeriesItem): String =
        providers.entries.firstOrNull { it.id.wire.equals(item.provider.ifBlank { item.key }, ignoreCase = true) }?.displayName
            ?: item.label.ifBlank { item.key }

    val providerCostValues = filteredProviders.map { series ->
        val knownSum = if (hasDailyAligned) {
            series.dailyCostUsd.subList(startIndex, totalDays).sum()
        } else {
            series.resolvedCostUsd ?: series.costUsd
        }
        val unpriced = series.costStatus == "unknown" || (series.turns > 0 && series.unpricedTurns >= series.turns)
        Triple(series, knownSum, unpriced)
    }

    val providerTokenValues = filteredProviders.map { series ->
        val sum = if (hasDailyAligned) {
            series.dailyTokens.subList(startIndex, totalDays).sum()
        } else {
            series.tokens
        }
        series to sum
    }

    val allUnpriced = isCost && filteredProviders.isNotEmpty() && providerCostValues.all { it.third }
    val hasPartialUnpriced = isCost && !allUnpriced && (
        providerCostValues.any { it.third } ||
            filteredProviders.any { it.unpricedTurns > 0 } ||
            (selectedProviderId == null && (snapshot.tokenTotals?.unpricedTurns ?: 0) > 0)
        )

    val grandTotalCost = if (filteredProviders.isNotEmpty()) {
        providerCostValues.filterNot { it.third }.sumOf { it.second }
    } else {
        snapshot.totalCostUsd ?: 0.0
    }
    val grandTotalTokens = if (filteredProviders.isNotEmpty()) {
        providerTokenValues.sumOf { it.second }
    } else {
        snapshot.tokenTotals?.totalTokens ?: 0L
    }

    val totalValueText = when {
        isCost && allUnpriced -> "가격을 몰라요"
        isCost && filteredProviders.isEmpty() && snapshot.totalCostUsd == null -> "가격을 몰라요"
        isCost -> UiFormat.usd(grandTotalCost)
        else -> formatTokenCountKo(grandTotalTokens)
    }

    val comparisonText = when {
        isCost && allUnpriced -> null
        range == NaraUsageRange.MONTH && slicedDays.isNotEmpty() ->
            "${shortDayLabel(slicedDays.first())}부터 ${shortDayLabel(slicedDays.last())}까지"
        isCost && selectedProviderId == null && range == NaraUsageRange.MONTH && snapshot.previousTotals?.costUsd != null ->
            "이전 기간 ${UiFormat.usd(snapshot.previousTotals!!.costUsd!!)}"
        !isCost && selectedProviderId == null && range == NaraUsageRange.MONTH && snapshot.previousTotals != null ->
            "이전 기간 ${formatTokenCountKo(snapshot.previousTotals!!.totalTokens)}"
        else -> snapshot.rangeLabel.takeIf { it.isNotBlank() }
    }

    val dailyPoints = if (!hasDailyAligned || range == NaraUsageRange.DAY || allUnpriced) {
        emptyList()
    } else {
        List(sliceCount) { idx ->
            val dayIndex = startIndex + idx
            val sum = if (isCost) {
                filteredProviders.sumOf { it.dailyCostUsd[dayIndex] }
            } else {
                filteredProviders.sumOf { it.dailyTokens[dayIndex] }.toDouble()
            }
            NaraUsageDailyBarPoint(label = shortDayLabel(slicedDays[idx]), value = sum)
        }
    }

    val peak = dailyPoints.maxByOrNull { it.value }?.takeIf { it.value > 0.0 }
    val peakCaption = peak?.let {
        val formatted = if (isCost) UiFormat.usd(it.value) else formatTokenCountKo(it.value.toLong())
        "가장 많은 날은 ${it.label}, ${formatted}이에요."
    }

    val cards = if (isCost) {
        providerCostValues.map { (series, value, unpriced) ->
            val modelsForProvider = filteredModels.filter {
                it.provider.isNotBlank() && it.provider.equals(series.provider.ifBlank { series.key }, ignoreCase = true)
            }
            val modelRows = modelsForProvider.map { model ->
                val modelUnpriced = model.costStatus == "unknown" || (model.turns > 0 && model.unpricedTurns >= model.turns)
                val modelVal = if (model.dailyCostUsd.size == totalDays && sliceCount > 0) {
                    model.dailyCostUsd.subList(startIndex, totalDays).sum()
                } else {
                    model.resolvedCostUsd ?: model.costUsd
                }
                NaraUsageBreakdownRow(
                    label = model.label,
                    valueText = if (modelUnpriced) "가격 모름" else UiFormat.usd(modelVal),
                    isMuted = modelUnpriced,
                )
            }
            val share = if (!unpriced && grandTotalCost > 0.0) (value / grandTotalCost).toFloat() else null
            UsageProviderBreakdownData(
                providerId = series.key,
                displayName = providerDisplayName(series),
                headlineText = if (unpriced) "가격을 몰라요" else UiFormat.usd(value),
                shareRatio = share,
                rows = modelRows,
            )
        }
    } else {
        providerTokenValues.map { (series, value) ->
            val modelsForProvider = filteredModels.filter {
                it.provider.isNotBlank() && it.provider.equals(series.provider.ifBlank { series.key }, ignoreCase = true)
            }
            val modelRows = modelsForProvider.map { model ->
                val modelVal = if (model.dailyTokens.size == totalDays && sliceCount > 0) {
                    model.dailyTokens.subList(startIndex, totalDays).sum()
                } else {
                    model.tokens
                }
                NaraUsageBreakdownRow(
                    label = model.label,
                    valueText = formatTokenCountKo(modelVal),
                )
            }
            val share = if (grandTotalTokens > 0L) (value.toFloat() / grandTotalTokens.toFloat()) else null
            UsageProviderBreakdownData(
                providerId = series.key,
                displayName = providerDisplayName(series),
                headlineText = formatTokenCountKo(value),
                shareRatio = share,
                rows = modelRows,
            )
        }
    }

    val totals = if (!isCost && selectedProviderId == null && range == NaraUsageRange.MONTH) {
        snapshot.tokenTotals
    } else {
        null
    }

    return UsageReportComputed(
        totalValueText = totalValueText,
        comparisonText = comparisonText,
        allUnpriced = allUnpriced,
        hasPartialUnpriced = hasPartialUnpriced,
        dailyPoints = dailyPoints,
        firstDayLabel = dailyPoints.firstOrNull()?.label.orEmpty(),
        lastDayLabel = dailyPoints.lastOrNull()?.label.orEmpty(),
        peakCaption = peakCaption,
        providerCards = cards,
        tokenInputText = totals?.let { formatTokenCountKo(it.inputTokens) },
        tokenOutputText = totals?.let { formatTokenCountKo(it.outputTokens) },
        tokenCacheText = totals?.let { formatTokenCountKo(it.cacheTokens) },
    )
}

private fun shortDayLabel(isoDate: String): String =
    runCatching { LocalDate.parse(isoDate).let { "${it.monthValue}월 ${it.dayOfMonth}일" } }.getOrDefault(isoDate)

@Composable
internal fun NaraUsageSheet(
    state: Loadable<UsageSnapshot>,
    activeHost: HostProfile?,
    hosts: List<HostProfile>,
    providers: ProviderDirectory,
    nowEpochMs: Long,
    isRefreshing: Boolean,
    isOffline: Boolean,
    onRefresh: () -> Unit,
    onOpenSettings: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    var selectedTab by rememberSaveable { mutableStateOf(NaraUsageTab.LIMITS) }
    var selectedRange by rememberSaveable { mutableStateOf(NaraUsageRange.WEEK) }
    var filtersExpanded by rememberSaveable { mutableStateOf(false) }
    var selectedHostId by rememberSaveable { mutableStateOf<String?>(null) }
    var selectedProviderId by rememberSaveable { mutableStateOf<String?>(null) }
    var expandedAccounts by rememberSaveable { mutableStateOf(emptyList<String>()) }

    val hostOptions = remember(hosts, activeHost) {
        val list = linkedMapOf<String, String>()
        if (activeHost != null) {
            list[activeHost.id] = activeHost.displayName.ifBlank { UiFormat.hostLabel(activeHost.baseUrl) }
        }
        hosts.forEach { host ->
            list.putIfAbsent(host.id, host.displayName.ifBlank { UiFormat.hostLabel(host.baseUrl) })
        }
        buildList {
            add(NaraUsageFilterOption(id = "", label = "전체 컴퓨터"))
            list.forEach { (id, label) -> add(NaraUsageFilterOption(id = id, label = label)) }
        }
    }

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

    val hasActiveFilter = selectedHostId != null || selectedProviderId != null
    val currentHostLabel = hostOptions.firstOrNull { it.id == selectedHostId.orEmpty() }?.label ?: "전체 컴퓨터"
    val currentProviderLabel = providerBuild?.availableProviders?.firstOrNull { it.id == selectedProviderId.orEmpty() }?.label ?: "전체 AI"
    val selectedIsOtherHost = selectedHostId != null && activeHost != null && selectedHostId != activeHost.id

    NaraSheet(
        title = "사용량",
        onDismiss = {
            filtersExpanded = false
            onDismiss()
        },
        modifier = modifier.fillMaxHeight(0.88f).testTag("nara-usage-sheet"),
        sheetId = NARA_USAGE_SHEET_ID,
        headerActions = {
            NaraUsageFilterToggleButton(
                expanded = filtersExpanded,
                hasActiveFilter = hasActiveFilter,
                contentDescriptionText = "거르기, 지금 $currentHostLabel, $currentProviderLabel",
                onClick = { filtersExpanded = !filtersExpanded },
            )
        },
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f, fill = false)
                .verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            NaraPillSegmentedTabs(
                options = NaraUsageTab.entries.map { it to it.label },
                selectedOption = selectedTab,
                onSelect = { selectedTab = it },
                optionTagPrefix = "nara-usage-tab",
            )

            if (filtersExpanded) {
                Column(
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    modifier = Modifier.testTag("nara-usage-filters"),
                ) {
                    if (hostOptions.size > 1) {
                        NaraUsageFilterChipRow(
                            options = hostOptions,
                            selectedId = selectedHostId,
                            onSelect = { selectedHostId = it },
                            tagPrefix = "nara-usage-host",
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

            if (isOffline) {
                NaraReconnectionNote(
                    draftCleared = false,
                    onReconnect = onRefresh,
                )
            }

            when {
                selectedIsOtherHost -> {
                    NaraNote(
                        title = "이 컴퓨터의 사용량은 아직 불러오지 않았어요",
                        reason = "설정에서 컴퓨터를 전환하면 해당 컴퓨터의 한도와 사용량을 보여 줘요.",
                    )
                }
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
                        result.groups.forEach { group ->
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
                                showHostInAccountMeta = selectedHostId == null,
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

                    if (!isOffline) {
                        val bannerText = formatStaleRefreshBanner(result.staleNames)
                        if (bannerText != null) {
                            NaraUsageStaleBanner(message = bannerText)
                        }
                    }
                }
                loadedSnapshot != null -> {
                    val report = remember(loadedSnapshot, selectedTab, selectedRange, selectedProviderId, providers) {
                        computeUsageReportSection(
                            snapshot = loadedSnapshot,
                            tab = selectedTab,
                            range = selectedRange,
                            selectedProviderId = selectedProviderId,
                            providers = providers,
                        )
                    }

                    NaraPillSegmentedTabs(
                        options = NaraUsageRange.entries.map { it to it.label },
                        selectedOption = selectedRange,
                        onSelect = { selectedRange = it },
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

                    if (report.providerCards.isEmpty()) {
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

            HorizontalDivider(color = tokens.line)

            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                UsageFooterActionRow(
                    label = if (isRefreshing) "다시 재는 중" else "다시 재기",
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
                                tint = if (isOffline) tokens.fg4 else tokens.fg2,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    },
                    enabled = !isOffline && !isRefreshing,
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
                        onDismiss()
                        onOpenSettings()
                    },
                    modifier = Modifier.testTag("nara-usage-settings-row"),
                )
            }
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
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium,
            color = if (enabled) tokens.fg else tokens.fg4,
            modifier = Modifier.weight(1f),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        trailing?.invoke()
    }
}
