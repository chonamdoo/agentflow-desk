package com.agentflow.mobile.core.designsystem.components

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarData
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.SnackbarVisuals
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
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
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.addOutline
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.intl.LocaleList
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDockMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyTypeScale
import com.agentflow.mobile.core.designsystem.theme.AgentFlowStartMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowOpacity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.StatusTone

fun Modifier.innerTopHighlight(
    highlightColor: Color,
    shape: Shape = RoundedCornerShape(AgentFlowRadius.lg),
    borderColor: Color? = null,
    borderWidth: Dp = 1.dp,
): Modifier = drawWithContent {
    drawContent()
    val inset = borderWidth.toPx()
    val path = Path().apply { addOutline(shape.createOutline(size, layoutDirection, this@drawWithContent)) }
    clipPath(path) {
        drawRect(
            color = highlightColor,
            topLeft = Offset(0f, inset),
            size = Size(size.width, inset),
        )
    }
}.let { if (borderColor != null) it.border(borderWidth, borderColor, shape) else it }

@Composable
fun ScreenTitle(text: String, modifier: Modifier = Modifier, subtitle: String? = null) {
    val tokens = AgentFlowTokens.colors
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        Text(
            text = text,
            style = MaterialTheme.typography.displaySmall,
            color = tokens.fg,
        )
        if (subtitle != null) {
            Text(subtitle, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        }
    }
}

internal fun backHeaderMinHeight(screenWidthDp: Int, screenHeightDp: Int): Dp =
    if (screenHeightDp <= 760 && screenWidthDp <= 760) 62.dp else 74.dp

@Composable
fun LayerHeader(
    title: String,
    closeLabel: String,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
    onBack: (() -> Unit)? = null,
    action: (@Composable () -> Unit)? = null,
) {
    val config = LocalConfiguration.current
    Row(
        modifier = modifier.fillMaxWidth().heightIn(min = backHeaderMinHeight(config.screenWidthDp, config.screenHeightDp)),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (onBack == null) {
            ScreenTitle(title, Modifier.weight(1f))
        } else {
            BackHeader(onBack, modifier = Modifier.weight(1f), label = title)
        }
        action?.invoke()
        IconButton(onClick = onClose, modifier = Modifier.size(AgentFlowComponentSize.controlMd)) {
            Icon(DsIcons.Close, contentDescription = closeLabel, tint = AgentFlowTokens.colors.fg)
        }
    }
}

@Composable
fun BackHeader(
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    label: String = "뒤로",
    trailing: (@Composable () -> Unit)? = null,
    title: String? = null,
    subtitle: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    val config = LocalConfiguration.current
    val headerMinHeight = backHeaderMinHeight(config.screenWidthDp, config.screenHeightDp)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = headerMinHeight),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(
            modifier = Modifier
                .heightIn(min = AgentFlowComponentSize.controlMd)
                .clickable(role = Role.Button, onClick = onBack)
                .padding(end = AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        ) {
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .clip(CircleShape)
                    .background(tokens.s1, CircleShape)
                    .border(AgentFlowBorder.hairline, tokens.line, CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    DsIcons.Back,
                    contentDescription = if (title != null) label else null,
                    tint = tokens.fg2,
                    modifier = Modifier.size(22.dp),
                )
            }
            if (title == null) {
                Text(label, style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
            }
        }
        if (title != null) {
            Column(
                modifier = Modifier.weight(1f),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.headlineSmall,
                    color = tokens.fg,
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
        }
        if (trailing != null) {
            trailing()
        } else if (title != null) {
            Spacer(modifier = Modifier.width(AgentFlowLegacySpacing.dp56))
        }
    }
}

/** Quiet text button in a header (모두 읽음). 48dp hit area. */
@Composable
fun TextAction(label: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s2u),
        contentAlignment = Alignment.Center,
    ) { Text(label, style = MaterialTheme.typography.labelLarge, color = AgentFlowTokens.colors.accent) }
}

@Composable
fun SectionLabel(text: String, modifier: Modifier = Modifier) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelLarge,
        color = AgentFlowTokens.colors.fg3,
        modifier = modifier.padding(top = AgentFlowSpacing.s2u),
    )
}

@Composable
fun DsCard(
    modifier: Modifier = Modifier,
    onClick: (() -> Unit)? = null,
    selected: Boolean = false,
    contentPadding: Int = 14,
    borderColorOverride: Color? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.xl)
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scaleState = animateFloatAsState(
        targetValue = if (onClick != null && pressed) AgentFlowMotion.PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "card-press-scale",
    )
    val elevationState = animateDpAsState(
        targetValue = when {
            onClick != null && pressed -> 1.dp
            selected -> 4.dp
            else -> 1.dp
        },
        animationSpec = AgentFlowMotion.springSpec(),
        label = "card-elevation",
    )
    val bgColor = if (selected) tokens.s2 else tokens.s1
    val highlight = if (selected) tokens.hl2 else tokens.hl
    val borderColor = borderColorOverride ?: if (selected) tokens.accent.copy(alpha = 0.55f) else tokens.line
    val shadowColor = if (tokens.isDark) Color.Black.copy(alpha = 0.45f) else tokens.fg.copy(alpha = 0.08f)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .graphicsLayer {
                val scale = scaleState.value
                scaleX = scale
                scaleY = scale
                shadowElevation = elevationState.value.toPx()
                this.shape = shape
                clip = false
                ambientShadowColor = shadowColor
                spotShadowColor = shadowColor
            }
            .clip(shape)
            .background(bgColor, shape)
            .innerTopHighlight(highlightColor = highlight, shape = shape, borderColor = borderColor)
            .let { base ->
                if (onClick != null) {
                    base.clickable(
                        interactionSource = interactionSource,
                        indication = null,
                        role = Role.Button,
                        onClick = onClick,
                    )
                } else {
                    base
                }
            }
            .padding(contentPadding.dp),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        content = content,
    )
}

@Composable
fun EmptyStateCard(
    title: String,
    body: String,
    modifier: Modifier = Modifier,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
    secondaryActionLabel: String? = null,
    onSecondaryAction: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(modifier = modifier, contentPadding = 18) {
        Text(title, style = MaterialTheme.typography.headlineSmall, color = tokens.fg)
        Text(body, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        if (actionLabel != null && onAction != null) {
            PrimaryActionButton(
                label = actionLabel,
                onClick = onAction,
                modifier = Modifier.fillMaxWidth().padding(top = AgentFlowSpacing.s1_5u),
            )
        }
        if (secondaryActionLabel != null && onSecondaryAction != null) {
            SecondaryActionButton(
                label = secondaryActionLabel,
                onClick = onSecondaryAction,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

enum class NoticeTone { DANGER, WARN, INFO }

@Composable
fun NoticeBox(
    title: String,
    body: String,
    modifier: Modifier = Modifier,
    tone: NoticeTone = NoticeTone.INFO,
    icon: ImageVector? = null,
    emphasized: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val color = when (tone) {
        NoticeTone.DANGER -> tokens.failed
        NoticeTone.WARN -> tokens.needs
        NoticeTone.INFO -> tokens.fg2
    }
    val shape = RoundedCornerShape(AgentFlowRadius.xl)
    val fillAlpha = when (tone) {
        NoticeTone.DANGER -> 0.11f
        NoticeTone.WARN -> 0.10f
        NoticeTone.INFO -> if (emphasized) 0.05f else 0f
    }
    val resolvedIcon = icon ?: when (tone) {
        NoticeTone.DANGER, NoticeTone.WARN -> DsIcons.Warning
        NoticeTone.INFO -> DsIcons.Info
    }
    val borderModifier = if (tone == NoticeTone.INFO && !emphasized) {
        Modifier.drawBehind {
            drawRoundRect(
                color = tokens.fg.copy(alpha = 0.26f),
                cornerRadius = CornerRadius(AgentFlowRadius.xl.toPx(), AgentFlowRadius.xl.toPx()),
                style = Stroke(width = 1.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(10f, 8f), 0f)),
            )
        }
    } else {
        Modifier.border(
            AgentFlowBorder.hairline,
            when (tone) {
                NoticeTone.DANGER -> tokens.failed.copy(alpha = 0.32f)
                NoticeTone.WARN -> tokens.needs.copy(alpha = 0.32f)
                NoticeTone.INFO -> tokens.line2
            },
            shape,
        )
    }
    val resolvedTint = when (tone) {
        NoticeTone.DANGER -> tokens.accessibleToneTextColor(StatusTone.FAILED)
        NoticeTone.WARN -> tokens.accessibleToneTextColor(StatusTone.NEEDS)
        NoticeTone.INFO -> tokens.fg2
    }
    Row(
        modifier = modifier
            .fillMaxWidth()
            .background(color.copy(alpha = fillAlpha), shape)
            .then(borderModifier)
            .padding(AgentFlowSpacing.s3_5u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        Icon(resolvedIcon, null, tint = resolvedTint, modifier = Modifier.size(22.dp))
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u), modifier = Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            if (body.isNotBlank()) Text(body, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        }
    }
}

internal fun TextStyle.breakingAtWords(): TextStyle =
    copy(lineBreak = LineBreak.Heading, localeList = LocaleList("ko-KR"))

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun KeyValueRow(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
    labelWidth: Int = 92,
    wrapValue: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    val labelText: @Composable () -> Unit = {
        Text(
            label,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
            modifier = Modifier.widthIn(min = labelWidth.dp),
        )
    }
    val valueStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace)
    if (wrapValue) {
        FlowRow(
            modifier = modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            labelText()
            Text(value, style = valueStyle.breakingAtWords(), color = tokens.fg)
        }
    } else {
        Row(
            modifier = modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.Top,
        ) {
            labelText()
            Text(value, style = valueStyle, color = tokens.fg, modifier = Modifier.weight(1f))
        }
    }
}

@Composable
fun SettingsRow(
    title: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    subtitleMono: Boolean = false,
    leading: ImageVector? = null,
    locked: Boolean = false,
    onClick: (() -> Unit)? = null,
    compact: Boolean = false,
    trailing: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val typography = MaterialTheme.typography
    val titleStyle = if (compact) typography.labelLarge else typography.titleMedium
    val subtitleStyle = if (compact) typography.labelMedium.copy(fontWeight = FontWeight.Normal) else typography.bodyMedium
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 64.dp)
            .let { if (onClick != null && !locked) it.clickable(role = Role.Button, onClick = onClick) else it }
            .padding(vertical = AgentFlowSpacing.s2_5u),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3_5u),
    ) {
        if (leading != null) Icon(leading, null, tint = if (locked) tokens.fg4 else tokens.fg2, modifier = Modifier.size(22.dp))
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
            Text(title, style = titleStyle, color = if (locked) tokens.fg4 else tokens.fg)
            if (subtitle != null) {
                Text(
                    subtitle,
                    style = subtitleStyle.let { if (subtitleMono) it.copy(fontFamily = FontFamily.Monospace) else it },
                    color = tokens.fg3,
                )
            }
        }
        when {
            locked -> Icon(DsIcons.Lock, contentDescription = "데스크톱에서만 바꿀 수 있습니다", tint = tokens.fg4, modifier = Modifier.size(20.dp))
            trailing != null -> trailing()
            onClick != null -> Icon(DsIcons.Chevron, null, tint = tokens.fg3, modifier = Modifier.size(20.dp))
        }
    }
}

@Composable
fun SettingsActionRow(
    title: String,
    subtitle: String,
    actionLabel: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
) {
    val colors = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.sm)
    Column(modifier) {
        SettingsRow(title, subtitle = subtitle, onClick = onClick, compact = true) {
            Box(Modifier.heightIn(min = AgentFlowComponentSize.controlLg), contentAlignment = Alignment.Center) {
                Row(
                    Modifier
                        .widthIn(min = AgentFlowLegacySpacing.dp44)
                        .heightIn(min = AgentFlowLegacySpacing.dp44)
                        .background(colors.s1, shape)
                        .border(AgentFlowBorder.hairline, colors.line, shape)
                        .padding(horizontal = AgentFlowSpacing.s2_5u),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.CenterHorizontally),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (icon != null) Icon(icon, null, Modifier.size(AgentFlowComponentSize.iconMd), tint = colors.fg)
                    Text(
                        actionLabel,
                        style = MaterialTheme.typography.labelMedium.copy(
                            fontSize = AgentFlowLegacyTypeScale.size12_5,
                            fontWeight = FontWeight.SemiBold,
                        ),
                        color = colors.fg,
                    )
                }
            }
        }
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = colors.line)
    }
}

@Composable
fun StatusPill(text: String, tone: StatusTone, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    StatusPillInternal(
        text = text,
        containerTone = tokens.toneColor(tone),
        textColor = tokens.accessibleToneTextColor(tone),
        modifier = modifier,
    )
}

@Composable
fun StatusPill(text: String, color: Color, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    val matchedTone = StatusTone.entries.firstOrNull { tokens.toneColor(it) == color }
    StatusPillInternal(
        text = text,
        containerTone = color,
        textColor = if (matchedTone != null) tokens.accessibleToneTextColor(matchedTone) else color,
        modifier = modifier,
    )
}

@Composable
private fun StatusPillInternal(
    text: String,
    containerTone: Color,
    textColor: Color,
    modifier: Modifier = Modifier,
) {
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    Text(
        text,
        style = MaterialTheme.typography.labelLarge,
        color = textColor,
        modifier = modifier
            .background(containerTone.copy(alpha = AgentFlowOpacity.TINT_BG), pillShape)
            .border(AgentFlowBorder.hairline, containerTone.copy(alpha = AgentFlowOpacity.TINT_BORDER), pillShape)
            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s1u),
    )
}

@Composable
fun DsSwitch(
    checked: Boolean,
    onCheckedChange: ((Boolean) -> Unit)?,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    Switch(
        checked = checked,
        onCheckedChange = onCheckedChange,
        modifier = modifier,
        enabled = enabled,
        colors = SwitchDefaults.colors(
            checkedThumbColor = tokens.actionInk,
            checkedTrackColor = tokens.action,
            checkedBorderColor = tokens.action,
            uncheckedThumbColor = tokens.fg,
            uncheckedTrackColor = tokens.s3,
            uncheckedBorderColor = tokens.line2,
        ),
    )
}

@Composable
fun CollapsibleDiagnosticsCard(
    entries: List<AuthorityEntry>,
    modifier: Modifier = Modifier,
    title: String = "문제 해결 정보",
    subtitle: String = "기술 식별자·원문 영수증 보기",
    footer: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    var expanded by rememberSaveable(title) { mutableStateOf(false) }
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(tokens.sunk, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = AgentFlowComponentSize.controlMd)
                .clickable(role = Role.Button) { expanded = !expanded }
                .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                Text(title, style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
                Text(subtitle, style = MaterialTheme.typography.labelMedium, color = tokens.fg4)
            }
            Icon(
                if (expanded) DsIcons.ChevronDown else DsIcons.Chevron,
                contentDescription = if (expanded) "문제 해결 정보 접기" else "문제 해결 정보 펼치기",
                tint = tokens.fg3,
                modifier = Modifier.size(18.dp),
            )
        }
        if (expanded) {
            HorizontalDivider(thickness = 1.dp, color = tokens.line)
            Column(
                modifier = Modifier.padding(AgentFlowSpacing.s3_5u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                entries.forEach { entry ->
                    KeyValueRow(label = entry.label, value = entry.value, labelWidth = 104)
                }
                footer?.invoke()
            }
        }
    }
}

@Composable
fun HeaderActionButton(
    icon: ImageVector,
    label: String?,
    onClick: () -> Unit,
    contentDescription: String,
    modifier: Modifier = Modifier,
    tint: Color = AgentFlowTokens.colors.fg,
    container: Color = AgentFlowTokens.colors.s2,
    border: Color = AgentFlowTokens.colors.line2,
) {
    val tokens = AgentFlowTokens.colors
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    val horizontalPadding = if (label != null) AgentFlowSpacing.s3_5u else AgentFlowLegacySpacing.dp13
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scaleState = animateFloatAsState(
        targetValue = if (pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "header-action-scale",
    )
    Row(
        modifier = modifier
            .graphicsLayer {
                val scale = scaleState.value
                scaleX = scale
                scaleY = scale
            }
            .heightIn(min = AgentFlowSpacing.s8u)
            .clip(pillShape)
            .background(container, pillShape)
            .innerTopHighlight(highlightColor = tokens.hl, shape = pillShape, borderColor = border)
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            )
            .padding(horizontal = horizontalPadding),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Icon(icon, contentDescription = contentDescription, tint = tint, modifier = Modifier.size(18.dp))
        if (label != null) {
            Text(
                label,
                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Bold),
                color = tint,
            )
        }
    }
}

@Composable
fun AgentFlowStartCard(
    label: String,
    icon: ImageVector,
    iconBackground: Color,
    iconTint: Color,
    trailingIcon: ImageVector,
    actionLabel: String,
    stacked: Boolean,
    modifier: Modifier = Modifier,
    supportingText: String? = null,
    onClick: () -> Unit,
) {
    val colors = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    val title: @Composable (Modifier) -> Unit = { placement ->
        Column(placement) {
            Text(
                text = label,
                style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Bold, lineHeight = AgentFlowLegacyTypeScale.lh22),
                color = colors.fg,
            )
            if (!supportingText.isNullOrBlank()) {
                Text(
                    text = supportingText,
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.fg3,
                    maxLines = 2,
                    overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                )
            }
        }
    }
    Column(
        modifier = modifier.fillMaxWidth()
            .heightIn(min = if (supportingText.isNullOrBlank()) AgentFlowStartMetrics.cardMinHeight(stacked) else maxOf(AgentFlowSpacing.s9u, AgentFlowComponentSize.controlLg))
            .clip(shape)
            .background(if (supportingText.isNullOrBlank()) colors.mobileSurface else colors.s2, shape)
            .border(AgentFlowBorder.hairline, colors.line, shape)
            .clickable(role = Role.Button, onClickLabel = actionLabel, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowStartMetrics.cardPadding),
        verticalArrangement = Arrangement.spacedBy(AgentFlowStartMetrics.rowGap),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier.size(AgentFlowComponentSize.avatarMd)
                    .background(iconBackground, RoundedCornerShape(AgentFlowRadius.md)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(icon, null, Modifier.size(AgentFlowComponentSize.iconLg), tint = iconTint)
            }
            if (stacked) Spacer(Modifier.weight(1f)) else title(Modifier.weight(1f))
            Icon(trailingIcon, null, Modifier.size(AgentFlowComponentSize.iconLg), tint = colors.fg3)
        }
        if (stacked) title(Modifier)
    }
}

@Immutable
data class TabSpec(val label: String, val icon: ImageVector, val badgeCount: Int = 0, val badgeDescription: String? = null)

@Composable
fun AgentFlowTabBar(
    tabs: List<TabSpec>,
    selectedIndex: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
    visible: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val density = LocalDensity.current
    val imeVisible = WindowInsets.ime.getBottom(density) > 0
    val edges = WindowInsets.navigationBars.union(WindowInsets.displayCutout)
    val showDock = visible && !imeVisible

    AnimatedVisibility(
        visible = showDock,
        enter = fadeIn(tween(150)) + expandVertically(expandFrom = Alignment.Bottom),
        exit = fadeOut(tween(100)) + shrinkVertically(shrinkTowards = Alignment.Bottom),
        modifier = modifier.fillMaxWidth(),
    ) {
        val capsuleShape = RoundedCornerShape(AgentFlowRadius.dock)
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .windowInsetsPadding(edges.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Bottom))
                .padding(
                    start = AgentFlowDockMetrics.horizontalInset,
                    end = AgentFlowDockMetrics.horizontalInset,
                    top = 0.dp,
                    bottom = AgentFlowDockMetrics.bottomGap,
                ),
            contentAlignment = Alignment.Center,
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(capsuleShape)
                    .background(tokens.s2, capsuleShape)
                    .border(AgentFlowBorder.hairline, tokens.line, capsuleShape)
                    .padding(AgentFlowDockMetrics.capsulePadding),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowDockMetrics.tabGap),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                tabs.forEachIndexed { index, tab ->
                    FloatingDockTabItem(
                        tab = tab,
                        selected = index == selectedIndex,
                        onClick = { onSelect(index) },
                        modifier = Modifier.weight(1f),
                    )
                }
            }
        }
    }
}

@Composable
private fun FloatingDockTabItem(
    tab: TabSpec,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val itemShape = RoundedCornerShape(AgentFlowRadius.dockTab)
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "dock-tab-scale",
    )
    val contentColor = if (selected) tokens.accentTintInk else tokens.fg3
    val indicatorColor = if (selected) tokens.accentTint else Color.Transparent

    Column(
        modifier = modifier
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .heightIn(min = AgentFlowDockMetrics.tabMinHeight)
            .clip(itemShape)
            .background(indicatorColor, itemShape)
            .border(AgentFlowBorder.hairline, if (selected) contentColor else Color.Transparent, itemShape)
            .semantics {
                this.selected = selected
                if (tab.badgeCount > 0) stateDescription = tab.badgeDescription ?: "${tab.badgeCount}건"
            }
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Tab,
                onClick = onClick,
            )
            .padding(horizontal = AgentFlowSpacing.s1u, vertical = AgentFlowSpacing.s1u),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(AgentFlowDockMetrics.tabGap, Alignment.CenterVertically),
    ) {
        AgentFlowTabIcon(tab, contentColor = contentColor)
        Text(
            text = tab.label,
            style = MaterialTheme.typography.labelMedium.copy(
                fontSize = AgentFlowDockMetrics.labelSize,
                lineHeight = AgentFlowDockMetrics.labelHeight,
                fontWeight = if (selected) FontWeight.Bold else FontWeight.SemiBold,
            ),
            color = contentColor,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
fun AgentFlowTabIcon(
    tab: TabSpec,
    modifier: Modifier = Modifier,
    contentColor: Color = LocalContentColor.current,
) {
    val tokens = AgentFlowTokens.colors
    if (tab.badgeCount > 0) {
        BadgedBox(
            modifier = modifier,
            badge = {
                Badge(
                    modifier = Modifier.clearAndSetSemantics {},
                    containerColor = tokens.needs,
                    contentColor = tokens.emberInk,
                ) {
                    Text(
                        text = if (tab.badgeCount > 99) "99+" else tab.badgeCount.toString(),
                        style = MaterialTheme.typography.labelSmall,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            },
        ) {
            Icon(tab.icon, contentDescription = null, tint = contentColor, modifier = Modifier.size(AgentFlowComponentSize.iconLg))
        }
    } else {
        Icon(tab.icon, contentDescription = null, tint = contentColor, modifier = modifier.size(AgentFlowComponentSize.iconLg))
    }
}

enum class SnackbarTone { SUCCESS, ERROR, INFO }

class AgentFlowSnackbarVisuals(
    override val message: String,
    val tone: SnackbarTone = SnackbarTone.SUCCESS,
    override val actionLabel: String? = null,
    override val withDismissAction: Boolean = false,
    override val duration: SnackbarDuration = SnackbarDuration.Short,
) : SnackbarVisuals

suspend fun SnackbarHostState.showAgentFlowSnackbar(
    message: String,
    tone: SnackbarTone = inferSnackbarTone(message),
    actionLabel: String? = null,
    duration: SnackbarDuration = SnackbarDuration.Short,
): SnackbarResult = showSnackbar(
    AgentFlowSnackbarVisuals(
        message = message,
        tone = tone,
        actionLabel = actionLabel,
        duration = duration,
    ),
)

fun SnackbarHostState.dismissTransientSuccessSnackbar(): Boolean {
    val current = currentSnackbarData ?: return false
    val visuals = current.visuals as? AgentFlowSnackbarVisuals ?: return false
    if (visuals.tone != SnackbarTone.SUCCESS || visuals.actionLabel != null) {
        return false
    }
    current.dismiss()
    return true
}

fun inferSnackbarTone(message: String): SnackbarTone {
    val normalized = message.trim()
    val errorKeywords = listOf(
        "잘못된",
        "실패",
        "오류",
        "거부",
        "못했습니다",
        "할 수 없습니다",
        "불가",
        "만료",
        "차단",
        "금지",
        "찾을 수 없습니다",
        "유효하지 않",
        "HTTP 4",
        "HTTP 5",
    )
    return if (errorKeywords.any { normalized.contains(it, ignoreCase = true) }) {
        SnackbarTone.ERROR
    } else {
        SnackbarTone.SUCCESS
    }
}

@Composable
fun AgentFlowSnackbar(data: SnackbarData) {
    val tone = (data.visuals as? AgentFlowSnackbarVisuals)?.tone ?: inferSnackbarTone(data.visuals.message)
    SnackbarSurface(
        message = data.visuals.message,
        actionLabel = data.visuals.actionLabel,
        onAction = { data.performAction() },
        tone = tone,
    )
}

@Composable
fun SnackbarSurface(
    message: String,
    actionLabel: String?,
    onAction: () -> Unit,
    modifier: Modifier = Modifier,
    tone: SnackbarTone = SnackbarTone.SUCCESS,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    val containerColor = when (tone) {
        SnackbarTone.SUCCESS -> tokens.action
        SnackbarTone.ERROR -> tokens.s3
        SnackbarTone.INFO -> tokens.s3
    }
    val contentColor = when (tone) {
        SnackbarTone.SUCCESS -> tokens.actionInk
        SnackbarTone.ERROR -> tokens.fg
        SnackbarTone.INFO -> tokens.fg
    }
    val iconVector = when (tone) {
        SnackbarTone.SUCCESS -> DsIcons.Check
        SnackbarTone.ERROR -> DsIcons.Warning
        SnackbarTone.INFO -> DsIcons.Info
    }
    val iconTint = when (tone) {
        SnackbarTone.SUCCESS -> tokens.actionInk
        SnackbarTone.ERROR -> tokens.failed
        SnackbarTone.INFO -> tokens.fg2
    }
    val borderColor = when (tone) {
        SnackbarTone.SUCCESS -> null
        SnackbarTone.ERROR -> tokens.failed.copy(alpha = 0.48f)
        SnackbarTone.INFO -> tokens.line2
    }
    val shadowColor = if (tokens.isDark) Color.Black.copy(alpha = 0.50f) else tokens.fg.copy(alpha = 0.12f)
    Row(
        modifier = modifier
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u)
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .shadow(elevation = 8.dp, shape = shape, ambientColor = shadowColor, spotColor = shadowColor)
            .clip(shape)
            .background(containerColor, shape)
            .let { base ->
                if (borderColor != null) {
                    base.innerTopHighlight(highlightColor = tokens.hl2, shape = shape, borderColor = borderColor)
                } else {
                    base
                }
            }
            .padding(
                start = AgentFlowSpacing.s4u,
                end = if (actionLabel != null) AgentFlowSpacing.s1u else AgentFlowSpacing.s4u,
                top = AgentFlowSpacing.s2_5u,
                bottom = AgentFlowSpacing.s2_5u,
            ),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            modifier = Modifier.weight(1f),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(iconVector, contentDescription = null, tint = iconTint, modifier = Modifier.size(20.dp))
            Text(message, style = MaterialTheme.typography.bodyMedium, color = contentColor)
        }
        if (actionLabel != null) {
            Box(
                modifier = Modifier
                    .heightIn(min = AgentFlowComponentSize.controlMd)
                    .clickable(role = Role.Button, onClick = onAction)
                    .padding(horizontal = AgentFlowSpacing.s3u),
                contentAlignment = Alignment.Center,
            ) { Text(actionLabel, style = MaterialTheme.typography.titleMedium, color = contentColor) }
        }
    }
}
