package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.HeaderActionButton
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.WaitingKindChip
import com.agentflow.mobile.core.designsystem.components.waitingKindIcon
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.formatUserFacingNetworkError
import com.agentflow.mobile.domain.mvi.formatUserFacingUnreachableBody
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.AgentFlowTopBar
import com.agentflow.mobile.ui.components.OpenBotsButton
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
    title: String = "확인",
) {
    val tokens = AgentFlowTokens.colors
    AgentFlowTopBar(
        title = title,
        modifier = modifier,
        leading = { OpenBotsButton() },
        trailing = {
            Box(
                modifier = Modifier
                    .size(AgentFlowSpacing.s8u)
                    .clip(CircleShape)
                    .clickable(role = Role.Button, onClickLabel = "설정 열기", onClick = onOpenSettings),
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    modifier = Modifier
                        .size(NaraTouchMetrics.minTouchTarget)
                        .clip(CircleShape)
                        .background(tokens.s1, CircleShape)
                        .border(AgentFlowBorder.hairline, tokens.line, CircleShape),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        Icons.Outlined.Settings,
                        contentDescription = "설정",
                        tint = tokens.fg2,
                        modifier = Modifier.size(AgentFlowSpacing.s5u),
                    )
                }
            }
            HeaderActionButton(
                icon = DsIcons.Bell,
                label = if (unreadCount > 0) unreadCount.toString() else null,
                contentDescription = if (unreadCount > 0) "알림함, 안 읽음 $unreadCount" else "알림함",
                onClick = onOpenNotifications,
            )
            if (estopActive) {
                HeaderActionButton(
                    icon = DsIcons.Stop,
                    label = "정지 중",
                    contentDescription = "전체 봇 멈춤 열기",
                    onClick = onOpenHalt,
                    tint = tokens.fg,
                    container = tokens.failed,
                    border = tokens.failed.copy(alpha = 0.42f),
                )
            }
        },
    )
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
    hostStatus: com.agentflow.mobile.core.model.HostStatus? = null,
    activeScope: String = "mobile:readonly",
    isResumingHost: Boolean = false,
    pendingQaCount: Int = 0,
    pendingToolApprovalCount: Int = 0,
    toolApprovalsSlot: (@Composable () -> Unit)? = null,
    onResumeHost: () -> Unit = {},
    onOpenHostDetail: () -> Unit = {},
    onOpenQaList: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val snapshot = state.snapshot
    val approvalReadState = state.approvalReadState()
    val countsAvailable = approvalReadState is ApprovalScreenReadState.Authoritative
    val shownCards = snapshot?.boardCards?.filter { countsAvailable || it.approvalId == null }
    val hidesStaleApprovals = snapshot != null && shownCards != null && shownCards.size != snapshot.boardCards.size
    val view = shownCards?.let { BoardProjection.project(it, state.filter) }

    ScreenList(modifier = modifier) {
        item {
            val showToolApprovalCount = countsAvailable && !state.isHostOffline && !state.authExpired
            BoardHeader(
                unreadCount = unreadCount,
                estopActive = estopActive,
                onOpenSettings = onOpenSettings,
                onOpenNotifications = onOpenNotifications,
                onOpenHalt = onOpenHalt,
                title = if (countsAvailable && view != null) {
                    "확인 ${view.titleCount + if (showToolApprovalCount) pendingToolApprovalCount else 0}"
                } else {
                    "확인"
                },
            )
        }
        item {
            HostModeBanner(
                status = hostStatus,
                scope = activeScope,
                isResuming = isResumingHost,
                onResume = onResumeHost,
                onOpenDetail = onOpenHostDetail,
            )
        }
        if (state.activeHost != null) {
            item {
                QaEntryCard(
                    pendingApprovalCount = pendingQaCount,
                    onOpenQaList = onOpenQaList,
                )
            }
            if (!state.authExpired && toolApprovalsSlot != null) {
                item(key = "board-global-tool-approvals") {
                    toolApprovalsSlot()
                }
            }
        }

        if (state.activeHost == null) {
            item {
                EmptyStateCard(
                    title = "연결된 Nara가 없습니다",
                    body = "같은 Tailnet의 Nara 데스크톱과 기기를 연결하면 확인 항목이 표시됩니다.",
                    actionLabel = "기기 연결",
                    onAction = onOpenPairing,
                )
            }
            return@ScreenList
        }

        if (state.authExpired) {
            item {
                NaraReconnectionNote(
                    draftCleared = false,
                    onReconnect = onOpenPairing,
                )
            }
            return@ScreenList
        }

        if (state.errorMessage != null && snapshot == null) {
            item {
                EmptyStateCard(
                    title = "확인 목록을 불러오지 못했습니다",
                    body = formatUserFacingUnreachableBody(state.errorMessage.orEmpty()),
                    actionLabel = "다시 시도",
                    onAction = onRetry,
                    secondaryActionLabel = "기기 연결",
                    onSecondaryAction = onOpenPairing,
                )
            }
            return@ScreenList
        }
        if (view == null || approvalReadState == ApprovalScreenReadState.Loading) {
            item {
                DsCard(contentPadding = 18) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                    ) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(AgentFlowLegacySpacing.dp18),
                            strokeWidth = AgentFlowBorder.focus,
                            color = tokens.fg3,
                        )
                        Text("확인 목록을 불러오는 중입니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                    }
                }
            }
            if (view == null) return@ScreenList
        }

        if (state.errorMessage != null) {
            item {
                EmptyStateCard(
                    title = "최신 상태를 받지 못했습니다",
                    body = formatUserFacingNetworkError(state.errorMessage.orEmpty()),
                    actionLabel = "다시 시도",
                    onAction = onRetry,
                )
            }
        }

        if (hidesStaleApprovals) {
            item {
                Text(
                    "승인 요청은 최신 상태를 받은 뒤 다시 표시합니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
        }

        (snapshot.approvalFeedState as? ApprovalFeedState.Error)?.takeIf {
            state.errorMessage == null && approvalReadState != ApprovalScreenReadState.Loading
        }?.let { feedError ->
            item {
                EmptyStateCard(
                    title = feedError.kind.titleKo(),
                    body = formatApprovalReadErrorBody(
                        ApprovalScreenReadState.Error(feedError.kind, feedError.message, feedError.httpStatus),
                    ),
                    actionLabel = "다시 시도",
                    onAction = onRetry,
                )
            }
        }

        if (countsAvailable || shownCards.orEmpty().isNotEmpty()) {
            item {
                Row(
                    modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    view.chips.forEach { chip ->
                        FilterPill(
                            label = if (countsAvailable) "${chip.filter.labelKo} ${chip.count}" else chip.filter.labelKo,
                            selected = chip.filter == state.filter || (state.filter !in view.chips.map { it.filter } && chip.filter == BoardFilter.ALL),
                            onClick = { onSelectFilter(chip.filter) },
                            icon = chip.filter.kind?.let { waitingKindIcon(it) },
                        )
                    }
                }
            }
        }

        if (countsAvailable && view.attention.isEmpty() && view.notFailures.isEmpty()) {
            item {
                EmptyStateCard(
                    title = "확인할 항목이 없습니다",
                    body = "확인이 필요한 요청이나 작업이 생기면 여기에 올라옵니다.",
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
        Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u), verticalAlignment = Alignment.Top) {
            BotAvatar(
                seed = card.avatarSeed,
                state = DeskMappers.mapCharacterState(card.cardState, estopped = false),
                size = NaraTouchMetrics.minTouchTarget,
            )
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                Text(card.title, style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.Bold), color = tokens.fg)
                Text(
                    card.meta,
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg3,
                )
            }
            MonoTag(card.source)
        }
        Row(
            modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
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
        card.parallelReview?.let { review ->
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                MonoTag(review.quorumSummaryLabel())
                if (review.isSingleIndependence) MonoTag("단일 리뷰")
                review.slots.forEach { slot ->
                    MonoTag(slot.displayChipLabel(review.headSha))
                }
            }
        }
    }
}
