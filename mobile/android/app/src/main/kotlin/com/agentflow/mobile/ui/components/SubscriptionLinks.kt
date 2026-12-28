package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.ProviderBrandBadge
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.SubscriptionLimit
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.UiFormat

@Composable
internal fun CompactSubscriptionFooterLinks(actions: MobileMenuActions, dismiss: () -> Unit) {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val host = actions.host
    key(host, lifecycle) {
        var state by remember { mutableStateOf<Loadable<List<SubscriptionLimit>?>>(Loadable.Idle) }
        var retry by remember { mutableIntStateOf(0) }
        LaunchedEffect(retry) {
            if (host == null) return@LaunchedEffect
            lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
                try {
                    actions.readLimits(host).collect { state = it }
                } finally {
                    state = Loadable.Idle
                }
            }
        }
        CompactSubscriptionQuotaRow(state, onReport = { dismiss(); actions.onUsage() }, onRetry = { retry++ })
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun CompactSubscriptionQuotaRow(
    state: Loadable<List<SubscriptionLimit>?>,
    onReport: () -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = AgentFlowTokens.colors
    val rows = (state as? Loadable.Loaded)?.value.orEmpty()
    var selected by remember { mutableStateOf<SubscriptionKey?>(null) }
    val chipShape = RoundedCornerShape(AgentFlowRadius.pill)
    if (state is Loadable.Failed) {
        TextButton(
            onClick = onRetry,
            modifier = modifier.heightIn(min = NaraTouchMetrics.minTouchTarget).testTag("drawer-subscription-retry"),
        ) {
            Text("한도 조회 실패 · 재시도", color = colors.fg3, style = MaterialTheme.typography.labelMedium, maxLines = 1)
        }
        return
    }
    if (rows.isEmpty()) return
    Row(
        modifier = modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .padding(top = AgentFlowSpacing.s1u)
            .testTag("drawer-subscription-icons"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        rows.forEach { row ->
            val shortLabel = when (row.state) {
                "available" -> row.remainingPercent?.takeIf { it in 0..100 }?.let { "$it%" } ?: "—"
                "expired" -> "만료"
                "stale" -> "갱신"
                else -> "—"
            }
            Row(
                modifier = Modifier
                    .heightIn(min = NaraTouchMetrics.minTouchTarget)
                    .clip(chipShape)
                    .background(colors.s1, chipShape)
                    .border(AgentFlowBorder.hairline, colors.line, chipShape)
                    .clickable(role = Role.Button, onClickLabel = "${row.displayName} ${row.remainingLabel()}") {
                        selected = row.identity
                    }
                    .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s1u)
                    .testTag("drawer-quota-chip-${row.provider}-${row.accountId}"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                ProviderBrandBadge(
                    providerId = row.provider,
                    displayName = row.displayName,
                    size = AgentFlowComponentSize.iconMd,
                    showTile = false,
                )
                Text(
                    text = shortLabel,
                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Medium),
                    color = row.remainingColor(),
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
    val selection = selected ?: return
    val row = rows.firstOrNull { it.identity == selection } ?: return
    AgentFlowModalBottomSheet(onDismissRequest = { selected = null }) {
        Column(
            Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(AgentFlowSpacing.s4u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            SheetHeaderBar(row.displayName) { selected = null }
            row.label?.let { Text(it, color = colors.fg2) }
            Text(row.remainingLabel(), color = row.remainingColor())
            val now = System.currentTimeMillis()
            row.resetsAtEpochMs?.takeIf { it > now }?.let { Text(UiFormat.resetsLabel(now, it), color = colors.fg2) }
            row.observedAtEpochMs?.takeIf { it in 1..now }?.let { Text("${UiFormat.relativeAgo(now, it)} 확인", color = colors.fg2) }
            MobileActionRow(
                "전체 사용량 리포트",
                DsIcons.Gauge,
                onClick = {
                    selected = null
                    onReport()
                },
            )
        }
    }
}

@Composable
internal fun SubscriptionLinks(actions: MobileMenuActions, dismiss: () -> Unit) {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val host = actions.host
    key(host, lifecycle) {
        var state by remember { mutableStateOf<Loadable<List<SubscriptionLimit>?>>(Loadable.Idle) }
        var retry by remember { mutableIntStateOf(0) }
        LaunchedEffect(retry) {
            if (host == null) return@LaunchedEffect
            lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
                try {
                    actions.readLimits(host).collect { state = it }
                } finally {
                    state = Loadable.Idle
                }
            }
        }
        SubscriptionStrip(state, onReport = { dismiss(); actions.onUsage() }, onRetry = { retry++ })
    }
}

private data class SubscriptionKey(val provider: String, val accountId: String)

private val SubscriptionLimit.identity get() = SubscriptionKey(provider, accountId)

private val SubscriptionLimit.label: String?
    get() = accountLabel?.takeIf { it.isNotBlank() } ?: "기본 연결".takeIf { source == "host" }

internal fun SubscriptionLimit.remainingLabel(): String = when (state) {
    "expired" -> "만료"
    "unmetered" -> "미집계"
    "stale" -> "갱신 필요"
    "available" -> remainingPercent?.takeIf { it in 0..100 }?.let { "$it% 남음" } ?: "미확인"
    else -> "미확인"
}

@Composable
private fun SubscriptionLimit.remainingColor() =
    if (state == "available" && remainingPercent == 0) AgentFlowTokens.colors.failed else AgentFlowTokens.colors.fg

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SubscriptionStrip(
    state: Loadable<List<SubscriptionLimit>?>,
    onReport: () -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = AgentFlowTokens.colors
    val rows = (state as? Loadable.Loaded)?.value.orEmpty()
    var selected by remember { mutableStateOf<SubscriptionKey?>(null) }
    val cardShape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = modifier.fillMaxWidth().testTag("subscription-strip"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (state is Loadable.Failed) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(
                    onClick = onRetry,
                    modifier = Modifier.weight(1f).heightIn(min = NaraTouchMetrics.touchTarget),
                ) {
                    Text("조회 실패 · 재시도", color = colors.fg, maxLines = 1, softWrap = false)
                }
                SubscriptionUsageCard(
                    onClick = onReport,
                    modifier = Modifier.testTag("subscription-usage-button"),
                )
            }
        } else if (rows.isEmpty()) {
            val label = when (state) {
                Loadable.Idle -> "연결 필요"
                Loadable.Loading -> "한도 확인 중"
                is Loadable.Loaded -> if (state.value == null) "구독 요약 미지원" else "구독 계정 없음"
                else -> "미확인"
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    label,
                    modifier = Modifier.weight(1f),
                    color = colors.fg2,
                    style = MaterialTheme.typography.bodySmall,
                )
                SubscriptionUsageCard(
                    onClick = onReport,
                    modifier = Modifier.testTag("subscription-usage-button"),
                )
            }
        } else {
            val counts = remember(rows) { rows.groupingBy { it.provider }.eachCount() }
            val pairs = remember(rows) { rows.chunked(2) }
            val hasOddCount = rows.size % 2 == 1
            pairs.forEachIndexed { pairIndex, pair ->
                val isLastRow = pairIndex == pairs.lastIndex
                Row(
                    modifier = Modifier.fillMaxWidth().height(IntrinsicSize.Min),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    pair.forEach { row ->
                        val multiple = counts.getValue(row.provider) > 1
                        val label = row.label?.takeIf { multiple || row.source == "host" }
                        val title = listOfNotNull(row.displayName, label).joinToString(" · ")
                        Column(
                            modifier = Modifier
                                .weight(1f)
                                .fillMaxHeight()
                                .heightIn(min = NaraTouchMetrics.rowWithSubtitleMinHeight)
                                .clip(cardShape)
                                .background(colors.s1, cardShape)
                                .border(AgentFlowBorder.hairline, colors.line, cardShape)
                                .clickable(role = Role.Button, onClickLabel = "구독 사용량 보기") {
                                    selected = row.identity
                                }
                                .padding(
                                    horizontal = AgentFlowSpacing.s3u,
                                    vertical = AgentFlowSpacing.s2_5u,
                                )
                                .testTag("subscription-card-${row.provider}-${row.accountId}"),
                            verticalArrangement = Arrangement.spacedBy(
                                AgentFlowSpacing.s1u,
                                Alignment.CenterVertically,
                            ),
                        ) {
                            Text(
                                text = title,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                                color = colors.fg2,
                                style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Medium),
                            )
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                            ) {
                                val remaining = row.remainingPercent
                                if (row.state == "available" && remaining != null && remaining in 0..100) {
                                    CircularProgressIndicator(
                                        progress = { remaining / 100f },
                                        modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                                        color = colors.ring,
                                        trackColor = colors.line2,
                                        strokeWidth = AgentFlowBorder.thick,
                                    )
                                }
                                Text(
                                    text = row.remainingLabel(),
                                    maxLines = 1,
                                    softWrap = false,
                                    overflow = TextOverflow.Ellipsis,
                                    color = row.remainingColor(),
                                    style = MaterialTheme.typography.bodySmall.copy(fontWeight = FontWeight.Medium),
                                )
                            }
                        }
                    }
                    if (pair.size == 1 && isLastRow && hasOddCount) {
                        SubscriptionUsageCard(
                            onClick = onReport,
                            modifier = Modifier
                                .weight(1f)
                                .fillMaxHeight()
                                .testTag("subscription-usage-button"),
                        )
                    } else if (pair.size == 1) {
                        Spacer(modifier = Modifier.weight(1f))
                    }
                }
            }
            if (!hasOddCount) {
                SubscriptionUsageCard(
                    onClick = onReport,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("subscription-usage-button"),
                )
            }
        }
    }
    val selection = selected ?: return
    val row = rows.firstOrNull { it.identity == selection }
    if (row == null) {
        SideEffect { selected = null }
        return
    }
    AgentFlowModalBottomSheet(onDismissRequest = { selected = null }) {
        Column(
            Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(AgentFlowSpacing.s4u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            SheetHeaderBar(row.displayName) { selected = null }
            row.label?.let { Text(it, color = colors.fg2) }
            Text(row.remainingLabel(), color = row.remainingColor())
            val now = System.currentTimeMillis()
            row.resetsAtEpochMs?.takeIf { it > now }?.let { Text(UiFormat.resetsLabel(now, it), color = colors.fg2) }
            row.observedAtEpochMs?.takeIf { it in 1..now }?.let { Text("${UiFormat.relativeAgo(now, it)} 확인", color = colors.fg2) }
            MobileActionRow(
                "전체 사용량 리포트",
                DsIcons.Gauge,
                onClick = {
                    selected = null
                    onReport()
                },
            )
        }
    }
}

@Composable
private fun SubscriptionUsageCard(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = modifier
            .heightIn(min = NaraTouchMetrics.rowWithSubtitleMinHeight)
            .clip(shape)
            .background(colors.s1, shape)
            .border(AgentFlowBorder.hairline, colors.line, shape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2_5u),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(
            AgentFlowSpacing.s1_5u,
            Alignment.CenterHorizontally,
        ),
    ) {
        Icon(
            imageVector = DsIcons.Gauge,
            contentDescription = null,
            tint = colors.fg2,
            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
        )
        Text(
            text = "내 사용량",
            color = colors.fg,
            style = MaterialTheme.typography.bodySmall.copy(fontWeight = FontWeight.Medium),
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
