package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.HeaderActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.nara.NaraRadioCircle
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale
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
import com.agentflow.mobile.ui.components.BotAvatar
import com.agentflow.mobile.ui.components.HostConnectionLine
import com.agentflow.mobile.ui.components.ProgressRing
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
    onOpenDrawer: () -> Unit = {},
    onOpenFilter: (() -> Unit)? = null,
    hasActiveFilter: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .padding(horizontal = AgentFlowSpacing.s2u)
            .testTag("board-header"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        FloatingDrawerButton(
            onClick = onOpenDrawer,
            modifier = Modifier.testTag("board-drawer-button"),
        )
        Text(
            text = title,
            modifier = Modifier
                .weight(1f)
                .padding(horizontal = AgentFlowSpacing.s1u)
                .semantics { heading() },
            style = MaterialTheme.typography.titleMedium.copy(
                fontSize = AgentFlowTypeScale.titleSize,
                fontWeight = FontWeight.SemiBold,
            ),
            color = tokens.fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (estopActive) {
            HeaderActionButton(
                icon = DsIcons.Stop,
                label = "정지 중",
                contentDescription = "전체 봇 멈춤 열기",
                onClick = onOpenHalt,
            )
        }
        if (onOpenFilter != null) {
            Box(
                modifier = Modifier
                    .size(NaraTouchMetrics.touchTarget)
                    .clip(CircleShape)
                    .clickable(role = Role.Button, onClickLabel = "필터", onClick = onOpenFilter)
                    .testTag("board-filter-button"),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = DsIcons.Filter,
                    contentDescription = "필터",
                    tint = if (hasActiveFilter) tokens.fg else tokens.fg2,
                    modifier = Modifier.size(20.dp),
                )
                if (hasActiveFilter) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .padding(top = AgentFlowSpacing.s2_5u, end = AgentFlowSpacing.s2_5u)
                            .size(6.dp)
                            .clip(CircleShape)
                            .background(tokens.accent)
                            .testTag("board-filter-dot"),
                    )
                }
            }
        }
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
    hostStatus: com.agentflow.mobile.core.model.HostStatus? = null,
    activeScope: String = "mobile:readonly",
    isResumingHost: Boolean = false,
    pendingQaCount: Int = 0,
    pendingToolApprovalCount: Int = 0,
    toolApprovalsSlot: (@Composable () -> Unit)? = null,
    onResumeHost: () -> Unit = {},
    onOpenHostDetail: () -> Unit = {},
    onOpenQaList: () -> Unit = {},
    onOpenDrawer: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val snapshot = state.snapshot
    val approvalReadState = state.approvalReadState()
    val countsAvailable = approvalReadState is ApprovalScreenReadState.Authoritative
    val feed = snapshot?.approvalFeedState
    val shownCards = remember(snapshot?.boardCards, feed, countsAvailable) {
        snapshot?.let { visibleBoardCards(it.boardCards, it.confirmedApprovalIds(countsAvailable)) }
    }
    val botsById = remember(snapshot?.bots) { snapshot?.bots.orEmpty().associateBy { it.botId } }
    val hidesStaleApprovals = !countsAvailable && snapshot?.boardCards?.any { it.approvalId != null } == true
    val view = shownCards?.let { BoardProjection.project(it, state.filter) }
    var filterSheetOpen by remember { mutableStateOf(false) }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg),
    ) {
        BoardHeader(
            unreadCount = unreadCount,
            estopActive = estopActive,
            onOpenSettings = onOpenSettings,
            onOpenNotifications = onOpenNotifications,
            onOpenHalt = onOpenHalt,
            title = "확인",
            onOpenDrawer = onOpenDrawer,
            onOpenFilter = { filterSheetOpen = true },
            hasActiveFilter = state.filter != BoardFilter.ALL,
        )
        ScreenList(modifier = Modifier.weight(1f), spacing = Dp.Hairline) {
        item {
            HostModeBanner(
                status = hostStatus,
                scope = activeScope,
                isResuming = isResumingHost,
                onResume = onResumeHost,
                onOpenDetail = onOpenHostDetail,
            )
        }
        val showStaleConnectionLine = snapshot != null && state.isHostOffline
        if (showStaleConnectionLine) {
            item(key = "board-connection-loss") {
                val notice = remember(state.activeHost?.displayName, state.isReconnecting, snapshot.generatedAt, nowMs) {
                    HomeBriefingHelpers.resolveConnectionNotice(
                        hostName = state.activeHost?.displayName.orEmpty(),
                        isReconnecting = state.isReconnecting,
                        lastSnapshotAt = snapshot.generatedAt,
                        nowMs = nowMs,
                    )
                }
                HostConnectionLine(notice = notice, onReconnect = onRetry)
            }
        }
        if (state.activeHost != null && !state.authExpired && toolApprovalsSlot != null) {
            item(key = "board-global-tool-approvals") {
                toolApprovalsSlot()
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
        if (view == null || (!showStaleConnectionLine && approvalReadState == ApprovalScreenReadState.Loading)) {
            item {
                DsCard(contentPadding = 18) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                    ) {
                        ProgressRing(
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

        if (state.errorMessage != null && !showStaleConnectionLine) {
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

        (feed as? ApprovalFeedState.Error)?.takeIf {
            !showStaleConnectionLine && state.errorMessage == null && approvalReadState != ApprovalScreenReadState.Loading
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

        if (countsAvailable && view.attention.isEmpty() && view.notFailures.isEmpty()) {
            item {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s4u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    Text(
                        text = if (state.filter == BoardFilter.ALL) "확인할 항목이 없습니다" else "필터에 맞는 항목이 없습니다",
                        style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                        color = tokens.fg,
                    )
                    Text(
                        text = if (state.filter == BoardFilter.ALL) {
                            "확인이 필요한 요청이나 작업이 생기면 여기에 올라옵니다."
                        } else {
                            "다른 필터를 선택하거나 모두 보기로 돌아가세요."
                        },
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            }
        }
        if (view.attention.isNotEmpty()) {
            item(key = "board-section-attention") {
                SectionLabel(
                    "지금 정할 것 ${view.attention.size}",
                    Modifier.padding(top = AgentFlowSpacing.s2u, bottom = AgentFlowSpacing.s1u),
                )
            }
        }
        items(view.attention.size, key = { view.attention[it].id }) { index ->
            BoardCardRow(view.attention[index], botsById, nowMs, onClick = { onOpenCard(view.attention[index]) })
        }
        if (view.notFailures.isNotEmpty()) {
            item(key = "board-section-backoff") {
                SectionLabel(
                    "살펴볼 것 ${view.notFailures.size}",
                    Modifier.padding(top = AgentFlowSpacing.s4u, bottom = AgentFlowSpacing.s1u),
                )
            }
            items(view.notFailures.size, key = { "bo-" + view.notFailures[it].id }) { index ->
                BoardCardRow(view.notFailures[index], botsById, nowMs, onClick = { onOpenCard(view.notFailures[index]) })
            }
        }
    }
    if (filterSheetOpen) {
        NaraSheet(
            title = "필터",
            sheetId = "board-filter-sheet",
            onDismiss = { filterSheetOpen = false },
        ) {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                BoardFilter.entries.forEach { option ->
                    val isSelected = option == state.filter
                    val shape = RoundedCornerShape(AgentFlowRadius.md)
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = NaraTouchMetrics.touchTarget)
                            .testTag("board-filter-option-${option.name.lowercase()}")
                            .clip(shape)
                            .clickable(role = Role.RadioButton) {
                                onSelectFilter(option)
                                filterSheetOpen = false
                            }
                            .semantics { selected = isSelected }
                            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                    ) {
                        NaraRadioCircle(selected = isSelected)
                        Text(
                            text = option.labelKo,
                            style = MaterialTheme.typography.bodyMedium.copy(
                                fontSize = AgentFlowTypeScale.uiSize,
                                fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Normal,
                            ),
                            color = tokens.fg,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
    }
    }
}

@Composable
private fun BoardCardRow(
    card: BoardCard,
    botsById: Map<String, com.agentflow.mobile.core.model.BotSummary>,
    nowMs: Long,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val clickable = card.approvalId != null || card.runId != null || card.sessionId != null || card.id.startsWith("inbox:")
    val trailing = card.retryAtEpochMs?.let { UiFormat.clock(it) }
    Column(modifier = Modifier.fillMaxWidth()) {
        NaraRow(
            title = card.title,
            subtitle = card.meta.takeIf { it.isNotBlank() },
            trailing = trailing,
            trailingIsWaitingCount = card.waitingKind == WaitingKind.HUMAN,
            leading = {
                BotAvatar(
                    seed = botsById[card.avatarSeed]?.identitySeed ?: card.avatarSeed,
                    state = DeskMappers.mapCharacterState(card.cardState, estopped = false),
                    size = 20.dp,
                )
            },
            onClick = if (clickable) onClick else null,
        )
        card.securityWarning?.takeIf { it.isNotBlank() }?.let { warning ->
            ToolApprovalSecurityWarningBanner(
                warning = warning,
                modifier = Modifier.padding(
                    start = AgentFlowSpacing.s8u,
                    end = AgentFlowSpacing.s2u,
                    bottom = AgentFlowSpacing.s2u,
                ),
            )
        }
        card.parallelReview?.let { review ->
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable(enabled = clickable, onClick = onClick)
                    .padding(start = AgentFlowSpacing.s8u, end = AgentFlowSpacing.s2u, bottom = AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                Text(
                    text = review.quorumSummaryLabel(),
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg2,
                )
                review.slots.forEach { slot ->
                    Text(
                        text = slot.displayChipLabel(review.headSha),
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                }
            }
        }
    }
}
