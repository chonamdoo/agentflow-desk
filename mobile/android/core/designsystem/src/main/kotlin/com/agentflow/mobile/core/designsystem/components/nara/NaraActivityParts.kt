package com.agentflow.mobile.core.designsystem.components.nara

import android.animation.ValueAnimator
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.BotCharacter
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDuration
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity
import kotlinx.coroutines.delay

enum class NaraAgentItemStatus {
    RUNNING,
    DONE,
    STOPPED,
    FAILED,
}

@Immutable
data class NaraLiveActivityDevice(
    val label: String,
    val count: Int,
    val isReconnecting: Boolean = false,
    val isDisconnected: Boolean = false,
    val isWeb: Boolean = false,
    val onClick: () -> Unit,
)

@Immutable
data class NaraAgentRowItem(
    val id: String,
    val title: String,
    val status: NaraAgentItemStatus,
    val meta: String? = null,
    val detailFields: List<Pair<String, String>> = emptyList(),
    val canStop: Boolean = false,
    val isStopping: Boolean = false,
    val statusNote: String? = null,
    val noticeMessage: String? = null,
    val isNoticeError: Boolean = false,
    val botSeed: String? = null,
    val botName: String? = null,
    val elapsedLabel: String? = null,
    val startedAtEpochMs: Long? = null,
    val logLines: List<String> = emptyList(),
    val canInstruct: Boolean = false,
    val parentLabel: String? = null,
    val timeLabel: String? = null,
    val hasUnobservedChildren: Boolean = false,
    val rowTestTag: String = "nara-agent-row-$id",
    val isNavigable: Boolean = true,
)

enum class NaraLiveActivityMode {
    HIDDEN,
    DEVICES_ONLY,
    AGENTS_ONLY,
    BOTH,
}

fun resolveNaraLiveActivityMode(
    deviceCount: Int,
    activeAgents: Int,
    totalAgents: Int,
    keyboardVisible: Boolean,
): NaraLiveActivityMode {
    if (keyboardVisible) return NaraLiveActivityMode.HIDDEN
    val showDevice = deviceCount > 0
    val showAgents = activeAgents > 0 && totalAgents > 0
    return when {
        showDevice && showAgents -> NaraLiveActivityMode.BOTH
        showDevice -> NaraLiveActivityMode.DEVICES_ONLY
        showAgents -> NaraLiveActivityMode.AGENTS_ONLY
        else -> NaraLiveActivityMode.HIDDEN
    }
}

@Immutable
data class NaraActivityDockState(
    val showActivity: Boolean,
    val showScrollToBottom: Boolean,
) {
    val isVisible: Boolean
        get() = showActivity || showScrollToBottom
}

fun resolveNaraActivityDockState(
    deviceCount: Int,
    activeAgents: Int,
    totalAgents: Int,
    canScrollToBottom: Boolean,
    keyboardVisible: Boolean,
): NaraActivityDockState {
    if (keyboardVisible) {
        return NaraActivityDockState(showActivity = false, showScrollToBottom = false)
    }
    val mode = resolveNaraLiveActivityMode(
        deviceCount = deviceCount,
        activeAgents = activeAgents,
        totalAgents = totalAgents,
        keyboardVisible = false,
    )
    return NaraActivityDockState(
        showActivity = mode != NaraLiveActivityMode.HIDDEN,
        showScrollToBottom = canScrollToBottom,
    )
}

@Composable
fun NaraLiveActivityScrollDock(
    device: NaraLiveActivityDevice?,
    activeAgents: Int,
    totalAgents: Int,
    onOpenAgents: () -> Unit,
    canScrollToBottom: Boolean,
    onScrollToBottom: () -> Unit,
    modifier: Modifier = Modifier,
    hasNewResponse: Boolean = false,
    keyboardVisible: Boolean = WindowInsets.ime.getBottom(LocalDensity.current) > 0,
) {
    val dockState = resolveNaraActivityDockState(
        deviceCount = device?.count ?: 0,
        activeAgents = activeAgents,
        totalAgents = totalAgents,
        canScrollToBottom = canScrollToBottom,
        keyboardVisible = keyboardVisible,
    )
    if (!dockState.isVisible) return
    val tokens = AgentFlowTokens.colors
    val motionPaused = LocalNaraMotionPaused.current || !ValueAnimator.areAnimatorsEnabled()
    val sizeSpec = if (motionPaused) snap<androidx.compose.ui.unit.IntSize>() else tween(AgentFlowDuration.dur2Ms)
    val fadeSpec = if (motionPaused) snap<Float>() else tween(AgentFlowDuration.dur2Ms)
    val slideSpec = if (motionPaused) snap<androidx.compose.ui.unit.IntOffset>() else tween(AgentFlowDuration.dur2Ms)
    Box(
        modifier = modifier
            .fillMaxWidth()
            .testTag("nara-activity-scroll-dock"),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            modifier = Modifier.animateContentSize(sizeSpec),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            if (dockState.showActivity) {
                NaraLiveActivityPill(
                    device = device,
                    activeAgents = activeAgents,
                    totalAgents = totalAgents,
                    onOpenAgents = onOpenAgents,
                    keyboardVisible = false,
                    modifier = Modifier.weight(1f, fill = false),
                )
            }
            AnimatedVisibility(
                visible = dockState.showScrollToBottom,
                enter = fadeIn(fadeSpec) +
                    slideInHorizontally(slideSpec) { it / 2 } +
                    expandHorizontally(sizeSpec, expandFrom = Alignment.End),
                exit = fadeOut(fadeSpec) +
                    slideOutHorizontally(slideSpec) { it / 2 } +
                    shrinkHorizontally(sizeSpec, shrinkTowards = Alignment.End),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (dockState.showActivity) {
                        Spacer(modifier = Modifier.width(AgentFlowSpacing.s2u))
                    }
                    Box(
                        modifier = Modifier
                            .heightIn(min = NaraTouchMetrics.touchTarget)
                            .widthIn(min = NaraTouchMetrics.touchTarget)
                            .shadow(elevation = AgentFlowSpacing.s1u, shape = RoundedCornerShape(AgentFlowRadius.pill), clip = false)
                            .clip(RoundedCornerShape(AgentFlowRadius.pill))
                            .background(tokens.s2, RoundedCornerShape(AgentFlowRadius.pill))
                            .border(AgentFlowBorder.hairline, tokens.line2, RoundedCornerShape(AgentFlowRadius.pill))
                            .clickable(role = Role.Button, onClick = onScrollToBottom)
                            .padding(horizontal = if (hasNewResponse) AgentFlowSpacing.s3u else AgentFlowSpacing.zero)
                            .semantics {
                                contentDescription = if (hasNewResponse) "새 응답 · 맨 아래로" else "맨 아래로"
                            }
                            .testTag("nara-scroll-to-bottom-btn"),
                        contentAlignment = Alignment.Center,
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        ) {
                            Icon(
                                imageVector = DsIcons.ChevronDown,
                                contentDescription = null,
                                tint = tokens.fg,
                                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                            )
                            if (hasNewResponse) {
                                Text(
                                    text = "새 응답",
                                    style = MaterialTheme.typography.labelMedium,
                                    color = tokens.fg,
                                    maxLines = 1,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun NaraLiveActivityPill(
    device: NaraLiveActivityDevice?,
    activeAgents: Int,
    totalAgents: Int,
    onOpenAgents: () -> Unit,
    modifier: Modifier = Modifier,
    keyboardVisible: Boolean = WindowInsets.ime.getBottom(LocalDensity.current) > 0,
) {
    val mode = resolveNaraLiveActivityMode(
        deviceCount = device?.count ?: 0,
        activeAgents = activeAgents,
        totalAgents = totalAgents,
        keyboardVisible = keyboardVisible,
    )
    if (mode == NaraLiveActivityMode.HIDDEN) return
    val showDevice = mode == NaraLiveActivityMode.DEVICES_ONLY || mode == NaraLiveActivityMode.BOTH
    val showAgents = mode == NaraLiveActivityMode.AGENTS_ONLY || mode == NaraLiveActivityMode.BOTH

    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    val both = mode == NaraLiveActivityMode.BOTH

    Row(
        modifier = modifier
            .shadow(elevation = AgentFlowSpacing.s1u, shape = shape, clip = false)
            .clip(shape)
            .background(tokens.s2, shape)
            .border(AgentFlowBorder.hairline, tokens.line2, shape)
            .semantics { contentDescription = "실행 상태" }
            .testTag("nara-live-activity-pill"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (showDevice && device != null) {
            val dotColor = when {
                device.isDisconnected -> tokens.failed
                device.isReconnecting -> tokens.running
                else -> tokens.fg
            }
            val startPad = AgentFlowSpacing.s4u
            val endPad = if (both) AgentFlowSpacing.s3u else AgentFlowSpacing.s4u
            val description = "${device.label}, 실행 화면 열기"
            Row(
                modifier = Modifier
                    .heightIn(min = NaraTouchMetrics.touchTarget)
                    .clickable(role = Role.Button, onClick = device.onClick)
                    .semantics { contentDescription = description }
                    .padding(start = startPad, end = endPad)
                    .testTag("nara-live-activity-device"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                Icon(
                    imageVector = if (device.isWeb) DsIcons.Globe else DsIcons.Device,
                    contentDescription = null,
                    tint = tokens.fg,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
                if (both) {
                    Box(
                        modifier = Modifier
                            .widthIn(min = AgentFlowSpacing.s5u)
                            .clip(RoundedCornerShape(AgentFlowRadius.sm))
                            .background(tokens.sel)
                            .padding(horizontal = AgentFlowSpacing.s1u, vertical = AgentFlowSpacing.s0_5u),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = device.count.toString(),
                            style = MaterialTheme.typography.labelMedium.copy(
                                fontWeight = FontWeight.SemiBold,
                                fontFeatureSettings = "tnum",
                            ),
                            color = tokens.fg,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                } else {
                    Text(
                        text = device.label,
                        style = MaterialTheme.typography.labelLarge.copy(
                            fontWeight = FontWeight.Medium,
                            fontFeatureSettings = "tnum",
                        ),
                        color = tokens.fg,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                }
                Box(
                    modifier = Modifier
                        .size(AgentFlowSpacing.s1_5u)
                        .clip(CircleShape)
                        .background(dotColor, CircleShape)
                        .testTag("nara-live-activity-device-dot"),
                )
            }
        }
        if (both) {
            Box(
                modifier = Modifier
                    .width(AgentFlowBorder.hairline)
                    .height(AgentFlowSpacing.s5u)
                    .background(tokens.line2)
                    .testTag("nara-live-activity-divider"),
            )
        }
        if (showAgents) {
            val startPad = if (both) AgentFlowSpacing.s3u else AgentFlowSpacing.s4u
            val endPad = AgentFlowSpacing.s4u
            val text = if (both) "$activeAgents/$totalAgents" else "$activeAgents/$totalAgents 실행 중"
            val description = "에이전트 ${totalAgents}개 중 ${activeAgents}개 실행 중"
            Row(
                modifier = Modifier
                    .heightIn(min = NaraTouchMetrics.touchTarget)
                    .clickable(role = Role.Button, onClick = onOpenAgents)
                    .semantics { contentDescription = description }
                    .padding(start = startPad, end = endPad)
                    .testTag("nara-live-activity-agents"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                Icon(
                    imageVector = DsIcons.Agents,
                    contentDescription = null,
                    tint = tokens.fg,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
                Text(
                    text = text,
                    style = MaterialTheme.typography.labelLarge.copy(
                        fontWeight = FontWeight.Medium,
                        fontFeatureSettings = "tnum",
                    ),
                    color = tokens.fg,
                    maxLines = 1,
                    softWrap = false,
                )
                Box(
                    modifier = Modifier
                        .size(AgentFlowSpacing.s1_5u)
                        .clip(CircleShape)
                        .background(tokens.running, CircleShape)
                        .testTag("nara-live-activity-agents-dot"),
                )
            }
        }
    }
}

@Composable
fun NaraAgentsSheet(
    items: List<NaraAgentRowItem>,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    onStopAgent: ((String) -> Unit)? = null,
    onDismissNotice: ((String) -> Unit)? = null,
    onSendInstruction: ((String, String) -> Unit)? = null,
    sheetId: String = "nara-agents-sheet",
    listTestTag: String = "nara-agents-sheet",
    initialSelectedId: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    var selectedId by remember(sheetId, initialSelectedId) { mutableStateOf(initialSelectedId) }
    var expandedFullScreen by remember(sheetId) { mutableStateOf(false) }
    val selectedItem = selectedId?.let { id -> items.firstOrNull { it.id == id } }
    LaunchedEffect(items, selectedId) {
        if (selectedId != null && items.none { it.id == selectedId }) {
            selectedId = null
            expandedFullScreen = false
        }
    }
    val runningCount = items.count { it.status == NaraAgentItemStatus.RUNNING }
    val title = if (selectedItem != null) selectedItem.title else "작업 중인 에이전트 · ${runningCount}개"

    if (expandedFullScreen && selectedItem != null) {
        NaraOverlay(
            title = selectedItem.title,
            subtitle = selectedItem.elapsedLabel ?: selectedItem.meta,
            onDismiss = { expandedFullScreen = false },
            overlayId = "$sheetId:fullscreen:${selectedItem.id}",
            modifier = Modifier.testTag("nara-agent-detail-fullscreen"),
        ) {
            NaraAgentDetailBody(
                item = selectedItem,
                onBackToList = {
                    expandedFullScreen = false
                    selectedId = null
                },
                onClose = {
                    expandedFullScreen = false
                    onDismiss()
                },
                onExpandFullScreen = null,
                onStopAgent = onStopAgent,
                onDismissNotice = onDismissNotice,
                onSendInstruction = onSendInstruction,
                showInlineHeader = false,
            )
        }
        return
    }

    NaraSheet(
        title = title,
        onDismiss = onDismiss,
        modifier = modifier,
        sheetId = sheetId,
        leadingHeaderAction = if (selectedItem != null) {
            {
                IconButton(
                    onClick = { selectedId = null },
                    modifier = Modifier
                        .size(NaraTouchMetrics.touchTarget)
                        .testTag("nara-agent-detail-back"),
                ) {
                    Icon(
                        imageVector = DsIcons.Back,
                        contentDescription = "에이전트 목록으로 돌아가기",
                        tint = tokens.fg2,
                    )
                }
            }
        } else {
            null
        },
        onBack = if (selectedItem != null) {
            { selectedId = null }
        } else {
            null
        },
    ) {
        Column(
            modifier = Modifier
                .weight(1f, fill = false)
                .fillMaxWidth()
                .onPreviewKeyEvent { event ->
                    if (selectedItem != null &&
                        event.type == KeyEventType.KeyUp &&
                        (event.key == Key.Back || event.key == Key.Escape)
                    ) {
                        selectedId = null
                        true
                    } else {
                        false
                    }
                }
                .verticalScroll(rememberScrollState())
                .testTag(listTestTag),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            if (selectedItem != null) {
                NaraAgentDetailBody(
                    item = selectedItem,
                    onBackToList = { selectedId = null },
                    onClose = onDismiss,
                    onExpandFullScreen = { expandedFullScreen = true },
                    onStopAgent = onStopAgent,
                    onDismissNotice = onDismissNotice,
                    onSendInstruction = onSendInstruction,
                    showInlineHeader = true,
                )
            } else if (items.isEmpty()) {
                Text(
                    text = "작업 중인 에이전트가 없어요.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                    modifier = Modifier.padding(vertical = AgentFlowSpacing.s3u),
                )
            } else {
                items.forEachIndexed { index, item ->
                    if (index > 0) {
                        NaraStraightDivider()
                    }
                    NaraActivityAgentRow(
                        item = item,
                        onOpenDetail = { selectedId = item.id },
                        onStopAgent = onStopAgent,
                        onDismissNotice = onDismissNotice,
                    )
                }
            }
        }
    }
}

@Composable
fun NaraActivityAgentRow(
    item: NaraAgentRowItem,
    onOpenDetail: (() -> Unit)?,
    modifier: Modifier = Modifier,
    onStopAgent: ((String) -> Unit)? = null,
    onDismissNotice: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val dotColor = when (item.status) {
        NaraAgentItemStatus.RUNNING -> tokens.fg
        NaraAgentItemStatus.FAILED -> tokens.failed
        NaraAgentItemStatus.DONE, NaraAgentItemStatus.STOPPED -> tokens.fg4
    }
    val botIdentity = remember(item.botSeed, item.id) {
        val seed = item.botSeed?.takeIf { it.isNotBlank() } ?: return@remember null
        BotIdentity.of(seed)
    }
    val botState = when (item.status) {
        NaraAgentItemStatus.RUNNING -> BotCharacterState.WORKING
        NaraAgentItemStatus.FAILED -> BotCharacterState.BLOCKED
        NaraAgentItemStatus.DONE, NaraAgentItemStatus.STOPPED -> BotCharacterState.IDLE
    }
    val rowClickModifier = if (onOpenDetail != null && item.isNavigable) {
        Modifier.clickable(role = Role.Button, onClick = onOpenDetail)
    } else {
        Modifier
    }
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(start = if (item.parentLabel != null) AgentFlowSpacing.s3u else AgentFlowSpacing.zero)
            .clip(RoundedCornerShape(AgentFlowRadius.md))
            .then(rowClickModifier)
            .testTag(item.rowTestTag),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        if (!item.parentLabel.isNullOrBlank()) {
            Text(
                text = item.parentLabel,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .padding(horizontal = AgentFlowSpacing.s2u)
                    .testTag("session-agent-parent-${item.id}"),
            )
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = NaraTouchMetrics.rowWithSubtitleMinHeight)
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            Row(
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = NaraTouchMetrics.touchTarget),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                if (botIdentity != null) {
                    BotCharacter(
                        state = botState,
                        silhouette = botIdentity.silhouette,
                        hueSlot = botIdentity.hue,
                        groundColor = tokens.bg,
                        size = AgentFlowComponentSize.avatarSm,
                        preset = botIdentity.preset,
                    )
                } else {
                    Box(
                        modifier = Modifier
                            .size(AgentFlowSpacing.s4u)
                            .align(Alignment.Top)
                            .padding(top = AgentFlowSpacing.s1u),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (item.status == NaraAgentItemStatus.RUNNING) {
                            Box(
                                modifier = Modifier
                                    .size(AgentFlowSpacing.s3_5u)
                                    .clip(CircleShape)
                                    .background(tokens.sel, CircleShape),
                            )
                        }
                        Box(
                            modifier = Modifier
                                .size(AgentFlowSpacing.s2u)
                                .clip(CircleShape)
                                .background(dotColor, CircleShape),
                        )
                    }
                }
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    Text(
                        text = item.title,
                        style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                        color = tokens.fg,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    val distinctBotName = item.botName
                        ?.takeIf { name ->
                            name.isNotBlank() &&
                                name != item.title &&
                                item.meta?.contains(name) != true
                        }
                    val metaText = listOfNotNull(distinctBotName, item.meta, item.statusNote)
                        .filter { it.isNotBlank() }
                        .joinToString(" · ")
                    if (metaText.isNotBlank()) {
                        Text(
                            text = metaText,
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.fg3,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (!item.timeLabel.isNullOrBlank()) {
                        Text(
                            text = item.timeLabel,
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.fg3,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.testTag("session-agent-time-${item.id}"),
                        )
                    }
                    if (item.hasUnobservedChildren) {
                        Text(
                            text = "팀원 확인할 수 없음",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.fg3,
                            modifier = Modifier.testTag("session-agent-unobserved-${item.id}"),
                        )
                    }
                }
            }
            if (item.isStopping) {
                Box(
                    modifier = Modifier
                        .size(NaraTouchMetrics.touchTarget)
                        .testTag("nara-agent-stopping-${item.id}"),
                    contentAlignment = Alignment.Center,
                ) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        strokeWidth = AgentFlowBorder.thick,
                        color = tokens.fg3,
                    )
                }
            } else if (item.canStop && onStopAgent != null) {
                IconButton(
                    onClick = { onStopAgent(item.id) },
                    modifier = Modifier
                        .size(NaraTouchMetrics.touchTarget)
                        .clip(CircleShape)
                        .background(tokens.s2, CircleShape)
                        .testTag("nara-agent-stop-${item.id}"),
                ) {
                    Icon(
                        imageVector = DsIcons.Stop,
                        contentDescription = "${item.title} 중지",
                        tint = tokens.failed,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                }
            }
            if (onOpenDetail != null && item.isNavigable) {
                IconButton(
                    onClick = onOpenDetail,
                    modifier = Modifier
                        .size(NaraTouchMetrics.touchTarget)
                        .testTag("nara-agent-detail-${item.id}"),
                ) {
                    Icon(
                        imageVector = DsIcons.Chevron,
                        contentDescription = "${item.title} 상세 보기",
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                }
            }
        }
        item.noticeMessage?.let { message ->
            Column(
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                NoticeBox(
                    title = if (item.isNoticeError) "중지 실패" else "중지 요청 접수",
                    body = message,
                    tone = if (item.isNoticeError) NoticeTone.DANGER else NoticeTone.INFO,
                    modifier = Modifier.testTag("nara-agent-notice-${item.id}"),
                )
                if (onDismissNotice != null) {
                    SecondaryActionButton(
                        label = "안내 닫기",
                        onClick = { onDismissNotice(item.id) },
                        modifier = Modifier.testTag("nara-agent-notice-dismiss-${item.id}"),
                    )
                }
            }
        }
    }
}

@Composable
fun NaraAgentDetailBody(
    item: NaraAgentRowItem,
    onBackToList: (() -> Unit)? = null,
    onClose: (() -> Unit)? = null,
    onExpandFullScreen: (() -> Unit)? = null,
    onStopAgent: ((String) -> Unit)? = null,
    onDismissNotice: ((String) -> Unit)? = null,
    onSendInstruction: ((String, String) -> Unit)? = null,
    showInlineHeader: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val isRunning = item.status == NaraAgentItemStatus.RUNNING
    val motionPaused = LocalNaraMotionPaused.current
    val initialElapsedSec = remember(item.id, item.startedAtEpochMs) {
        val started = item.startedAtEpochMs
        if (started != null && started > 0L) {
            ((System.currentTimeMillis() - started) / 1_000L).coerceAtLeast(0L).toInt()
        } else {
            0
        }
    }
    var elapsedSec by remember(item.id, item.startedAtEpochMs, isRunning) { mutableIntStateOf(initialElapsedSec) }
    var draftText by remember(item.id) { mutableStateOf("") }
    var instructionNotice by remember(item.id) { mutableStateOf<String?>(null) }

    LaunchedEffect(item.id, item.startedAtEpochMs, isRunning, motionPaused) {
        if (!isRunning || motionPaused) return@LaunchedEffect
        while (true) {
            delay(1_000L)
            val started = item.startedAtEpochMs
            elapsedSec = if (started != null && started > 0L) {
                ((System.currentTimeMillis() - started) / 1_000L).coerceAtLeast(0L).toInt()
            } else {
                elapsedSec + 1
            }
        }
    }

    val identity = remember(item.botSeed, item.id) {
        BotIdentity.of(item.botSeed?.takeIf { it.isNotBlank() } ?: item.id)
    }
    val botState = when (item.status) {
        NaraAgentItemStatus.RUNNING -> BotCharacterState.WORKING
        NaraAgentItemStatus.FAILED -> BotCharacterState.BLOCKED
        NaraAgentItemStatus.DONE, NaraAgentItemStatus.STOPPED -> BotCharacterState.IDLE
    }
    val liveElapsedSubtitle = remember(item.elapsedLabel, item.startedAtEpochMs, item.meta, isRunning, elapsedSec) {
        val formattedElapsed = when {
            elapsedSec >= 3600 -> "${elapsedSec / 3600}시간 ${(elapsedSec % 3600) / 60}분"
            elapsedSec >= 60 -> "${elapsedSec / 60}분 ${elapsedSec % 60}초"
            else -> "${elapsedSec}초"
        }
        when {
            isRunning && item.startedAtEpochMs != null ->
                "실행 중 · $formattedElapsed"
            isRunning && !item.elapsedLabel.isNullOrBlank() && elapsedSec == 0 ->
                "실행 중 · ${item.elapsedLabel}"
            isRunning -> {
                val base = item.elapsedLabel?.takeIf { it.isNotBlank() }?.let { "$it + " }.orEmpty()
                "실행 중 · ${base}$formattedElapsed"
            }
            else -> listOfNotNull(item.elapsedLabel, item.meta).firstOrNull().orEmpty()
        }
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = AgentFlowSpacing.s2u)
            .testTag("nara-agent-detail-view"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        if (showInlineHeader) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("nara-agent-detail-header"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                BotCharacter(
                    state = botState,
                    silhouette = identity.silhouette,
                    hueSlot = identity.hue,
                    groundColor = tokens.bg,
                    size = AgentFlowComponentSize.avatarMd,
                    preset = identity.preset,
                    modifier = Modifier.testTag("nara-agent-detail-face"),
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    Text(
                        text = item.title,
                        style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                        color = tokens.fg,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (liveElapsedSubtitle.isNotBlank()) {
                        Text(
                            text = liveElapsedSubtitle,
                            style = MaterialTheme.typography.labelMedium,
                            color = if (isRunning) tokens.running else tokens.fg3,
                            modifier = Modifier.testTag("nara-agent-detail-elapsed"),
                        )
                    }
                }
                if (item.isStopping) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        strokeWidth = AgentFlowBorder.thick,
                        color = tokens.fg3,
                    )
                } else if (item.canStop && onStopAgent != null) {
                    IconButton(
                        onClick = { onStopAgent(item.id) },
                        modifier = Modifier
                            .size(NaraTouchMetrics.touchTarget)
                            .clip(CircleShape)
                            .background(tokens.s2, CircleShape)
                            .testTag("nara-agent-detail-stop-${item.id}"),
                    ) {
                        Icon(
                            imageVector = DsIcons.Stop,
                            contentDescription = "중지",
                            tint = tokens.failed,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    }
                }
                if (onExpandFullScreen != null) {
                    IconButton(
                        onClick = onExpandFullScreen,
                        modifier = Modifier
                            .size(NaraTouchMetrics.touchTarget)
                            .testTag("nara-agent-detail-expand"),
                    ) {
                        Icon(
                            imageVector = DsIcons.ArrowUpRight,
                            contentDescription = "전체 열기",
                            tint = tokens.fg2,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    }
                }
            }
        } else if (item.canStop && onStopAgent != null && !item.isStopping) {
            SecondaryActionButton(
                label = "중지",
                onClick = { onStopAgent(item.id) },
                icon = DsIcons.Stop,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("nara-agent-detail-stop-${item.id}"),
            )
        }
        if (item.detailFields.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                item.detailFields.forEach { (label, value) ->
                    KeyValueRow(label, value)
                }
            }
        }
        val combinedLog = item.logLines
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(AgentFlowRadius.md))
                .background(tokens.s1)
                .border(AgentFlowBorder.hairline, tokens.line, RoundedCornerShape(AgentFlowRadius.md))
                .padding(AgentFlowSpacing.s3u)
                .testTag("nara-agent-detail-log"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            Text(
                text = "실시간 작업 기록",
                style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                color = tokens.fg3,
            )
            if (combinedLog.isEmpty()) {
                Text(
                    text = if (isRunning) "작업 기록을 수신하고 있어요." else "기록된 작업 로그가 없어요.",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
            } else {
                combinedLog.forEach { line ->
                    Text(
                        text = line,
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg2,
                    )
                }
            }
        }
        if (item.isStopping) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    strokeWidth = AgentFlowBorder.thick,
                    color = tokens.fg3,
                )
                Text(
                    text = "중지 요청 중…",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg2,
                )
            }
        }
        item.noticeMessage?.let { message ->
            NoticeBox(
                title = if (item.isNoticeError) "중지 실패" else "중지 요청 접수",
                body = message,
                tone = if (item.isNoticeError) NoticeTone.DANGER else NoticeTone.INFO,
            )
            if (onDismissNotice != null) {
                SecondaryActionButton(
                    label = "안내 닫기",
                    onClick = { onDismissNotice(item.id) },
                )
            }
        }
        if (isRunning && item.canInstruct && onSendInstruction != null) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("nara-agent-detail-composer"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                instructionNotice?.let { note ->
                    Text(
                        text = note,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                }
                OutlinedTextField(
                    value = draftText,
                    onValueChange = { draftText = it },
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("nara-agent-detail-command-input"),
                    placeholder = {
                        Text("${item.botName ?: "에이전트"}에게 추가 지시")
                    },
                    singleLine = true,
                )
                PrimaryActionButton(
                    label = "보내기",
                    onClick = {
                        val trimmed = draftText.trim()
                        if (trimmed.isNotEmpty()) {
                            onSendInstruction(item.id, trimmed)
                            draftText = ""
                            instructionNotice = "지시 전송을 요청했어요."
                        }
                    },
                    enabled = draftText.trim().isNotEmpty(),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("nara-agent-detail-command-send"),
                )
            }
        } else {
            Text(
                text = "관찰 전용 · 작업 기록만 볼 수 있어요.",
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
                modifier = Modifier.testTag("nara-agent-detail-readonly-note"),
            )
        }
    }
}
