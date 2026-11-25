package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BotCharacter
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.domain.mvi.HomeUiState

@Composable
fun HomeScreen(
    state: HomeUiState,
    onRefresh: () -> Unit,
    onOpenInbox: () -> Unit,
    onOpenBotLive: (String) -> Unit,
    onOpenSessionDiff: (String) -> Unit,
    onOpenConnection: () -> Unit,
    onOpenGlobalHalt: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val snapshot = state.snapshot

    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(16.dp))
                    .background(tokens.s1)
                    .border(1.dp, tokens.line, RoundedCornerShape(16.dp))
                    .clickable(onClick = onOpenConnection)
                    .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = state.activeHost?.displayName ?: "로컬 미리보기 모드",
                        style = MaterialTheme.typography.titleMedium,
                        color = tokens.fg,
                    )
                    Text(
                        text = if (state.vpnState.vpnInterfaceActive) "Tailscale VPN 활성" else state.vpnState.activeTransportLabel,
                        style = MaterialTheme.typography.labelMedium,
                        color = if (state.vpnState.vpnInterfaceActive) tokens.done else tokens.fg3,
                    )
                }
                Text(
                    text = state.activeHost?.let { "${it.baseUrl} · ${it.transportKind.labelKo}" }
                        ?: "연결 탭에서 Tailscale(*.ts.net / 100.64/10) 또는 agentflow://pair로 Desk에 연결하세요.",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
            }
        }

        if (snapshot?.estop?.active == true) {
            item {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(14.dp))
                        .background(tokens.failed.copy(alpha = 0.14f))
                        .border(1.dp, tokens.failed.copy(alpha = 0.40f), RoundedCornerShape(14.dp))
                        .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text("전역 정지 작동 중", style = MaterialTheme.typography.titleMedium, color = tokens.failed)
                    Text(
                        "모든 봇 디스패치가 정지되었습니다. 해제하려면 2단계 안전 확인을 진행하세요.",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg2,
                    )
                    DangerActionButton(label = "전역 정지 제어 열기", onClick = onOpenGlobalHalt)
                }
            }
        }

        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                MetricTile(
                    label = "당신 차례",
                    value = "${snapshot?.approvals?.size ?: 0}",
                    accent = tokens.needs,
                    onClick = onOpenInbox,
                    modifier = Modifier.weight(1f),
                )
                MetricTile(
                    label = "작동 중 봇",
                    value = "${snapshot?.bots?.count { it.cardState == CardState.WORKING } ?: 0}",
                    accent = tokens.running,
                    onClick = onRefresh,
                    modifier = Modifier.weight(1f),
                )
                MetricTile(
                    label = "병합 준비",
                    value = "${snapshot?.sessions?.count { it.cardState == CardState.READY_TO_MERGE } ?: 0}",
                    accent = tokens.done,
                    onClick = {
                        snapshot?.sessions?.firstOrNull()?.let { onOpenSessionDiff(it.sessionId) }
                    },
                    modifier = Modifier.weight(1f),
                )
            }
        }

        val homeError = state.errorMessage
        if (!homeError.isNullOrBlank()) {
            item {
                Text(
                    text = homeError,
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.refusal,
                )
            }
        }

        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("활성 봇", style = MaterialTheme.typography.headlineSmall, color = tokens.fg)
                SecondaryActionButton(
                    label = if (state.isLoading) "동기화 중…" else "새로고침",
                    enabled = !state.isLoading,
                    onClick = onRefresh,
                )
            }
        }

        items(snapshot?.bots.orEmpty(), key = { it.botId }) { bot ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .background(tokens.s1)
                    .border(1.dp, tokens.line, RoundedCornerShape(14.dp))
                    .clickable { onOpenBotLive(bot.botId) }
                    .padding(14.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                BotCharacter(
                    state = bot.characterState,
                    hueSlot = bot.hueSlot,
                    groundColor = tokens.s1,
                    size = 44.dp,
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(bot.displayName, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                        CardStateBadge(state = bot.cardState)
                    }
                    Text(
                        text = bot.activeRunSummary.ifBlank { bot.role },
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                }
            }
        }

        if (snapshot?.sessions?.isNotEmpty() == true) {
            item {
                Text("최근 런 · 검증 Diff", style = MaterialTheme.typography.headlineSmall, color = tokens.fg)
            }
            items(snapshot.sessions, key = { it.sessionId }) { session ->
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(14.dp))
                        .background(tokens.s1)
                        .border(1.dp, tokens.line, RoundedCornerShape(14.dp))
                        .clickable { onOpenSessionDiff(session.sessionId) }
                        .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = session.title,
                            style = MaterialTheme.typography.titleMedium,
                            color = tokens.fg,
                            modifier = Modifier.weight(1f),
                        )
                        CardStateBadge(state = session.cardState)
                    }
                    Text(
                        text = "sha ${session.gitSha} · 검증 항목 ${session.verifiedScope.size}건",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                }
            }
        }
    }
}

@Composable
private fun MetricTile(
    label: String,
    value: String,
    accent: androidx.compose.ui.graphics.Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(14.dp))
            .background(tokens.s1)
            .border(1.dp, tokens.line, RoundedCornerShape(14.dp))
            .clickable(onClick = onClick)
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(label, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        Text(value, style = MaterialTheme.typography.displaySmall, color = accent)
    }
}
