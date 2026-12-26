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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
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
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraRun
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.NotificationEntry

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

    fun isProtectedKind(kindRaw: String): Boolean =
        kindRaw.trim().lowercase() in PROTECTED_KINDS

    fun partition(entries: List<NotificationEntry>): NaraSiftPartition {
        val protected = mutableListOf<NotificationEntry>()
        val siftable = mutableListOf<NotificationEntry>()
        entries.forEach { entry ->
            if (isProtectedKind(entry.kindTag)) {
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
)

@Immutable
internal data class NaraDeckEntry(
    val id: String,
    val title: String,
    val detail: String? = null,
    val icon: ImageVector = DsIcons.Info,
    val isCritical: Boolean = false,
    val onClick: (() -> Unit)? = null,
)

@Immutable
internal data class NaraTurnFileItem(
    val name: String,
    val sizeLabel: String,
    val path: String = name,
)

private val EXECUTABLE_FILE_SUFFIX = Regex("\\.(sh|app|command)$", RegexOption.IGNORE_CASE)

internal fun isExecutableFileName(name: String): Boolean =
    EXECUTABLE_FILE_SUFFIX.containsMatchIn(name.trim())

internal fun isInaccessibleSessionError(message: String?): Boolean {
    val text = message?.trim()?.lowercase() ?: return false
    if (text.isEmpty()) return false
    return listOf(
        "404",
        "403",
        "session_not_found",
        "project_forbidden",
        "forbidden",
        "not found",
        "찾을 수 없",
        "볼 수 없",
        "없어진 대화",
        "접근 권한",
    ).any { text.contains(it) }
}

internal object NaraStoppedWorkCopy {
    const val INTERRUPT_TITLE: String = "이 대화의 작업을 모두 중단할까요?"
    const val INTERRUPT_BODY: String = "하던 답과 대기 중인 요청과 하위 작업을 모두 멈춰요. 이미 바뀐 파일은 그대로 남아요."
    const val INTERRUPT_CONFIRM: String = "이 대화 작업 중단"
    const val INTERRUPTING: String = "하던 답을 멈추는 중…"
    const val STOP_REQUESTED: String = "멈추기를 요청했어요"
    const val STOP_UNKNOWN: String = "멈췄는지 아직 확인하지 못했어요"
    const val SEND_NOW_WARNING: String = "지금 보내면 하던 답을 멈춰요"
    const val INACCESSIBLE_TITLE: String = "볼 수 없거나 없어진 대화예요"
    const val INACCESSIBLE_BODY: String = "삭제됐거나 이 기기에서 볼 수 없는 대화일 수 있어요. 목록으로 돌아가 다시 골라 주세요."
}

@Composable
internal fun NaraPendingQueueBubble(
    items: List<NaraQueuedMessageItem>,
    offline: Boolean,
    onSendNow: (String) -> Unit,
    onKeepAfterTurn: (String) -> Unit,
    onCancel: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (items.isEmpty()) return
    val tokens = AgentFlowTokens.colors
    val latest = items.last()
    val earlierCount = (items.size - 1).coerceAtLeast(0)
    val bubbleShape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("nara-pending-queue"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        horizontalAlignment = Alignment.End,
    ) {
        if (earlierCount > 0) {
            Text(
                text = "기다리는 말 $earlierCount",
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
            )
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
                text = latest.text,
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
                    text = if (latest.holdForTurnEnd) "답이 끝나면 보내요" else "대기 중",
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                    modifier = Modifier.weight(1f),
                )
                QueueInlineButton(
                    label = "지금 보내기",
                    enabled = !offline,
                    emphasized = true,
                    onClick = { onSendNow(latest.messageId) },
                    testTag = "nara-queue-send-now",
                )
                QueueInlineButton(
                    label = "끝난 뒤",
                    enabled = !offline,
                    emphasized = false,
                    onClick = { onKeepAfterTurn(latest.messageId) },
                    testTag = "nara-queue-after-turn",
                )
                QueueInlineButton(
                    label = "취소",
                    enabled = !offline,
                    emphasized = false,
                    onClick = { onCancel(latest.messageId) },
                    testTag = "nara-queue-cancel",
                )
            }
            Text(
                text = if (offline) "연결이 끊겨 대기 말 작업을 잠시 잠갔어요." else NaraStoppedWorkCopy.SEND_NOW_WARNING,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
            )
        }
    }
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
            if (!entry.detail.isNullOrBlank()) {
                Text(
                    text = entry.detail,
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
internal fun NaraTurnSummaryRow(
    toolCount: Int,
    timeLabel: String,
    stepCount: Int? = null,
    detail: String? = null,
    state: NaraLoadState = NaraLoadState.DONE,
    modifier: Modifier = Modifier,
) {
    val summary = if (toolCount > 0) "완료 · 도구 ${toolCount}회" else "완료"
    val meta = if (stepCount != null && stepCount > 0) "$timeLabel · ${stepCount}단계" else timeLabel
    NaraRun(
        summary = summary,
        timeLabel = meta,
        state = state,
        detail = detail,
        modifier = modifier,
    )
}

@Composable
internal fun NaraTurnFileBundle(
    files: List<NaraTurnFileItem>,
    onViewContent: (NaraTurnFileItem) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (files.isEmpty()) return
    val tokens = AgentFlowTokens.colors
    val sheetController = LocalNaraSheetController.current
    var pendingExecutable by remember { mutableStateOf<NaraTurnFileItem?>(null) }
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(vertical = AgentFlowSpacing.s1_5u)
            .testTag("nara-turn-file-bundle"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            Icon(
                imageVector = DsIcons.TabProjects,
                contentDescription = null,
                tint = tokens.fg3,
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            )
            Text(
                text = "파일 ${files.size}개 만듦",
                style = MaterialTheme.typography.labelLarge,
                color = tokens.fg,
            )
        }
        files.forEach { file ->
            val executable = isExecutableFileName(file.name)
            NaraRow(
                title = file.name,
                subtitle = file.sizeLabel,
                trailing = if (executable) "실행 금지" else "보기",
                leading = {
                    Icon(
                        imageVector = if (executable) DsIcons.Shield else DsIcons.TabEvidence,
                        contentDescription = null,
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                    )
                },
                onClick = {
                    if (executable) {
                        val spec = NaraAlertSpec(
                            title = "이 파일은 여기서 실행하지 않아요",
                            body = "${file.name} 파일은 컴퓨터에서 명령을 실행할 수 있어요. 여기서는 내용만 볼 수 있어요.",
                            confirmLabel = "내용 보기",
                            cancelLabel = "닫기",
                            onConfirm = { onViewContent(file) },
                        )
                        if (sheetController == null || !sheetController.openAlert(spec)) {
                            pendingExecutable = file
                        }
                    } else {
                        onViewContent(file)
                    }
                },
            )
        }
        if (files.any { isExecutableFileName(it.name) }) {
            Text(
                text = "실행할 수 있는 파일은 앱에서 바로 실행하지 않아요. 컴퓨터에서 확인해 주세요.",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u),
            )
        }
    }
    pendingExecutable?.let { file ->
        NaraAlert(
            spec = NaraAlertSpec(
                title = "이 파일은 여기서 실행하지 않아요",
                body = "${file.name} 파일은 컴퓨터에서 명령을 실행할 수 있어요. 여기서는 내용만 볼 수 있어요.",
                confirmLabel = "내용 보기",
                cancelLabel = "닫기",
                onConfirm = {
                    pendingExecutable = null
                    onViewContent(file)
                },
                onDismiss = { pendingExecutable = null },
            ),
            onConfirm = {
                pendingExecutable = null
                onViewContent(file)
            },
            onDismiss = { pendingExecutable = null },
        )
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
