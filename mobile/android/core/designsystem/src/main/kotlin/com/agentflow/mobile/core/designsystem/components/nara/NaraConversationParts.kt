package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

enum class NaraInputActionMode { SEND_DISABLED, SEND_ENABLED, STOP }

fun resolveNaraInputAction(
    draftText: String,
    hasAttachments: Boolean,
    isRunning: Boolean,
    enabled: Boolean,
): NaraInputActionMode = when {
    !enabled -> NaraInputActionMode.SEND_DISABLED
    draftText.isNotBlank() || hasAttachments -> NaraInputActionMode.SEND_ENABLED
    isRunning -> NaraInputActionMode.STOP
    else -> NaraInputActionMode.SEND_DISABLED
}

@Composable
fun NaraMsg(
    speaker: String,
    body: String,
    isUser: Boolean,
    modifier: Modifier = Modifier,
    avatar: (@Composable () -> Unit)? = null,
    certaintyLabel: String? = null,
    state: NaraLoadState = NaraLoadState.READY,
    errorReason: String? = null,
    onRetry: (() -> Unit)? = null,
    onOpenEvidence: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    if (isUser) {
        val bubbleShape = RoundedCornerShape(AgentFlowRadius.lg)
        Row(
            modifier = modifier.fillMaxWidth().testTag("nara-part-msg"),
            horizontalArrangement = Arrangement.End,
        ) {
            Column(
                modifier = Modifier
                    .widthIn(max = AgentFlowComponentSize.composerPanel)
                    .clip(bubbleShape)
                    .background(tokens.s2, bubbleShape)
                    .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2_5u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Text(body, style = MaterialTheme.typography.bodyLarge, color = tokens.fg)
                if (state == NaraLoadState.FAILED && onRetry != null) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(errorReason ?: "보내지 못함", style = MaterialTheme.typography.labelMedium, color = tokens.failed)
                        Text(
                            text = "다시 보내기",
                            style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                            color = tokens.fg,
                            modifier = Modifier
                                .heightIn(min = NaraTouchMetrics.minTouchTarget)
                                .clickable(role = Role.Button, onClick = onRetry)
                                .padding(horizontal = AgentFlowSpacing.s1u),
                        )
                    }
                }
            }
        }
        return
    }

    Row(
        modifier = modifier.fillMaxWidth().testTag("nara-part-msg"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.Top,
    ) {
        if (avatar != null) {
            avatar()
        } else {
            val initial = speaker.trim().firstOrNull()?.uppercase() ?: "A"
            Box(
                modifier = Modifier
                    .size(NaraTouchMetrics.brandIconSize)
                    .clip(CircleShape)
                    .background(tokens.s3, CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Text(initial, style = MaterialTheme.typography.labelSmall, color = tokens.fg)
            }
        }
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(speaker, style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
                if (!certaintyLabel.isNullOrBlank()) {
                    Text(certaintyLabel, style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
                }
            }
            if (state == NaraLoadState.LOADING) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(0.72f)
                        .height(AgentFlowSpacing.s4u)
                        .clip(RoundedCornerShape(AgentFlowRadius.sm))
                        .background(tokens.s2),
                )
            } else {
                Text(body, style = MaterialTheme.typography.bodyLarge, color = tokens.fg)
            }
            if (onOpenEvidence != null) {
                Text(
                    text = "근거 열기",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg2,
                    modifier = Modifier
                        .clip(RoundedCornerShape(AgentFlowRadius.md))
                        .background(tokens.s2)
                        .heightIn(min = NaraTouchMetrics.minTouchTarget)
                        .clickable(role = Role.Button, onClick = onOpenEvidence)
                        .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2_5u),
                )
            }
        }
    }
}

@Composable
fun NaraInput(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    isRunning: Boolean,
    onSend: () -> Unit,
    onStop: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    hasAttachments: Boolean = false,
    suggestion: String? = null,
    onInsertSuggestion: ((String) -> Unit)? = null,
    onOpenTools: (() -> Unit)? = null,
    onToggleVoice: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val cardShape = RoundedCornerShape(AgentFlowRadius.xl)
    val actionMode = resolveNaraInputAction(value, hasAttachments, isRunning, enabled)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("nara-part-input"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (!suggestion.isNullOrBlank() && value.isEmpty() && !isRunning && enabled && onInsertSuggestion != null) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(AgentFlowRadius.md))
                    .background(tokens.s2)
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Text(
                    text = suggestion,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = "넣기",
                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                    color = tokens.fg,
                    modifier = Modifier
                        .heightIn(min = NaraTouchMetrics.minTouchTarget)
                        .clickable(role = Role.Button) { onInsertSuggestion(suggestion) }
                        .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2_5u),
                )
            }
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clip(cardShape)
                .background(tokens.s1, cardShape)
                .border(AgentFlowBorder.hairline, tokens.line, cardShape)
                .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s1u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            if (onOpenTools != null) {
                IconButton(
                    onClick = onOpenTools,
                    enabled = enabled,
                    modifier = Modifier
                        .size(NaraTouchMetrics.minTouchTarget)
                        .naraFocusRing(CircleShape),
                ) {
                    Icon(DsIcons.Plus, contentDescription = "도구 열기", tint = if (enabled) tokens.fg2 else tokens.fg4)
                }
            }
            Box(
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = NaraTouchMetrics.minTouchTarget)
                    .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2u),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (value.isEmpty()) {
                    Text(
                        text = placeholder,
                        style = MaterialTheme.typography.bodyLarge,
                        color = tokens.fg4,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                BasicTextField(
                    value = value,
                    onValueChange = onValueChange,
                    enabled = enabled,
                    textStyle = MaterialTheme.typography.bodyLarge.copy(color = if (enabled) tokens.fg else tokens.fg4),
                    cursorBrush = SolidColor(tokens.ring),
                    maxLines = 4,
                    modifier = Modifier.fillMaxWidth().testTag("nara-input-field"),
                )
            }
            if (onToggleVoice != null) {
                IconButton(
                    onClick = onToggleVoice,
                    enabled = enabled && !isRunning,
                    modifier = Modifier
                        .size(NaraTouchMetrics.minTouchTarget)
                        .naraFocusRing(CircleShape),
                ) {
                    Icon(Icons.Outlined.Mic, contentDescription = "음성 입력", tint = tokens.fg3)
                }
            }
            val buttonBg = when (actionMode) {
                NaraInputActionMode.SEND_ENABLED, NaraInputActionMode.STOP -> tokens.action
                NaraInputActionMode.SEND_DISABLED -> tokens.s2
            }
            val buttonFg = when (actionMode) {
                NaraInputActionMode.SEND_ENABLED, NaraInputActionMode.STOP -> tokens.actionInk
                NaraInputActionMode.SEND_DISABLED -> tokens.fg4
            }
            Box(
                modifier = Modifier
                    .size(NaraTouchMetrics.minTouchTarget)
                    .clip(CircleShape)
                    .background(buttonBg, CircleShape)
                    .naraFocusRing(CircleShape)
                    .clickable(
                        enabled = actionMode != NaraInputActionMode.SEND_DISABLED,
                        role = Role.Button,
                    ) {
                        if (actionMode == NaraInputActionMode.STOP) onStop() else onSend()
                    }
                    .testTag("nara-input-action"),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = if (actionMode == NaraInputActionMode.STOP) DsIcons.Stop else DsIcons.ArrowUp,
                    contentDescription = if (actionMode == NaraInputActionMode.STOP) "멈추기" else "보내기",
                    tint = buttonFg,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
            }
        }
    }
}

@Composable
fun NaraAsk(
    question: String,
    body: String,
    confirmLabel: String,
    cancelLabel: String,
    onConfirm: () -> Unit,
    onCancel: () -> Unit,
    modifier: Modifier = Modifier,
    pageLabel: String? = null,
    state: NaraLoadState = NaraLoadState.WAITING,
    collapsedSummary: String? = null,
    onOpenEvidence: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.xl)
    if (state == NaraLoadState.DONE && !collapsedSummary.isNullOrBlank()) {
        Row(
            modifier = modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(AgentFlowRadius.md))
                .background(tokens.s1)
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2_5u)
                .testTag("nara-part-ask"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            Icon(DsIcons.Check, contentDescription = null, tint = tokens.fg3, modifier = Modifier.size(AgentFlowComponentSize.iconMd))
            Text(collapsedSummary, style = MaterialTheme.typography.labelMedium, color = tokens.fg3, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        return
    }
    val actionsEnabled = state == NaraLoadState.WAITING || state == NaraLoadState.READY
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(AgentFlowSpacing.s4u)
            .testTag("nara-part-ask"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            Text(question, style = MaterialTheme.typography.titleMedium, color = tokens.fg, modifier = Modifier.weight(1f))
            if (!pageLabel.isNullOrBlank()) {
                Text(pageLabel, style = MaterialTheme.typography.labelMedium, color = tokens.fg4)
            }
        }
        Text(body, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        if (state == NaraLoadState.OFFLINE) {
            Text("연결이 끊겨 답을 보낼 수 없어요.", style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        }
        if (onOpenEvidence != null) {
            Text(
                text = "근거 열기",
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg2,
                modifier = Modifier
                    .heightIn(min = NaraTouchMetrics.minTouchTarget)
                    .clickable(role = Role.Button, onClick = onOpenEvidence)
                    .padding(vertical = AgentFlowSpacing.s2_5u),
            )
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            SecondaryActionButton(label = cancelLabel, onClick = onCancel, enabled = actionsEnabled, modifier = Modifier.weight(1f))
            PrimaryActionButton(label = confirmLabel, onClick = onConfirm, enabled = actionsEnabled, modifier = Modifier.weight(1f))
        }
    }
}

@Composable
fun NaraRun(
    summary: String,
    timeLabel: String,
    modifier: Modifier = Modifier,
    state: NaraLoadState = NaraLoadState.READY,
    detail: String? = null,
    progressFraction: Float? = null,
    leading: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    var expanded by rememberSaveable(summary) { mutableStateOf(false) }
    val expandable = !detail.isNullOrBlank()
    Column(modifier = modifier.fillMaxWidth().testTag("nara-part-run")) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = NaraTouchMetrics.minTouchTarget)
                .clip(RoundedCornerShape(AgentFlowRadius.md))
                .naraFocusRing(RoundedCornerShape(AgentFlowRadius.md))
                .clickable(enabled = expandable, role = Role.Button) { expanded = !expanded }
                .padding(horizontal = AgentFlowSpacing.s1u, vertical = AgentFlowSpacing.s1_5u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        ) {
            if (leading != null) {
                leading()
            } else {
                val icon = when (state) {
                    NaraLoadState.DONE -> DsIcons.Check
                    NaraLoadState.FAILED -> DsIcons.Warning
                    else -> DsIcons.Spinner
                }
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = if (state == NaraLoadState.FAILED) tokens.failed else tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            }
            Text(
                text = summary,
                style = MaterialTheme.typography.bodyMedium,
                color = if (state == NaraLoadState.FAILED) tokens.failed else tokens.fg2,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Text(timeLabel, style = MaterialTheme.typography.labelMedium, color = tokens.fg4, maxLines = 1)
            if (expandable) {
                Icon(
                    imageVector = if (expanded) DsIcons.ChevronDown else DsIcons.Chevron,
                    contentDescription = null,
                    tint = tokens.fg4,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            }
        }
        if (progressFraction != null) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = AgentFlowSpacing.s7u, bottom = AgentFlowSpacing.s1u)
                    .height(AgentFlowSpacing.s1u)
                    .clip(RoundedCornerShape(AgentFlowRadius.xs))
                    .background(tokens.s3),
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(progressFraction.coerceIn(0f, 1f))
                        .height(AgentFlowSpacing.s1u)
                        .clip(RoundedCornerShape(AgentFlowRadius.xs))
                        .background(tokens.fg2),
                )
            }
        }
        AnimatedVisibility(visible = expanded && !detail.isNullOrBlank()) {
            Text(
                text = detail.orEmpty(),
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
                modifier = Modifier.padding(start = AgentFlowSpacing.s7u, bottom = AgentFlowSpacing.s2u),
            )
        }
    }
}

@Immutable
data class NaraFlowStep(
    val title: String,
    val owner: String,
    val state: NaraLoadState,
)

@Composable
fun NaraFlow(
    steps: List<NaraFlowStep>,
    modifier: Modifier = Modifier,
) {
    if (steps.size <= 1) return
    val tokens = AgentFlowTokens.colors
    Column(modifier = modifier.fillMaxWidth().testTag("nara-part-flow")) {
        steps.forEachIndexed { index, step ->
            val dotColor = when (step.state) {
                NaraLoadState.WAITING -> tokens.needs
                NaraLoadState.FAILED -> tokens.failed
                NaraLoadState.DONE -> tokens.fg4
                else -> tokens.fg
            }
            Row(
                modifier = Modifier.fillMaxWidth().heightIn(min = AgentFlowComponentSize.controlSm),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Box(
                        modifier = Modifier
                            .size(AgentFlowSpacing.s2u)
                            .clip(CircleShape)
                            .background(dotColor, CircleShape),
                    )
                    if (index < steps.lastIndex) {
                        Box(
                            modifier = Modifier
                                .width(AgentFlowBorder.hairline)
                                .height(AgentFlowSpacing.s4u)
                                .background(tokens.line),
                        )
                    }
                }
                Text(
                    text = step.title,
                    style = MaterialTheme.typography.bodyMedium,
                    color = if (step.state == NaraLoadState.DONE) tokens.fg3 else tokens.fg,
                    modifier = Modifier.weight(1f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(step.owner, style = MaterialTheme.typography.labelMedium, color = tokens.fg3, maxLines = 1)
            }
        }
    }
}

@Composable
fun NaraOut(
    name: String,
    creator: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    badge: String? = null,
    state: NaraLoadState = NaraLoadState.READY,
    thumbnail: (@Composable () -> Unit)? = null,
) {
    if (state == NaraLoadState.EMPTY) return
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = modifier
            .widthIn(min = AgentFlowSpacing.s9u * 2)
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .naraFocusRing(shape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(AgentFlowSpacing.s2u)
            .testTag("nara-part-out"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(AgentFlowSpacing.s9u)
                .clip(RoundedCornerShape(AgentFlowRadius.md))
                .background(tokens.s2),
            contentAlignment = Alignment.Center,
        ) {
            if (thumbnail != null && state != NaraLoadState.LOADING) {
                thumbnail()
            } else {
                Icon(
                    imageVector = if (state == NaraLoadState.FAILED) DsIcons.Warning else DsIcons.TabEvidence,
                    contentDescription = null,
                    tint = if (state == NaraLoadState.FAILED) tokens.failed else tokens.fg3,
                )
            }
        }
        Text(
            text = name,
            style = MaterialTheme.typography.labelLarge,
            color = if (state == NaraLoadState.OFFLINE) tokens.fg3 else tokens.fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(creator, style = MaterialTheme.typography.labelMedium, color = tokens.fg3, maxLines = 1)
            if (!badge.isNullOrBlank()) {
                Text(badge, style = MaterialTheme.typography.labelSmall, color = tokens.fg2, maxLines = 1)
            }
        }
    }
}
