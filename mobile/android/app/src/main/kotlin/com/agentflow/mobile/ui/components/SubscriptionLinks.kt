package com.agentflow.mobile.ui.components

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.SubscriptionLimit
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.UiFormat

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
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        if (state is Loadable.Failed) {
            TextButton(onClick = onRetry, modifier = Modifier.weight(1f)) {
                Text("조회 실패 · 재시도", color = colors.fg)
            }
        } else if (rows.isEmpty()) {
            val label = when (state) {
                Loadable.Idle -> "연결 필요"
                Loadable.Loading -> "한도 확인 중"
                is Loadable.Loaded -> if (state.value == null) "구독 요약 미지원" else "구독 계정 없음"
                else -> "미확인"
            }
            Text(label, Modifier.weight(1f), color = colors.fg2, style = MaterialTheme.typography.bodySmall)
        } else {
            val counts = remember(rows) { rows.groupingBy { it.provider }.eachCount() }
            LazyRow(
                Modifier.weight(1f),
                contentPadding = PaddingValues(end = AgentFlowSpacing.s2u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                items(rows) { row ->
                    val multiple = counts.getValue(row.provider) > 1
                    val label = row.label?.takeIf { multiple || row.source == "host" }
                    Column(
                        Modifier.heightIn(min = AgentFlowComponentSize.controlMd)
                            .wrapContentWidth()
                            .widthIn(min = AgentFlowComponentSize.composerButton)
                            .clickable(role = Role.Button, onClickLabel = "구독 사용량 보기") { selected = row.identity }
                            .padding(end = AgentFlowSpacing.s1u),
                        verticalArrangement = Arrangement.Center,
                    ) {
                        Text(
                            listOfNotNull(row.displayName, label).joinToString(" · "),
                            maxLines = 1,
                            softWrap = false,
                            overflow = TextOverflow.Clip,
                            color = colors.fg2,
                            style = MaterialTheme.typography.labelMedium,
                        )
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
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
                                row.remainingLabel(),
                                maxLines = 1,
                                softWrap = false,
                                color = row.remainingColor(),
                                style = MaterialTheme.typography.labelMedium,
                            )
                        }
                    }
                }
            }
        }
        TextButton(
            onClick = onReport,
            modifier = Modifier.wrapContentWidth(unbounded = false),
        ) {
            Text("내 사용량", color = colors.fg2, maxLines = 1, softWrap = false)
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
