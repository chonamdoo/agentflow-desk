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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.AuthoritySummaryCard
import com.agentflow.mobile.core.designsystem.components.BotCharacter
import com.agentflow.mobile.core.designsystem.components.BotProseCard
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.GenUiFrame
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.domain.mvi.BotLiveUiState

@Composable
fun BotsScreen(
    bots: List<BotSummary>,
    onSelectBot: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text("봇 & AG-UI 라이브", style = MaterialTheme.typography.headlineSmall, color = tokens.fg)
                Text(
                    "봇을 선택하면 실시간 AG-UI SSE 스트림과 에이전트 UI 게이트를 확인합니다",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
            }
        }
        items(bots, key = { it.botId }) { bot ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(16.dp))
                    .background(tokens.s1)
                    .border(1.dp, tokens.line, RoundedCornerShape(16.dp))
                    .clickable { onSelectBot(bot.botId) }
                    .padding(14.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                BotCharacter(
                    state = bot.characterState,
                    hueSlot = bot.hueSlot,
                    groundColor = tokens.s1,
                    size = 48.dp,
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
                        "${bot.role} · epoch ${bot.policyEpoch}",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                    if (bot.activeRunSummary.isNotBlank()) {
                        Text(bot.activeRunSummary, style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                    }
                }
            }
        }
    }
}

@Composable
fun BotLiveRunScreen(
    state: BotLiveUiState,
    onBack: () -> Unit,
    onOpenInbox: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val bot = state.bot
    val stream = state.streamState

    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (bot != null) {
                        BotCharacter(
                            state = bot.characterState,
                            hueSlot = bot.hueSlot,
                            groundColor = tokens.bg,
                            size = 44.dp,
                        )
                    }
                    Column {
                        Text(
                            text = bot?.displayName ?: "실시간 봇 스트림",
                            style = MaterialTheme.typography.headlineSmall,
                            color = tokens.fg,
                        )
                        Text(
                            text = "AG-UI SSE · ${stream.connectionStatus.name}",
                            style = MaterialTheme.typography.labelSmall,
                            color = when (stream.connectionStatus) {
                                AgUiConnectionStatus.LIVE -> tokens.done
                                AgUiConnectionStatus.RECONNECTING -> tokens.needs
                                AgUiConnectionStatus.FAILED -> tokens.refusal
                                else -> tokens.fg3
                            },
                        )
                    }
                }
                SecondaryActionButton(label = "목록", onClick = onBack)
            }
        }

        stream.activeInterrupt?.let { interrupt ->
            item {
                AuthoritySummaryCard(
                    headerTitle = "AG-UI RUN_FINISHED (interrupt) · 승인 필요",
                    entries = listOf(
                        AuthorityEntry("interrupt_id", interrupt.id),
                        AuthorityEntry("reason", interrupt.reason),
                    ),
                    footer = {
                        PrimaryActionButton(
                            label = "당신 차례 대기함으로 이동",
                            onClick = onOpenInbox,
                        )
                    },
                )
            }
        }

        stream.lastError?.let { err ->
            item {
                BotProseCard(
                    headerLabel = "스트림 상태 알림",
                    text = err,
                )
            }
        }

        if (stream.sharedState.isNotEmpty()) {
            item {
                AuthoritySummaryCard(
                    headerTitle = "AG-UI STATE_SNAPSHOT / STATE_DELTA",
                    entries = stream.sharedState.entries.map { (k, v) ->
                        AuthorityEntry(k, v.toString())
                    },
                )
            }
        }

        if (stream.messages.isNotEmpty()) {
            item {
                Text("스트리밍 메시지", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            }
            items(stream.messages, key = { it.messageId }) { msg ->
                BotProseCard(
                    headerLabel = "${msg.role.name} · ${msg.messageId}",
                    text = msg.content,
                )
            }
        }

        if (stream.toolCalls.isNotEmpty()) {
            item {
                Text("도구 호출", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            }
            items(stream.toolCalls, key = { it.toolCallId }) { call ->
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(tokens.s1, RoundedCornerShape(12.dp))
                        .border(1.dp, tokens.line, RoundedCornerShape(12.dp))
                        .padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        text = "${call.toolCallName} (${if (call.completed) "완료" else "실행 중"})",
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.running,
                    )
                    if (call.argsBuffer.isNotBlank()) {
                        Text(
                            text = call.argsBuffer,
                            style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.fg3,
                        )
                    }
                    call.resultContent?.let { res ->
                        Text(
                            text = res,
                            style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.fg2,
                        )
                    }
                }
            }
        }

        if (state.genUiBlocks.isNotEmpty()) {
            item {
                Text("에이전트가 그린 UI (6종 허용 / 5종 차단)", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            }
            items(state.genUiBlocks) { block ->
                GenUiFrame(result = block)
            }
        }
    }
}
