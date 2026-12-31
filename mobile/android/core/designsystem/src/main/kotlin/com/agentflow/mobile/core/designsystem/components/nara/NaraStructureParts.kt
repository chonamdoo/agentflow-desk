package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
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
import androidx.compose.ui.geometry.Offset
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.dp
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.LocalInsideNaraCard
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
fun NaraNote(
    title: String,
    modifier: Modifier = Modifier,
    reason: String? = null,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
    isError: Boolean = false,
    tone: NoticeTone = if (isError) NoticeTone.DANGER else NoticeTone.INFO,
    icon: ImageVector? = null,
) {
    val tokens = AgentFlowTokens.colors
    val embedded = LocalInsideNaraCard.current
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    val surface = if (embedded) {
        Modifier.heightIn(min = AgentFlowSpacing.s7u)
    } else {
        Modifier
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u)
    }
    Row(
        modifier = modifier
            .fillMaxWidth()
            .then(surface)
            .testTag("nara-part-note"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(if (embedded) AgentFlowSpacing.s2u else AgentFlowSpacing.s3u),
    ) {
        Icon(
            imageVector = icon ?: if (tone == NoticeTone.INFO) DsIcons.Info else DsIcons.Warning,
            contentDescription = null,
            tint = when (tone) {
                NoticeTone.DANGER -> tokens.failed
                NoticeTone.WARN -> tokens.needs
                NoticeTone.INFO -> tokens.fg3
            },
            modifier = Modifier.size(if (embedded) AgentFlowComponentSize.iconMd else AgentFlowComponentSize.iconLg),
        )
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                color = when {
                    !embedded -> tokens.fg
                    tone == NoticeTone.DANGER -> tokens.failed
                    else -> tokens.fg3
                },
            )
            if (!reason.isNullOrBlank()) {
                Text(
                    text = reason,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
            }
        }
        if (actionLabel != null && onAction != null) {
            val actionShape = RoundedCornerShape(AgentFlowRadius.md)
            val actionSource = remember { MutableInteractionSource() }
            val actionFocused by actionSource.collectIsFocusedAsState()
            Text(
                text = actionLabel,
                style = MaterialTheme.typography.labelLarge,
                color = tokens.fg,
                modifier = Modifier
                    .clip(actionShape)
                    .background(tokens.s2)
                    .heightIn(min = NaraTouchMetrics.minTouchTarget)
                    .naraFocusBorder(actionFocused, actionShape)
                    .clickable(interactionSource = actionSource, indication = null, role = Role.Button, onClick = onAction)
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2_5u),
                maxLines = 1,
            )
        }
    }
}

@Composable
fun NaraReconnectionNote(
    draftCleared: Boolean,
    onReconnect: () -> Unit,
    modifier: Modifier = Modifier,
) {
    NaraNote(
        title = if (draftCleared) NaraReconnectionCopy.COMPOSER_CLEARED else NaraReconnectionCopy.DEFAULT_EXPIRED,
        actionLabel = NaraReconnectionCopy.ACTION_RECONNECT,
        onAction = onReconnect,
        isError = true,
        modifier = modifier.testTag("nara-reconnection-note"),
    )
}

@Composable
fun NaraRadioCircle(
    selected: Boolean,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val checkColor = if (tokens.isDark) tokens.bg else Color.White
    Box(
        modifier = modifier
            .size(20.dp)
            .clip(CircleShape)
            .then(
                if (selected) {
                    Modifier.background(tokens.mint, CircleShape)
                } else {
                    Modifier.border(AgentFlowBorder.focus, tokens.fg4, CircleShape)
                },
            )
            .testTag(if (selected) "nara-radio-circle-selected" else "nara-radio-circle"),
        contentAlignment = Alignment.Center,
    ) {
        if (selected) {
            Icon(
                imageVector = DsIcons.Check,
                contentDescription = null,
                tint = checkColor,
                modifier = Modifier.size(13.dp),
            )
        }
    }
}

@Composable
fun NaraPinIconButton(
    pinned: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    Box(
        modifier = modifier
            .size(NaraTouchMetrics.touchTarget)
            .clip(shape)
            .naraFocusBorder(focused, shape)
            .clickable(
                interactionSource = interactionSource,
                indication = LocalIndication.current,
                enabled = enabled,
                role = Role.Button,
                onClickLabel = if (pinned) "고정 해제" else "고정하기",
                onClick = onClick,
            )
            .testTag("nara-pin-button"),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = if (pinned) DsIcons.PinFilled else DsIcons.Pin,
            contentDescription = if (pinned) "고정 해제" else "고정하기",
            tint = if (pinned) tokens.fg else tokens.fg4,
            modifier = Modifier
                .size(AgentFlowComponentSize.iconMd)
                .graphicsLayer { rotationZ = 45f },
        )
    }
}

@Composable
fun NaraPinnedSectionHeader(
    count: Int,
    expanded: Boolean,
    collapsible: Boolean,
    onToggle: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .clip(shape)
            .then(
                if (collapsible) {
                    Modifier.clickable(
                        role = Role.Button,
                        onClickLabel = if (expanded) "고정된 대화 접기" else "고정된 대화 펼치기",
                        onClick = onToggle,
                    )
                } else {
                    Modifier
                },
            )
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u)
            .testTag("nara-pinned-section-header"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Icon(
            imageVector = DsIcons.PinFilled,
            contentDescription = null,
            tint = tokens.fg3,
            modifier = Modifier.size(AgentFlowComponentSize.iconSm),
        )
        Text(
            text = "고정됨 · $count",
            style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
            color = tokens.fg3,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (collapsible) {
            Icon(
                imageVector = if (expanded) DsIcons.ChevronUp else DsIcons.ChevronDown,
                contentDescription = if (expanded) "접기" else "펼치기",
                tint = tokens.fg3,
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            )
        }
    }
}

@Composable
fun NaraRow(
    title: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    trailing: String? = null,
    trailingIsWaitingCount: Boolean = false,
    selected: Boolean = false,
    state: NaraLoadState = NaraLoadState.READY,
    leading: (@Composable () -> Unit)? = null,
    trailingContent: (@Composable () -> Unit)? = null,
    onClick: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    if (state == NaraLoadState.LOADING) {
        Column(
            modifier = modifier.fillMaxWidth().padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u).testTag("nara-part-row"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            repeat(3) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(if (it == 2) 0.6f else 0.9f)
                        .height(AgentFlowSpacing.s3u)
                        .clip(RoundedCornerShape(AgentFlowRadius.sm))
                        .background(tokens.s2),
                )
            }
        }
        return
    }
    if (state == NaraLoadState.EMPTY) {
        Text(
            text = title,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
            modifier = modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2u)
                .testTag("nara-part-row"),
        )
        return
    }
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val bg = if (selected) tokens.sel else tokens.bg.copy(alpha = 0f)
    val titleColor = when {
        state == NaraLoadState.DONE || state == NaraLoadState.OFFLINE -> tokens.fg3
        selected -> tokens.fg
        else -> tokens.fg2
    }
    val trailingColor = when {
        trailingIsWaitingCount -> tokens.needs
        state == NaraLoadState.FAILED -> tokens.failed
        else -> tokens.fg3
    }
    val interactionModifier = if (onClick != null) {
        val interactionSource = remember { MutableInteractionSource() }
        val focused by interactionSource.collectIsFocusedAsState()
        Modifier
            .naraFocusBorder(focused, shape)
            .clickable(interactionSource = interactionSource, indication = null, role = Role.Button, onClick = onClick)
    } else {
        Modifier
    }
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = if (subtitle != null) NaraTouchMetrics.rowWithSubtitleMinHeight else NaraTouchMetrics.touchTarget)
            .clip(shape)
            .background(bg, shape)
            .then(interactionModifier)
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u)
            .testTag("nara-part-row"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        if (leading != null) leading()
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyMedium.copy(fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium),
                color = titleColor,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (!subtitle.isNullOrBlank()) {
                Text(
                    text = subtitle,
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
                style = MaterialTheme.typography.labelMedium.copy(
                    fontWeight = if (trailingIsWaitingCount) FontWeight.SemiBold else FontWeight.Normal,
                ),
                color = trailingColor,
                maxLines = 1,
            )
        }
        if (trailingContent != null) trailingContent()
    }
}

@Composable
fun NaraView(
    name: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    state: NaraLoadState = NaraLoadState.READY,
    quoteLabel: String? = null,
    onQuote: (() -> Unit)? = null,
    onBack: (() -> Unit)? = null,
    body: @Composable ColumnScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(tokens.bg)
            .testTag("nara-part-view"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        NaraHead(title = name, subtitle = subtitle, state = state, onBack = onBack)
        when (state) {
            NaraLoadState.EMPTY -> Text("볼 것이 없어요.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3, modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u))
            NaraLoadState.FAILED -> NaraNote(title = "열지 못했어요.", isError = true, modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u))
            else -> Column(
                modifier = Modifier.fillMaxWidth().padding(horizontal = AgentFlowSpacing.s4u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                content = body,
            )
        }
        if (quoteLabel != null && onQuote != null) {
            SecondaryActionButton(
                label = quoteLabel,
                onClick = onQuote,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u),
            )
        }
    }
}

@Composable
fun NaraGraphLine(
    points: List<Float>,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Canvas(modifier = modifier.fillMaxWidth().height(AgentFlowSpacing.s9u)) {
        if (points.size < 2) return@Canvas
        val minVal = points.minOrNull() ?: 0f
        val maxVal = points.maxOrNull() ?: 1f
        val span = (maxVal - minVal).takeIf { it > 0f } ?: 1f
        val stepX = size.width / (points.size - 1).coerceAtLeast(1)
        val strokeWidth = AgentFlowBorder.thick.toPx()
        val dotRadius = AgentFlowBorder.thick.toPx()
        val path = Path()
        points.forEachIndexed { index, value ->
            val x = index * stepX
            val normalized = (value - minVal) / span
            val y = size.height - (normalized * size.height)
            if (index == 0) path.moveTo(x, y) else path.lineTo(x, y)
            drawCircle(color = tokens.needs, radius = dotRadius, center = Offset(x, y))
        }
        drawPath(
            path = path,
            color = tokens.needs,
            style = Stroke(width = strokeWidth, cap = StrokeCap.Round, join = StrokeJoin.Round),
        )
    }
}

@Composable
fun NaraSift(
    title: String,
    reason: String,
    remainingCount: Int,
    onKeep: () -> Unit,
    onSkip: () -> Unit,
    onHold: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
    isGuess: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.xl)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(AgentFlowSpacing.s4u)
            .testTag("nara-part-sift"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("남은 수 $remainingCount", style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
            if (isGuess) {
                Text("추측", style = MaterialTheme.typography.labelSmall, color = tokens.fg2)
            }
        }
        Text(title, style = MaterialTheme.typography.headlineSmall, color = tokens.fg)
        Text(reason, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            SecondaryActionButton(label = "빼기", onClick = onSkip, modifier = Modifier.weight(1f))
            if (onHold != null) {
                SecondaryActionButton(label = "보류", onClick = onHold, modifier = Modifier.weight(1f))
            }
            PrimaryActionButton(label = "남기기", onClick = onKeep, modifier = Modifier.weight(1f))
        }
    }
}

@Composable
fun NaraSent(
    recipient: String,
    item: String,
    statusLabel: String,
    timeLabel: String,
    modifier: Modifier = Modifier,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
    outcomeUnknown: Boolean = false,
) {
    NaraRow(
        title = "$recipient · $item",
        subtitle = if (outcomeUnknown) "$statusLabel · 결과 모름 ($timeLabel)" else "$statusLabel · $timeLabel",
        trailing = if (outcomeUnknown) "확인 필요" else actionLabel,
        onClick = if (outcomeUnknown) null else onAction,
        modifier = modifier.testTag("nara-part-sent"),
    )
}

@Composable
fun NaraHist(
    timeLabel: String,
    changeSummary: String,
    actor: String,
    modifier: Modifier = Modifier,
    onRevert: (() -> Unit)? = null,
    cannotRevertReason: String? = null,
) {
    val controller = LocalNaraSheetController.current
    var showConfirm by remember { mutableStateOf(false) }
    val requestRevert: (() -> Unit)? = if (onRevert != null && cannotRevertReason == null) {
        {
            if (controller != null) {
                controller.openAlert(
                    NaraAlertSpec(
                        title = "되돌리기",
                        body = "$changeSummary 변경을 되돌릴까요?",
                        confirmLabel = "되돌리기",
                        cancelLabel = "취소",
                        onConfirm = onRevert,
                    ),
                )
            } else {
                showConfirm = true
            }
        }
    } else {
        null
    }
    NaraRow(
        title = changeSummary,
        subtitle = cannotRevertReason ?: "$actor · $timeLabel",
        trailing = if (requestRevert != null) "되돌리기" else null,
        onClick = requestRevert,
        modifier = modifier.testTag("nara-part-hist"),
    )
    if (showConfirm && onRevert != null) {
        NaraAlert(
            spec = NaraAlertSpec(
                title = "되돌리기",
                body = "$changeSummary 변경을 되돌릴까요?",
                confirmLabel = "되돌리기",
                cancelLabel = "취소",
                onConfirm = {
                    showConfirm = false
                    onRevert()
                },
                onDismiss = { showConfirm = false },
            ),
            onConfirm = {
                showConfirm = false
                onRevert()
            },
            onDismiss = { showConfirm = false },
        )
    }
}
