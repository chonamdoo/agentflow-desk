package com.agentflow.mobile.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.WorkingElapsedFormatter
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraMotionPaused
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.NotificationEntry
import kotlinx.coroutines.delay

internal object NaraInboxSiftPolicy {
    val PROTECTED_KINDS: Set<String> = setOf(
        "approval",
        "question",
        "triage",
        "spec_approval",
        "pr_review",
        "conflict",
        "setup_change",
    )

    fun isProtectedKind(rawKind: String): Boolean =
        rawKind.trim().lowercase() in PROTECTED_KINDS

    fun partition(entries: List<NotificationEntry>): NaraSiftPartition {
        val protected = mutableListOf<NotificationEntry>()
        val siftable = mutableListOf<NotificationEntry>()
        entries.forEach { entry ->
            if (isProtectedKind(entry.rawKind)) {
                protected += entry
            } else {
                siftable += entry
            }
        }
        return NaraSiftPartition(protected = protected, siftable = siftable)
    }
}

@Immutable
internal data class NaraSiftPartition(
    val protected: List<NotificationEntry>,
    val siftable: List<NotificationEntry>,
)

@Immutable
internal data class NaraQueuedMessageItem(
    val messageId: String,
    val text: String,
    val holdForTurnEnd: Boolean = false,
    val busy: Boolean = false,
    val held: Boolean = false,
)

internal object NaraHeldQueueCopy {
    const val LABEL: String = "멈춘 말"
    const val HELD_GUIDE: String = "휴대폰 권한이 바뀌어 멈춘 말이에요. 컴퓨터에서 보내거나 지워 주세요."
    const val BEHIND_GUIDE: String = "앞에 멈춘 말이 있어 지금 보낼 수 없어요. 취소는 할 수 있어요."
    const val IDLE_QUEUE_GUIDE: String = "진행 중인 답이 없어 자동으로 보내지 않아요. 하나씩 보내거나 취소할 수 있어요."
}

private fun isBehindHeld(items: List<NaraQueuedMessageItem>, index: Int): Boolean {
    val firstHeld = items.indexOfFirst { it.held }
    return firstHeld in 0 until index
}

@Immutable
internal data class NaraDeckEntry(
    val id: String,
    val title: String,
    val detail: String? = null,
    val icon: ImageVector = DsIcons.Info,
    val isCritical: Boolean = false,
    val onClick: (() -> Unit)? = null,
    val startedAtEpochMs: Long? = null,
)

private val INACCESSIBLE_ERROR_CODES = setOf(
    "session_not_found",
    "project_forbidden",
    "forbidden",
)

internal fun isInaccessibleSessionError(
    httpStatus: Int?,
    errorCode: String?,
): Boolean =
    httpStatus == 403 ||
        httpStatus == 404 ||
        errorCode?.trim()?.lowercase() in INACCESSIBLE_ERROR_CODES

internal object NaraStoppedWorkCopy {
    const val INTERRUPT_TITLE: String = "이 대화의 작업을 모두 중단할까요?"
    const val INTERRUPT_BODY: String = "하던 답과 대기 중인 요청과 하위 작업을 모두 멈춰요. 이미 바뀐 파일은 그대로 남아요."
    const val INTERRUPT_CONFIRM: String = "이 대화 작업 중단"
    const val INTERRUPTING: String = "하던 답을 멈추는 중…"
    const val STOP_REQUESTED: String = "멈추기를 요청했어요"
    const val STOP_UNKNOWN: String = "멈췄는지 아직 확인하지 못했어요"
    const val SEND_NOW_WARNING: String = "지금 보내면 하던 답을 멈춰요"
    const val INACCESSIBLE_TITLE: String = "볼 수 없거나 없어진 대화예요"
    const val INACCESSIBLE_BODY: String = "삭제됐거나 이 기기에서 볼 수 없는 대화일 수 있어요. 다시 확인하거나 목록으로 돌아가 주세요."
}

@Composable
internal fun NaraPendingQueueBubble(
    items: List<NaraQueuedMessageItem>,
    offline: Boolean,
    onSendNow: (String) -> Unit,
    onKeepAfterTurn: (String) -> Unit,
    onCancel: (String) -> Unit,
    modifier: Modifier = Modifier,
    noticeMessage: String? = null,
    controlsEnabled: Boolean = true,
    isRunning: Boolean = true,
) {
    var sheetOpen by rememberSaveable { mutableStateOf(false) }
    if (sheetOpen && items.isEmpty()) sheetOpen = false
    if (items.isEmpty() && noticeMessage.isNullOrBlank()) return
    if (sheetOpen) {
        NaraPendingQueueSheet(
            items = items,
            offline = offline,
            controlsEnabled = controlsEnabled,
            isRunning = isRunning,
            noticeMessage = noticeMessage,
            onSendNow = onSendNow,
            onCancel = onCancel,
            onDismiss = { sheetOpen = false },
        )
    }
    val tokens = AgentFlowTokens.colors
    val bubbleShape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("nara-pending-queue"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        horizontalAlignment = Alignment.End,
    ) {
        if (!noticeMessage.isNullOrBlank()) {
            Text(
                text = noticeMessage,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg2,
                modifier = Modifier.fillMaxWidth().testTag("nara-queue-notice"),
            )
        }
        if (items.isEmpty()) return@Column
        val latest = items.last()
        val earlierCount = (items.size - 1).coerceAtLeast(0)
        val buttonsEnabled = !offline && controlsEnabled && !latest.busy && !latest.held
        val behindHeld = isBehindHeld(items, items.lastIndex)
        val sendEnabled = buttonsEnabled && !behindHeld
        if (earlierCount > 0) {
            PendingQueueOpenRow(earlierCount) { sheetOpen = true }
        }
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(bubbleShape)
                .background(tokens.s1, bubbleShape)
                .border(AgentFlowBorder.hairline, tokens.line, bubbleShape)
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            Text(
                text = latest.text.ifBlank { "(첨부 또는 빈 말)" },
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = when {
                        latest.busy -> "처리 중…"
                        latest.held -> NaraHeldQueueCopy.LABEL
                        latest.holdForTurnEnd && isRunning -> "답이 끝나면 보내요"
                        else -> "대기 중"
                    },
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                    modifier = Modifier.weight(1f),
                )
                QueueInlineButton(
                    label = "지금 보내기",
                    enabled = sendEnabled,
                    emphasized = true,
                    onClick = { onSendNow(latest.messageId) },
                    testTag = "nara-queue-send-now",
                )
                if (isRunning) {
                    QueueInlineButton(
                        label = "끝난 뒤",
                        enabled = sendEnabled,
                        emphasized = false,
                        onClick = { onKeepAfterTurn(latest.messageId) },
                        testTag = "nara-queue-after-turn",
                    )
                }
                QueueInlineButton(
                    label = "취소",
                    enabled = buttonsEnabled,
                    emphasized = false,
                    onClick = { onCancel(latest.messageId) },
                    testTag = "nara-queue-cancel",
                )
            }
            Text(
                text = when {
                    latest.held -> NaraHeldQueueCopy.HELD_GUIDE
                    behindHeld -> NaraHeldQueueCopy.BEHIND_GUIDE
                    else -> queueGuideText(offline, controlsEnabled, isRunning)
                },
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                modifier = Modifier.testTag("nara-queue-guide"),
            )
        }
    }
}

private fun queueGuideText(
    offline: Boolean,
    controlsEnabled: Boolean,
    isRunning: Boolean,
): String = when {
    offline -> "연결이 끊겨 대기 말 작업을 잠시 잠갔어요."
    !controlsEnabled -> "지금은 대기 말을 바꾸거나 바로 보낼 수 없어요."
    !isRunning -> NaraHeldQueueCopy.IDLE_QUEUE_GUIDE
    else -> NaraStoppedWorkCopy.SEND_NOW_WARNING
}

@Composable
private fun PendingQueueOpenRow(count: Int, onOpen: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    Row(
        modifier = Modifier
            .clip(shape)
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .naraFocusBorder(focused, shape)
            .clickable(
                interactionSource = source,
                indication = null,
                role = Role.Button,
                onClick = onOpen,
            )
            .padding(horizontal = AgentFlowSpacing.s2u)
            .testTag("nara-queue-open"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        Text(
            text = "기다리는 말 $count",
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg3,
        )
        Icon(
            imageVector = DsIcons.Chevron,
            contentDescription = null,
            tint = tokens.fg4,
            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
        )
    }
}

@Composable
private fun NaraPendingQueueSheet(
    items: List<NaraQueuedMessageItem>,
    offline: Boolean,
    controlsEnabled: Boolean,
    isRunning: Boolean,
    noticeMessage: String?,
    onSendNow: (String) -> Unit,
    onCancel: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    NaraSheet(title = "기다리는 말", onDismiss = onDismiss, sheetId = "session-queue") {
        Text(
            text = queueGuideText(offline, controlsEnabled, isRunning),
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg2,
            modifier = Modifier.fillMaxWidth().testTag("nara-queue-sheet-guide"),
        )
        if (!noticeMessage.isNullOrBlank()) {
            Text(
                text = noticeMessage,
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg2,
                modifier = Modifier.fillMaxWidth().testTag("nara-queue-sheet-notice"),
            )
        }
        LazyColumn(modifier = Modifier.fillMaxWidth().weight(1f, fill = false)) {
            itemsIndexed(items, key = { _, item -> item.messageId }) { index, item ->
                if (index > 0) HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                val enabled = !offline && controlsEnabled && !item.busy && !item.held
                val behindHeld = isBehindHeld(items, index)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(vertical = AgentFlowSpacing.s2u)
                        .testTag("nara-queue-sheet-row-${item.messageId}"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    Text(
                        text = item.text.ifBlank { "(첨부 또는 빈 말)" },
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (item.held || behindHeld) {
                        Text(
                            text = if (item.held) {
                                "${NaraHeldQueueCopy.LABEL} · ${NaraHeldQueueCopy.HELD_GUIDE}"
                            } else {
                                NaraHeldQueueCopy.BEHIND_GUIDE
                            },
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.fg2,
                            modifier = Modifier.testTag("nara-queue-sheet-held-${item.messageId}"),
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.End),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (item.busy) {
                            Text(
                                text = "처리 중…",
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.fg3,
                                modifier = Modifier.weight(1f),
                            )
                        }
                        QueueInlineButton(
                            label = "지금 보내기",
                            enabled = enabled && !behindHeld,
                            emphasized = true,
                            onClick = { onSendNow(item.messageId) },
                            testTag = "nara-queue-sheet-send-now-${item.messageId}",
                        )
                        QueueInlineButton(
                            label = "취소",
                            enabled = enabled,
                            emphasized = false,
                            onClick = { onCancel(item.messageId) },
                            testTag = "nara-queue-sheet-cancel-${item.messageId}",
                        )
                    }
                }
            }
        }
    }
}

@Composable
internal fun rememberElapsedLabel(startedAtEpochMs: Long?): String? {
    if (startedAtEpochMs == null) return null
    val paused = LocalNaraMotionPaused.current
    var nowMs by remember(startedAtEpochMs) { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(startedAtEpochMs, paused) {
        if (paused) return@LaunchedEffect
        while (true) {
            nowMs = System.currentTimeMillis()
            delay(1_000L)
        }
    }
    return WorkingElapsedFormatter.format(nowMs - startedAtEpochMs)
}

@Composable
private fun QueueInlineButton(
    label: String,
    enabled: Boolean,
    emphasized: Boolean,
    onClick: () -> Unit,
    testTag: String,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val textColor = when {
        !enabled -> tokens.fg4
        emphasized -> tokens.fg
        else -> tokens.fg2
    }
    Text(
        text = label,
        style = MaterialTheme.typography.labelMedium.copy(
            fontWeight = if (emphasized) FontWeight.SemiBold else FontWeight.Medium,
        ),
        color = textColor,
        maxLines = 1,
        modifier = Modifier
            .clip(shape)
            .background(if (emphasized && enabled) tokens.s2 else tokens.bg.copy(alpha = 0f), shape)
            .heightIn(min = NaraTouchMetrics.minTouchTarget)
            .naraFocusBorder(focused, shape)
            .clickable(
                enabled = enabled,
                interactionSource = source,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            )
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2_5u)
            .testTag(testTag),
    )
}

@Composable
internal fun NaraConversationCardDeck(
    entries: List<NaraDeckEntry>,
    offline: Boolean,
    hasBlockingAsk: Boolean,
    deckKey: String,
    modifier: Modifier = Modifier,
) {
    if (offline) return
    val visibleEntries = if (hasBlockingAsk) entries.filter { it.isCritical } else entries
    if (visibleEntries.isEmpty()) return
    val tokens = AgentFlowTokens.colors
    var expanded by rememberSaveable(deckKey) { mutableStateOf(false) }
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .onPreviewKeyEvent {
                if (expanded && it.key == Key.Escape && it.type == KeyEventType.KeyUp) {
                    expanded = false
                    true
                } else {
                    false
                }
            }
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .testTag("nara-card-deck"),
    ) {
        if (visibleEntries.size == 1) {
            val single = visibleEntries.first()
            NaraDeckRow(
                entry = single,
                trailing = null,
                trailingIcon = if (single.onClick != null) DsIcons.Chevron else null,
                onClick = single.onClick,
                testTag = "nara-card-deck-single",
            )
        } else if (!expanded) {
            val first = visibleEntries.first()
            NaraDeckRow(
                entry = first,
                trailing = "외 ${visibleEntries.size - 1}",
                trailingIcon = DsIcons.ChevronDown,
                onClick = { expanded = true },
                testTag = "nara-card-deck-toggle",
            )
        } else {
            val headerSource = remember { MutableInteractionSource() }
            val headerFocused by headerSource.collectIsFocusedAsState()
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = NaraTouchMetrics.touchTarget)
                    .naraFocusBorder(headerFocused, shape)
                    .clickable(
                        interactionSource = headerSource,
                        indication = null,
                        role = Role.Button,
                    ) { expanded = false }
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u)
                    .testTag("nara-card-deck-collapse"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Text(
                    text = "지금 ${visibleEntries.size}",
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.fg,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = "접기",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
                Icon(
                    imageVector = DsIcons.ChevronDown,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            }
            AnimatedVisibility(visible = expanded) {
                Column(modifier = Modifier.fillMaxWidth()) {
                    visibleEntries.forEach { entry ->
                        NaraDeckRow(
                            entry = entry,
                            trailing = null,
                            trailingIcon = if (entry.onClick != null) DsIcons.Chevron else null,
                            onClick = entry.onClick,
                            testTag = "nara-card-deck-item-${entry.id}",
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun NaraDeckRow(
    entry: NaraDeckEntry,
    trailing: String?,
    trailingIcon: ImageVector?,
    onClick: (() -> Unit)?,
    testTag: String,
) {
    val tokens = AgentFlowTokens.colors
    val detail = listOfNotNull(
        rememberElapsedLabel(entry.startedAtEpochMs),
        entry.detail?.takeIf { it.isNotBlank() },
    ).joinToString(" · ")
    val rowShape = RoundedCornerShape(AgentFlowRadius.md)
    val clickableModifier = if (onClick != null) {
        val source = remember { MutableInteractionSource() }
        val focused by source.collectIsFocusedAsState()
        Modifier
            .naraFocusBorder(focused, rowShape)
            .clickable(
                interactionSource = source,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            )
    } else {
        Modifier
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .then(clickableModifier)
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u)
            .testTag(testTag),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        Icon(
            imageVector = entry.icon,
            contentDescription = null,
            tint = tokens.fg3,
            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
        )
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
            Text(
                text = entry.title,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (detail.isNotEmpty()) {
                Text(
                    text = detail,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (!trailing.isNullOrBlank()) {
            Text(
                text = trailing,
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg2,
                maxLines = 1,
            )
        }
        if (trailingIcon != null) {
            Icon(
                imageVector = trailingIcon,
                contentDescription = null,
                tint = tokens.fg4,
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            )
        }
    }
}

@Composable
internal fun NaraInboxSiftGuardNote(
    partition: NaraSiftPartition,
    modifier: Modifier = Modifier,
) {
    if (partition.protected.isEmpty()) return
    NaraNote(
        title = "보호 항목 ${partition.protected.size}건은 한 번에 닫지 않아요",
        reason = "승인·질문·검토·충돌·설정 변경 항목은 하나씩 확인해야 해요.",
        isError = false,
        modifier = modifier.testTag("nara-sift-protected-note"),
    )
}
