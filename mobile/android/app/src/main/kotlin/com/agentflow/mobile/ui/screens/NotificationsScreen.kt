package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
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
) {
    val tokens = AgentFlowTokens.colors
    val view = NotificationProjection.project(entries, filter, lastReadEpochMs)
    val siftPartition = NaraInboxSiftPolicy.partition(view.entries)
    ScreenList(modifier = modifier) {
        item {
            NaraHead(
                title = "알림함",
                onBack = onBack,
            )
            if (view.unreadCount > 0) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End,
                ) {
                    TextAction("모두 읽음", onMarkAllRead)
                }
            }
        }
        if (!connected) {
            item {
                NaraNote(
                    title = "데스크톱에 연결돼 있지 않습니다",
                    reason = "연결하면 알림이 나타납니다.",
                )
            }
            return@ScreenList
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
        if (siftPartition.protected.isNotEmpty() && siftPartition.siftable.isNotEmpty()) {
            item(key = "nara-sift-protected-note") {
                NaraInboxSiftGuardNote(partition = siftPartition)
            }
        }
        if (view.entries.isEmpty()) {
            item {
                NaraNote(
                    title = "알림이 없습니다",
                    isError = false,
                )
            }
        }
        items(view.entries.size, key = { view.entries[it].id }) { index ->
            val entry = view.entries[index]
            val unread = NotificationProjection.isUnread(entry, lastReadEpochMs)
            val route = routeFor(entry)
            val isProtected = NaraInboxSiftPolicy.isProtectedKind(entry.kindTag)
            val subtitle = buildList {
                add(entry.kindTag)
                add(entry.cardState.labelKo)
                if (isProtected) add("보호")
            }.joinToString(" · ")
            NaraRow(
                title = entry.title,
                subtitle = subtitle,
                trailing = UiFormat.relativeAgo(nowMs, entry.createdAtEpochMs),
                selected = unread,
                state = if (unread) NaraLoadState.READY else NaraLoadState.DONE,
                leading = {
                    Box(
                        modifier = Modifier
                            .size(AgentFlowSpacing.s2u)
                            .clip(CircleShape)
                            .background(if (unread) tokens.needs else tokens.s3, CircleShape),
                    )
                },
                onClick = route?.let { { onOpenRoute(it) } },
            )
            if (index < view.entries.lastIndex) {
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
            }
        }
    }
}
