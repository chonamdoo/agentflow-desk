package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.NotificationEntryRoute
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.NotificationProjection
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.ScreenList

@Composable
fun NotificationsScreen(
    entries: List<NotificationEntry>,
    connected: Boolean,
    filter: NotificationFilter,
    lastReadEpochMs: Long,
    nowMs: Long,
    onSelectFilter: (NotificationFilter) -> Unit,
    onMarkAllRead: () -> Unit,
    routeFor: (NotificationEntry) -> NotificationEntryRoute?,
    onOpenRoute: (NotificationEntryRoute) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    writable: Boolean = false,
    busyIds: Set<String> = emptySet(),
    actionError: String? = null,
    onResolve: ((String, String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val view = NotificationProjection.project(entries, filter, lastReadEpochMs)
    ScreenList(modifier = modifier) {
        item {
            BackHeader(
                onBack = onBack,
                label = "뒤로",
                trailing = if (view.unreadCount > 0) {
                    { TextAction("모두 읽음", onMarkAllRead) }
                } else {
                    null
                },
            )
        }
        item { ScreenTitle("알림함") }
        if (!connected) {
            item { NoticeBox("데스크톱에 연결돼 있지 않습니다", "연결하면 알림이 나타납니다.") }
            return@ScreenList
        }
        if (onResolve != null && !writable) {
            item {
                NoticeBox(
                    "보기만 권한",
                    "보기만 권한에서는 알림을 숨기거나 해결할 수 없어요.",
                    tone = NoticeTone.INFO,
                    emphasized = false,
                )
            }
        }
        actionError?.let { err ->
            item {
                NoticeBox("알림 처리 실패", err, tone = NoticeTone.DANGER)
            }
        }
        item {
            Row(modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                view.chips.forEach { chip ->
                    FilterPill(
                        label = "${chip.filter.labelKo} ${chip.count}",
                        selected = chip.filter == filter || (view.chips.none { it.filter == filter } && chip.filter == NotificationFilter.ALL),
                        onClick = { onSelectFilter(chip.filter) },
                    )
                }
            }
        }
        if (view.entries.isEmpty()) {
            item { NoticeBox("알림이 없습니다", "", emphasized = false) }
        }
        items(view.entries.size, key = { view.entries[it].id }) { index ->
            val entry = view.entries[index]
            val unread = NotificationProjection.isUnread(entry, lastReadEpochMs)
            val route = routeFor(entry)
            DsCard(onClick = route?.let { { onOpenRoute(it) } }) {
                Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    Text(
                        entry.title,
                        style = MaterialTheme.typography.titleMedium,
                        color = if (unread) tokens.fg else tokens.fg2,
                        modifier = Modifier.weight(1f),
                    )
                    Text(
                        UiFormat.relativeAgo(nowMs, entry.createdAtEpochMs),
                        style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg3,
                    )
                }
                Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    CardStateBadge(entry.cardState)
                    MonoTag(entry.kindTag)
                }
                if (entry.isOpen && onResolve != null) {
                    val busy = entry.id in busyIds
                    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        TextButton(
                            onClick = { onResolve(entry.id, "dismissed") },
                            enabled = writable && connected && !busy,
                            modifier = Modifier.testTag("inbox-dismiss-${entry.id}"),
                        ) { Text("숨기기") }
                        TextButton(
                            onClick = { onResolve(entry.id, "resolved") },
                            enabled = writable && connected && !busy,
                            modifier = Modifier.testTag("inbox-resolve-${entry.id}"),
                        ) { Text(if (busy) "처리 중" else "해결") }
                    }
                }
            }
        }
    }
}
