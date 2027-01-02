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
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSift
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.NotificationEntryRoute
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.NotificationProjection
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.ScreenList

internal fun canResolveInboxEntry(entry: NotificationEntry): Boolean {
    if (!entry.isOpen) return false
    if (entry.isWorkTaskRequest) return false
    if (entry.id.trim().startsWith("af:", ignoreCase = true)) return false
    return !NaraInboxSiftPolicy.isProtectedKind(entry.rawKind)
}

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
    dismissedIds: Set<String> = emptySet(),
    dismissNotice: String? = null,
    canDismiss: Boolean = false,
    onDismissEntry: ((String) -> Unit)? = null,
    writable: Boolean = false,
    busyIds: Set<String> = emptySet(),
    actionError: String? = null,
    onResolve: ((String, String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val visibleEntries = entries.filterNot { it.id in dismissedIds }
    val view = NotificationProjection.project(visibleEntries, filter, lastReadEpochMs)
    val siftPartition = NaraInboxSiftPolicy.partition(view.entries)
    val siftEnabled = canDismiss && onDismissEntry != null && siftPartition.siftable.isNotEmpty()
    var sifting by remember { mutableStateOf(false) }
    var siftKeptIds by remember { mutableStateOf(emptySet<String>()) }
    val pendingSift = siftPartition.siftable.filter { it.id !in siftKeptIds }
    ScreenList(modifier = modifier) {
        item {
            NaraHead(
                title = "알림함",
                onBack = onBack,
            )
            if (view.unreadCount > 0 || siftEnabled) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.End),
                ) {
                    if (siftEnabled) {
                        TextAction(if (sifting) "정리 닫기" else "한 장씩 정리", onClick = { sifting = !sifting })
                    }
                    if (view.unreadCount > 0) {
                        TextAction("모두 읽음", onMarkAllRead)
                    }
                }
            }
        }
        if (!dismissNotice.isNullOrBlank()) {
            item(key = "nara-sift-notice") {
                NaraNote(title = dismissNotice, isError = false)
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
        if (onResolve != null && !writable) {
            item {
                NoticeBox(
                    "보기만 권한",
                    "보기만 권한에서는 알림을 숨기거나 해결할 수 없어요.",
                    tone = NoticeTone.INFO,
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
        if (sifting && siftEnabled && pendingSift.isNotEmpty()) {
            val head = pendingSift.first()
            item(key = "nara-sift-card") {
                NaraSift(
                    title = head.title,
                    reason = "${head.kindTag} · ${head.cardState.labelKo}",
                    remainingCount = pendingSift.size,
                    onKeep = { siftKeptIds = siftKeptIds + head.id },
                    onSkip = { onDismissEntry?.invoke(head.id) },
                )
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
            val isProtected = NaraInboxSiftPolicy.isProtectedKind(entry.rawKind)
            val compactWarning = com.agentflow.mobile.core.model.SecurityWarningText.normalizePlainText(entry.securityWarning)
            val subtitle = buildList {
                add(entry.kindTag)
                add(entry.cardState.labelKo)
                if (isProtected) add("보호")
                if (compactWarning != null) add("보안 경고")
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
            if (compactWarning != null) {
                androidx.compose.material3.Text(
                    text = compactWarning,
                    style = androidx.compose.material3.MaterialTheme.typography.labelMedium,
                    color = tokens.failed,
                    maxLines = 1,
                    overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                    modifier = Modifier.testTag("inbox-security-warning-${entry.id}"),
                )
            }
            if (canResolveInboxEntry(entry) && onResolve != null) {
                val busy = entry.id in busyIds
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.End),
                ) {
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
            if (index < view.entries.lastIndex) {
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
            }
        }
    }
}
