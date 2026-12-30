package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.ProviderBrandBadge
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale
import java.util.Locale
import kotlin.math.max
import kotlin.math.roundToInt
import kotlin.math.roundToLong

enum class NaraUsageTab(val label: String) {
    LIMITS("한도"),
    TOKENS("토큰"),
    COST("비용"),
}

enum class NaraUsageRange(val label: String, val days: Int) {
    DAY("오늘", 1),
    WEEK("이번 주", 7),
    MONTH("이번 달", 30),
}

enum class NaraPaceStatus(val label: String) {
    COMFORTABLE("여유 있음"),
    ON_TRACK("적정 속도"),
    FAST_BURN("빠른 소진"),
}

@Immutable
data class NaraUsageLimitWindow(
    val id: String,
    val label: String,
    val remainingPercent: Int?,
    val resetsAtEpochMs: Long?,
    val windowMinutes: Int?,
    val isReached: Boolean = remainingPercent == 0,
    val stale: Boolean = false,
    val measuredAtEpochMs: Long? = null,
)

@Immutable
data class NaraUsageAccountGroup(
    val accountId: String,
    val accountLabel: String,
    val hostLabel: String = "",
    val measuredAtLabel: String = "",
    val billingInactive: Boolean = false,
    val stale: Boolean = false,
    val windows: List<NaraUsageLimitWindow> = emptyList(),
    val unavailableReason: String? = null,
    val state: String = "unknown",
    val nextFetchAllowedAtEpochMs: Long? = null,
    val manualRefreshAllowed: Boolean = false,
) {
    fun lowestWindow(): NaraUsageLimitWindow? =
        windows.filter { it.remainingPercent != null }.minByOrNull { it.remainingPercent ?: Int.MAX_VALUE }

    fun worstWindow(): NaraUsageLimitWindow? {
        if (windows.isEmpty()) return null
        val lowest = lowestWindow()
        if (lowest != null) return lowest
        return windows.firstOrNull { it.isReached } ?: windows.first()
    }

    fun isAuthBlocked(): Boolean =
        state == "auth_failed" || state == "needs_login"

    fun isLow(warnRemainingPercent: Int): Boolean =
        isLowRemaining(lowestWindow()?.remainingPercent, warnRemainingPercent)
}

@Immutable
data class NaraUsageProviderGroup(
    val providerId: String,
    val displayName: String,
    val unavailableReason: String? = null,
    val accounts: List<NaraUsageAccountGroup> = emptyList(),
)

@Immutable
data class NaraUsageFilterOption(
    val id: String,
    val label: String,
)

@Immutable
data class NaraUsageBreakdownRow(
    val label: String,
    val valueText: String,
    val isMuted: Boolean = false,
)

@Immutable
data class NaraUsageDailyBarPoint(
    val label: String,
    val value: Double,
)

fun computeTimeRemainingPercent(
    nowEpochMs: Long,
    resetsAtEpochMs: Long?,
    windowMinutes: Int?,
): Float? {
    if (resetsAtEpochMs == null || resetsAtEpochMs <= nowEpochMs || windowMinutes == null || windowMinutes <= 0) return null
    val durationSeconds = windowMinutes.toLong() * 60L
    if (durationSeconds <= 0L) return null
    val remainingSeconds = max(0L, (resetsAtEpochMs - nowEpochMs) / 1000L)
    val ratio = (remainingSeconds.toDouble() / durationSeconds.toDouble()).coerceIn(0.0, 1.0)
    return ((ratio * 1000.0).roundToInt() / 10.0).toFloat()
}

fun computePaceStatus(
    remainingPercent: Int?,
    timeRemainingPercent: Float?,
): NaraPaceStatus? {
    if (remainingPercent == null || timeRemainingPercent == null) return null
    val delta = remainingPercent.toDouble() - timeRemainingPercent.toDouble()
    return when {
        delta > 5.0 -> NaraPaceStatus.COMFORTABLE
        delta < -5.0 -> NaraPaceStatus.FAST_BURN
        else -> NaraPaceStatus.ON_TRACK
    }
}

fun isLowRemaining(remainingPercent: Int?, warnRemainingPercent: Int): Boolean {
    if (remainingPercent == null || warnRemainingPercent <= 0) return false
    return remainingPercent in 1..warnRemainingPercent
}

fun formatResetCountdownKo(nowEpochMs: Long, resetsAtEpochMs: Long?): String? {
    if (resetsAtEpochMs == null || resetsAtEpochMs <= nowEpochMs) return null
    val remainingMinutes = max(0L, (resetsAtEpochMs - nowEpochMs) / 60_000L)
    val days = remainingMinutes / (24L * 60L)
    val hours = (remainingMinutes % (24L * 60L)) / 60L
    val minutes = remainingMinutes % 60L
    return when {
        days > 0L && hours > 0L -> "${days}일 ${hours}시간 뒤 초기화"
        days > 0L -> "${days}일 뒤 초기화"
        hours > 0L -> "${hours}시간 ${minutes}분 뒤 초기화"
        else -> "${minutes}분 뒤 초기화"
    }
}

fun formatStaleRefreshBanner(names: List<String>): String? {
    val clean = names.map { it.trim() }.filter { it.isNotEmpty() }.distinct()
    if (clean.isEmpty()) return null
    return "${clean.joinToString(", ")} 한도를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요."
}

fun formatTokenCountKo(tokens: Long): String {
    val safe = max(0L, tokens)
    if (safe < 10_000L) return String.format(Locale.US, "%,d", safe)
    val man = safe / 10_000.0
    val formatted = if (safe < 1_000_000L) {
        String.format(Locale.US, "%.1f", man).removeSuffix(".0")
    } else {
        man.roundToLong().toString()
    }
    return "${formatted}만"
}

@Composable
fun <T> NaraPillSegmentedTabs(
    options: List<Pair<T, String>>,
    selectedOption: T,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
    optionTagPrefix: String = "nara-usage-tab",
    outerPadding: Dp = AgentFlowSpacing.s0_5u,
    itemMinHeight: Dp = NaraTouchMetrics.minTouchTarget,
    compactTypography: Boolean = false,
    optionTag: (T, String) -> String = { _, label -> "$optionTagPrefix-$label" },
) {
    val tokens = AgentFlowTokens.colors
    val selectedColor = if (tokens.isDark) tokens.s3 else tokens.bg
    Row(
        modifier = modifier
            .clip(RoundedCornerShape(AgentFlowRadius.pill))
            .background(tokens.lift)
            .padding(outerPadding),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        options.forEach { (value, label) ->
            val isSelected = value == selectedOption
            Box(
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = itemMinHeight)
                    .clip(RoundedCornerShape(AgentFlowRadius.pill))
                    .background(if (isSelected) selectedColor else tokens.lift)
                    .clickable(role = Role.Tab, onClick = { onSelect(value) })
                    .semantics { selected = isSelected }
                    .testTag(optionTag(value, label)),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = label,
                    style = MaterialTheme.typography.labelLarge.copy(
                        fontSize = if (compactTypography) AgentFlowTypeScale.xs2Size else MaterialTheme.typography.labelLarge.fontSize,
                        fontWeight = when {
                            compactTypography && isSelected -> FontWeight.Medium
                            compactTypography -> FontWeight.Normal
                            isSelected -> FontWeight.SemiBold
                            else -> FontWeight.Medium
                        },
                    ),
                    color = if (isSelected) tokens.fg else tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
fun NaraUsageFilterToggleButton(
    expanded: Boolean,
    hasActiveFilter: Boolean,
    contentDescriptionText: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Box(
        modifier = modifier
            .size(NaraTouchMetrics.touchTarget)
            .clip(RoundedCornerShape(AgentFlowRadius.md))
            .background(if (expanded) tokens.s2 else tokens.sheetBg.copy(alpha = 0f))
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = contentDescriptionText }
            .testTag("nara-usage-filter-toggle"),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = DsIcons.Filter,
            contentDescription = null,
            tint = if (expanded || hasActiveFilter) tokens.fg else tokens.fg3,
            modifier = Modifier.size(20.dp),
        )
        if (hasActiveFilter) {
            Box(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(top = AgentFlowSpacing.s2_5u, end = AgentFlowSpacing.s2_5u)
                    .size(6.dp)
                    .clip(CircleShape)
                    .background(tokens.fg)
                    .testTag("nara-usage-filter-dot"),
            )
        }
    }
}

@Composable
fun NaraUsageFilterChipRow(
    options: List<NaraUsageFilterOption>,
    selectedId: String?,
    onSelect: (String?) -> Unit,
    modifier: Modifier = Modifier,
    tagPrefix: String = "nara-usage-chip",
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        options.forEach { option ->
            val targetId = option.id.ifBlank { null }
            val isSelected = selectedId == targetId
            val chipBg = if (isSelected) {
                if (tokens.isDark) tokens.s3 else tokens.sel
            } else {
                tokens.lift
            }
            Box(
                modifier = Modifier
                    .heightIn(min = NaraTouchMetrics.minTouchTarget)
                    .clip(RoundedCornerShape(AgentFlowRadius.pill))
                    .background(chipBg)
                    .clickable(role = Role.Button, onClick = { onSelect(targetId) })
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u)
                    .semantics { selected = isSelected }
                    .testTag("$tagPrefix-${option.id.ifBlank { "all" }}"),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = option.label,
                    style = MaterialTheme.typography.labelMedium.copy(
                        fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
                    ),
                    color = if (isSelected) tokens.fg else tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
fun NaraUsageProviderBadge(
    displayName: String,
    modifier: Modifier = Modifier,
    providerId: String = "",
) {
    ProviderBrandBadge(
        providerId = providerId,
        displayName = displayName,
        modifier = modifier,
        size = 20.dp,
        showTile = false,
    )
}

@Composable
fun NaraUsageProviderCard(
    group: NaraUsageProviderGroup,
    nowEpochMs: Long,
    warnRemainingPercent: Int,
    expandedAccountKeys: Set<String>,
    onToggleAccount: (String) -> Unit,
    modifier: Modifier = Modifier,
    showHostInAccountMeta: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(AgentFlowRadius.xl))
            .background(tokens.lift)
            .padding(
                start = AgentFlowSpacing.s4u,
                end = AgentFlowSpacing.s4u,
                top = AgentFlowSpacing.s4u,
                bottom = AgentFlowSpacing.s5u,
            )
            .testTag("nara-usage-provider-card-${group.providerId}"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            NaraUsageProviderBadge(providerId = group.providerId, displayName = group.displayName)
            Text(
                text = group.displayName,
                style = MaterialTheme.typography.bodyMedium.copy(
                    fontSize = AgentFlowTypeScale.uiSize,
                    fontWeight = FontWeight.SemiBold,
                ),
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }

        if (group.accounts.isEmpty()) {
            Text(
                text = group.unavailableReason ?: "관측된 한도 정보가 없어요.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        } else {
            val primaryUsableIndex = group.accounts
                .indexOfFirst { !it.billingInactive && !it.isAuthBlocked() }
                .takeIf { it >= 0 }
                ?: group.accounts.indexOfFirst { !it.billingInactive }
            group.accounts.forEachIndexed { index, account ->
                val accountKey = "${group.providerId}:${account.accountId}:$index"
                val metaParts = buildList {
                    if (showHostInAccountMeta && account.hostLabel.isNotBlank()) add(account.hostLabel)
                    if (account.measuredAtLabel.isNotBlank() && !account.billingInactive) add(account.measuredAtLabel)
                }
                if (account.billingInactive) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = NaraTouchMetrics.minTouchTarget),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = account.accountLabel,
                                style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                                color = tokens.fg,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (metaParts.isNotEmpty()) {
                                Text(
                                    text = metaParts.joinToString(" · "),
                                    style = MaterialTheme.typography.labelMedium,
                                    color = tokens.fg3,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(AgentFlowRadius.sm))
                                .background(tokens.hov)
                                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s0_5u),
                        ) {
                            Text(
                                text = "결제 중단",
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.fg2,
                            )
                        }
                    }
                } else if (index == primaryUsableIndex) {
                    val primaryMeta = listOfNotNull(
                        account.accountLabel.takeIf { it.isNotBlank() },
                        metaParts.joinToString(" · ").takeIf { it.isNotBlank() },
                    ).joinToString(" · ")
                    if (primaryMeta.isNotBlank()) {
                        Text(
                            text = primaryMeta,
                            style = MaterialTheme.typography.labelMedium.copy(
                                fontSize = AgentFlowTypeScale.xs2Size,
                                fontWeight = FontWeight.Normal,
                            ),
                            color = tokens.fg3,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    val authNotice = account.unavailableReason?.takeIf { it.isNotBlank() }
                        ?: if (account.isAuthBlocked()) "로그인이 필요해요." else null
                    if (account.windows.isEmpty()) {
                        Text(
                            text = authNotice ?: "아직 잰 한도가 없어요.",
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg3,
                        )
                    } else {
                        if (authNotice != null) {
                            Text(
                                text = authNotice,
                                style = MaterialTheme.typography.bodySmall,
                                color = tokens.fg3,
                            )
                        }
                        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s4u)) {
                            account.windows.forEach { window ->
                                NaraUsageLimitRow(
                                    window = window,
                                    nowEpochMs = nowEpochMs,
                                    warnRemainingPercent = warnRemainingPercent,
                                )
                            }
                        }
                    }
                } else {
                    val expanded = accountKey in expandedAccountKeys
                    NaraUsageAccountAccordionRow(
                        account = account,
                        expanded = expanded,
                        warnRemainingPercent = warnRemainingPercent,
                        showHostInMeta = showHostInAccountMeta,
                        onToggle = { onToggleAccount(accountKey) },
                        modifier = Modifier.testTag("nara-usage-accordion-$accountKey"),
                    )
                    if (expanded) {
                        val authNotice = account.unavailableReason?.takeIf { it.isNotBlank() }
                            ?: if (account.isAuthBlocked()) "로그인이 필요해요." else null
                        Column(
                            modifier = Modifier.padding(top = AgentFlowSpacing.s1u),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s4u),
                        ) {
                            if (account.windows.isEmpty()) {
                                Text(
                                    text = authNotice ?: "아직 잰 한도가 없어요.",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = tokens.fg3,
                                )
                            } else {
                                if (authNotice != null) {
                                    Text(
                                        text = authNotice,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = tokens.fg3,
                                    )
                                }
                                account.windows.forEach { window ->
                                    NaraUsageLimitRow(
                                        window = window,
                                        nowEpochMs = nowEpochMs,
                                        warnRemainingPercent = warnRemainingPercent,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun NaraUsageAccountAccordionRow(
    account: NaraUsageAccountGroup,
    expanded: Boolean,
    warnRemainingPercent: Int,
    onToggle: () -> Unit,
    modifier: Modifier = Modifier,
    showHostInMeta: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val rotation by animateFloatAsState(targetValue = if (expanded) 180f else 0f, label = "accordionChevron")
    val worst = account.worstWindow()
    val worstRemaining = worst?.remainingPercent?.coerceIn(0, 100)
    val worstReached = worst != null && (worstRemaining == 0 || (worstRemaining == null && worst.isReached))
    val showLow = !expanded && isLowRemaining(worstRemaining, warnRemainingPercent)
    val subtitle = buildList {
        if (showHostInMeta && account.hostLabel.isNotBlank()) add(account.hostLabel)
        if (expanded && account.measuredAtLabel.isNotBlank()) add(account.measuredAtLabel)
    }.joinToString(" · ")
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.minTouchTarget)
            .clip(RoundedCornerShape(AgentFlowRadius.md))
            .clickable(role = Role.Button, onClick = onToggle),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val labelBlock: @Composable () -> Unit = {
            Column {
                Text(
                    text = account.accountLabel,
                    style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                    color = tokens.fg,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                if (subtitle.isNotBlank()) {
                    Text(
                        text = subtitle,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        if (expanded) {
            Box(modifier = Modifier.weight(1f)) { labelBlock() }
        } else {
            val statusText = when {
                worstRemaining != null -> "$worstRemaining% 남음"
                worstReached -> "한도 도달"
                else -> "아직 몰라요"
            }
            PairWrapRow(
                modifier = Modifier.weight(1f),
                leading = labelBlock,
                trailing = {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (showLow) {
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Icon(
                                    imageVector = DsIcons.Warning,
                                    contentDescription = null,
                                    tint = tokens.fg2,
                                    modifier = Modifier.size(16.dp),
                                )
                                Text(
                                    text = "곧 차요",
                                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Medium),
                                    color = tokens.fg2,
                                    maxLines = 1,
                                )
                            }
                        }
                        Text(
                            text = statusText,
                            style = MaterialTheme.typography.labelMedium,
                            color = if (worstRemaining == 0) tokens.failed else tokens.fg3,
                            maxLines = 1,
                        )
                    }
                },
            )
        }
        Icon(
            imageVector = DsIcons.ChevronDown,
            contentDescription = if (expanded) "접기" else "펼치기",
            tint = tokens.fg4,
            modifier = Modifier
                .size(16.dp)
                .rotate(rotation),
        )
    }
}

@Composable
private fun PairWrapRow(
    leading: @Composable () -> Unit,
    trailing: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    horizontalGap: Dp = AgentFlowSpacing.s2u,
    verticalGap: Dp = AgentFlowSpacing.s0_5u,
) {
    Layout(
        content = {
            leading()
            trailing()
        },
        modifier = modifier.fillMaxWidth(),
    ) { measurables, constraints ->
        val loose = constraints.copy(minWidth = 0, minHeight = 0)
        val first = measurables[0].measure(loose)
        val second = measurables[1].measure(loose)
        val hGap = horizontalGap.roundToPx()
        val vGap = verticalGap.roundToPx()
        val maxW = if (constraints.hasBoundedWidth) constraints.maxWidth else first.width + hGap + second.width
        val fitsOneRow = first.width + hGap + second.width <= maxW
        if (fitsOneRow) {
            val h = max(first.height, second.height)
            layout(maxW, h) {
                first.placeRelative(0, (h - first.height) / 2)
                second.placeRelative(maxW - second.width, (h - second.height) / 2)
            }
        } else {
            val h = first.height + vGap + second.height
            layout(maxW, h) {
                first.placeRelative(0, 0)
                second.placeRelative(0, first.height + vGap)
            }
        }
    }
}

@Composable
fun NaraUsageLimitRow(
    window: NaraUsageLimitWindow,
    nowEpochMs: Long,
    warnRemainingPercent: Int,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val remaining = window.remainingPercent?.coerceIn(0, 100)
    val reached = remaining == 0 || (remaining == null && window.isReached)
    val showLow = isLowRemaining(remaining, warnRemainingPercent)
    val timeRemaining = computeTimeRemainingPercent(nowEpochMs, window.resetsAtEpochMs, window.windowMinutes)
    val pace = computePaceStatus(remaining, timeRemaining)
    val resetCountdown = formatResetCountdownKo(nowEpochMs, window.resetsAtEpochMs)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("nara-usage-limit-row-${window.id}"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        PairWrapRow(
            leading = {
                Text(
                    text = window.label,
                    style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                    color = tokens.fg,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            trailing = {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (showLow) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = DsIcons.Warning,
                                contentDescription = null,
                                tint = tokens.fg2,
                                modifier = Modifier.size(16.dp),
                            )
                            Text(
                                text = "곧 차요",
                                style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Medium),
                                color = tokens.fg2,
                                maxLines = 1,
                            )
                        }
                    }
                    Text(
                        text = when {
                            remaining != null -> "$remaining% 남음"
                            reached -> "한도 도달"
                            else -> "아직 몰라요"
                        },
                        style = MaterialTheme.typography.bodyMedium.copy(
                            fontSize = AgentFlowTypeScale.uiSize,
                            fontWeight = FontWeight.Medium,
                        ),
                        color = if (reached) tokens.failed else tokens.fg,
                        maxLines = 1,
                    )
                }
            },
        )

        if (remaining != null) {
            val a11y = buildString {
                append("${window.label} 한도는 ${remaining}% 남음")
                if (timeRemaining != null) append(", 시간은 ${timeRemaining.roundToInt()}% 남음")
            }
            NaraUsageHatchedLimitBar(
                remainingPercent = remaining,
                timeRemainingPercent = timeRemaining,
                isReached = reached,
                modifier = Modifier.semantics { contentDescription = a11y },
            )
        }

        if (resetCountdown != null && pace != null) {
            PairWrapRow(
                leading = {
                    Text(
                        text = resetCountdown,
                        style = MaterialTheme.typography.labelMedium.copy(
                            fontSize = AgentFlowTypeScale.xs2Size,
                            fontWeight = FontWeight.Normal,
                        ),
                        color = tokens.fg3,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                trailing = {
                    Text(
                        text = pace.label,
                        style = MaterialTheme.typography.labelMedium.copy(
                            fontSize = AgentFlowTypeScale.xs2Size,
                            fontWeight = FontWeight.Normal,
                        ),
                        color = tokens.fg3,
                        maxLines = 1,
                    )
                },
            )
        } else if (resetCountdown != null || pace != null) {
            Text(
                text = resetCountdown ?: pace!!.label,
                style = MaterialTheme.typography.labelMedium.copy(
                    fontSize = AgentFlowTypeScale.xs2Size,
                    fontWeight = FontWeight.Normal,
                ),
                color = tokens.fg3,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
fun NaraUsageHatchedLimitBar(
    remainingPercent: Int,
    timeRemainingPercent: Float?,
    isReached: Boolean,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val clampedRemaining = remainingPercent.coerceIn(0, 100)
    val criticalEmpty = isReached || clampedRemaining == 0
    val tickFraction = timeRemainingPercent?.coerceIn(0f, 100f)?.div(100f)
    val baseTrackColor = if (criticalEmpty) tokens.failed.copy(alpha = 0.22f) else tokens.s2
    val hatchColor = tokens.edge
    val fillColor = if (criticalEmpty) tokens.failed else tokens.fg2
    val tickColor = tokens.fg
    val haloColor = tokens.lift

    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(16.dp)
            .testTag(if (criticalEmpty) "nara-usage-bar-critical" else "nara-usage-bar"),
        contentAlignment = Alignment.CenterStart,
    ) {
        Canvas(
            modifier = Modifier
                .fillMaxWidth()
                .height(16.dp),
        ) {
            val barHeight = 8.dp.toPx()
            val barTop = (size.height - barHeight) / 2f
            val corner = 4.dp.toPx()
            val barPath = Path().apply {
                addRoundRect(
                    RoundRect(
                        left = 0f,
                        top = barTop,
                        right = size.width,
                        bottom = barTop + barHeight,
                        cornerRadius = CornerRadius(corner, corner),
                    ),
                )
            }
            clipPath(barPath) {
                drawRect(
                    color = baseTrackColor,
                    topLeft = Offset(0f, barTop),
                    size = Size(size.width, barHeight),
                )
                if (!criticalEmpty) {
                    val step = 5.dp.toPx()
                    val stroke = 1.5.dp.toPx()
                    var x = -barHeight
                    while (x < size.width + barHeight) {
                        drawLine(
                            color = hatchColor,
                            start = Offset(x, barTop + barHeight),
                            end = Offset(x + barHeight, barTop),
                            strokeWidth = stroke,
                        )
                        x += step
                    }
                    val fillWidth = size.width * (clampedRemaining / 100f)
                    if (fillWidth > 0f) {
                        drawRoundRect(
                            color = fillColor,
                            topLeft = Offset(0f, barTop),
                            size = Size(fillWidth, barHeight),
                            cornerRadius = CornerRadius(corner, corner),
                        )
                    }
                }
            }
            if (tickFraction != null) {
                val tickWidth = 2.dp.toPx()
                val haloWidth = 2.dp.toPx()
                val centerX = (size.width * tickFraction).coerceIn(tickWidth / 2f, size.width - tickWidth / 2f)
                drawRoundRect(
                    color = haloColor,
                    topLeft = Offset(centerX - tickWidth / 2f - haloWidth, 0f),
                    size = Size(tickWidth + haloWidth * 2f, size.height),
                    cornerRadius = CornerRadius(2.dp.toPx(), 2.dp.toPx()),
                )
                drawRoundRect(
                    color = tickColor,
                    topLeft = Offset(centerX - tickWidth / 2f, 0f),
                    size = Size(tickWidth, size.height),
                    cornerRadius = CornerRadius(1.dp.toPx(), 1.dp.toPx()),
                )
            }
        }
    }
}

@Composable
fun NaraUsageStaleBanner(
    message: String,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(AgentFlowRadius.lg))
            .background(tokens.ambs)
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u)
            .testTag("nara-usage-stale-banner"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.Top,
    ) {
        Icon(
            imageVector = DsIcons.Warning,
            contentDescription = null,
            tint = tokens.amb,
            modifier = Modifier
                .padding(top = AgentFlowSpacing.s0_5u)
                .size(16.dp),
        )
        Text(
            text = message,
            style = MaterialTheme.typography.labelMedium,
            color = tokens.amb,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
fun NaraUsageDailyBarChart(
    points: List<NaraUsageDailyBarPoint>,
    firstLabel: String,
    lastLabel: String,
    caption: String? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val maxVal = points.maxOfOrNull { it.value }?.takeIf { it > 0.0 } ?: 1.0
    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("nara-usage-daily-chart"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(72.dp),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            verticalAlignment = Alignment.Bottom,
        ) {
            points.forEach { point ->
                val fraction = if (point.value <= 0.0) 0.03f else (point.value / maxVal).toFloat().coerceIn(0.03f, 1f)
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxHeight(fraction)
                        .clip(RoundedCornerShape(topStart = AgentFlowRadius.xs, topEnd = AgentFlowRadius.xs))
                        .background(tokens.fg4),
                )
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(firstLabel, style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
            Text(lastLabel, style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
        }
        if (!caption.isNullOrBlank()) {
            Text(caption, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        }
    }
}

@Composable
fun NaraUsageBreakdownCard(
    providerId: String,
    displayName: String,
    headlineValue: String?,
    shareRatio: Float?,
    rows: List<NaraUsageBreakdownRow>,
    modifier: Modifier = Modifier,
    showBadge: Boolean = true,
    testTag: String = "nara-usage-breakdown-$providerId",
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(AgentFlowRadius.lg))
            .background(tokens.lift)
            .padding(AgentFlowSpacing.s4u)
            .testTag(testTag),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (showBadge) {
                NaraUsageProviderBadge(providerId = providerId, displayName = displayName)
            }
            Text(
                text = displayName,
                style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                color = tokens.fg2,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (!headlineValue.isNullOrBlank()) {
            Text(
                text = headlineValue,
                style = MaterialTheme.typography.headlineSmall.copy(fontWeight = FontWeight.SemiBold),
                color = tokens.fg,
            )
        }
        if (shareRatio != null) {
            val clamped = shareRatio.coerceIn(0f, 1f)
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(6.dp)
                    .clip(RoundedCornerShape(AgentFlowRadius.pill))
                    .background(tokens.s3),
            ) {
                if (clamped > 0f) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth(clamped)
                            .fillMaxHeight()
                            .clip(RoundedCornerShape(AgentFlowRadius.pill))
                            .background(tokens.fg2),
                    )
                }
            }
        }
        if (rows.isNotEmpty()) {
            Column(
                modifier = Modifier.padding(top = AgentFlowSpacing.s1u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                rows.forEach { row ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = row.label,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                            modifier = Modifier.weight(1f),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Spacer(modifier = Modifier.width(AgentFlowSpacing.s3u))
                        Text(
                            text = row.valueText,
                            style = MaterialTheme.typography.labelMedium,
                            color = if (row.isMuted) tokens.fg3 else tokens.fg,
                            maxLines = 1,
                        )
                    }
                }
            }
        }
    }
}
