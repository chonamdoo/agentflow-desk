package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BrandLogo
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.HeaderActionButton
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.WaitingKindChip
import com.agentflow.mobile.core.designsystem.components.waitingKindIcon
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.BotAvatar
import com.agentflow.mobile.ui.components.ScreenList

@Composable
fun BoardHeader(
    unreadCount: Int,
    estopActive: Boolean,
    onOpenSettings: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenHalt: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier.fillMaxWidth().heightIn(min = 56.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(
            modifier = Modifier
                .size(48.dp)
                .clickable(role = Role.Button, onClickLabel = "설정 열기", onClick = onOpenSettings),
            contentAlignment = Alignment.Center,
        ) { BrandLogo(size = 36.dp) }
        Box(modifier = Modifier.weight(1f))
        HeaderActionButton(
            icon = DsIcons.Bell,
            label = unreadCount.toString(),
            contentDescription = "알림함, 안 읽음 $unreadCount",
            onClick = onOpenNotifications,
        )
        HeaderActionButton(
            icon = DsIcons.Stop,
            label = if (estopActive) "정지 중" else "정지",
            contentDescription = "전체 정지 열기",
            onClick = onOpenHalt,
            tint = tokens.failed,
            container = tokens.failed.copy(alpha = if (estopActive) 0.28f else 0.12f),
            border = tokens.failed.copy(alpha = 0.55f),
        )
    }
}

@Composable
fun BoardScreen(
    state: HomeUiState,
    unreadCount: Int,
    estopActive: Boolean,
    nowMs: Long,
    onSelectFilter: (BoardFilter) -> Unit,
    onOpenSettings: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenHalt: () -> Unit,
    onOpenCard: (BoardCard) -> Unit,
    onRetry: () -> Unit,
    onOpenPairing: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val snapshot = state.snapshot
    val view = snapshot?.let { BoardProjection.project(it.boardCards, state.filter) }

    ScreenList(modifier = modifier) {
        item {
            BoardHeader(unreadCount, estopActive, onOpenSettings, onOpenNotifications, onOpenHalt)
        }
        item { ScreenTitle(text = "사람 승인 ${view?.titleCount ?: 0}") }

        if (state.activeHost == null) {
            item {
                NoticeBox(
                    title = "Desk 호스트에 연결돼 있지 않습니다",
                    body = "데스크톱의 QR로 이 기기를 연결하면 보드가 채워집니다.",
                    tone = NoticeTone.INFO,
                )
            }
            item { PrimaryActionButton("기기 연결", onOpenPairing, Modifier.fillMaxWidth()) }
            return@ScreenList
        }

        if (state.errorMessage != null && snapshot == null) {
            item { NoticeBox("보드를 불러오지 못했습니다", state.errorMessage.orEmpty(), tone = NoticeTone.DANGER) }
            item { PrimaryActionButton("다시 시도", onRetry, Modifier.fillMaxWidth()) }
            return@ScreenList
        }
        if (view == null) {
            item { Text("불러오는 중", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3) }
            return@ScreenList
        }

        if (state.errorMessage != null) {
            item { NoticeBox("최신 스냅샷을 받지 못했습니다", state.errorMessage.orEmpty(), tone = NoticeTone.WARN, emphasized = false) }
        }

        item {
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                view.chips.forEach { chip ->
                    FilterPill(
                        label = "${chip.filter.labelKo} ${chip.count}",
                        selected = chip.filter == state.filter || (state.filter !in view.chips.map { it.filter } && chip.filter == BoardFilter.ALL),
                        onClick = { onSelectFilter(chip.filter) },
                        icon = chip.filter.kind?.let { waitingKindIcon(it) },
                    )
                }
            }
        }

        if (view.attention.isEmpty() && view.notFailures.isEmpty()) {
            item {
                NoticeBox(
                    title = "지금 사람 승인이 필요한 항목이 없습니다",
                    body = "실행 중인 run은 상태가 바뀔 때 이 보드에 올라옵니다.",
                )
            }
        }
        items(view.attention.size, key = { view.attention[it].id }) { index ->
            BoardCardRow(view.attention[index], nowMs, onClick = { onOpenCard(view.attention[index]) })
        }
        if (view.notFailures.isNotEmpty()) {
            item { SectionLabel("실패가 아닌 것") }
            items(view.notFailures.size, key = { "bo-" + view.notFailures[it].id }) { index ->
                BoardCardRow(view.notFailures[index], nowMs, onClick = { onOpenCard(view.notFailures[index]) })
            }
            item {
                Text(
                    "프로바이더 한도는 실패가 아니라 재시도 대기입니다. 빨간색 대신 재개 시각을 보여 줍니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
        }
    }
}

@Composable
private fun BoardCardRow(card: BoardCard, nowMs: Long, onClick: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    val clickable = card.approvalId != null || card.runId != null
    DsCard(onClick = if (clickable) onClick else null) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.Top) {
            BotAvatar(
                seed = card.avatarSeed,
                state = DeskMappers.mapCharacterState(card.cardState, estopped = false),
                size = 44.dp,
            )
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(card.title, style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.Bold), color = tokens.fg)
                Text(
                    card.meta,
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg3,
                )
            }
            Text(
                card.source,
                style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg2,
                modifier = Modifier
                    .background(tokens.s3, RoundedCornerShape(6.dp))
                    .padding(horizontal = 7.dp, vertical = 3.dp),
            )
        }
        Row(
            modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            CardStateBadge(card.cardState)
            if (card.waitingKind != WaitingKind.NONE) {
                WaitingKindChip(
                    kind = card.waitingKind,
                    trailing = card.retryAtEpochMs?.let { UiFormat.clock(it) },
                )
            }
            card.kindTag?.let { MonoTag(it) }
        }
    }
}
