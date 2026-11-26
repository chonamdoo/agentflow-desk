package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.SnackbarData
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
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
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(
            text = text,
            style = MaterialTheme.typography.displaySmall.copy(fontSize = 30.sp, lineHeight = 36.sp, fontWeight = FontWeight.ExtraBold),
            color = tokens.fg,
        )
        if (subtitle != null) {
            Text(subtitle, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        }
    }
}

/** Top row of a pushed screen: a 48dp back target with its label, and an optional trailing slot. */
@Composable
fun BackHeader(
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    label: String = "뒤로",
    trailing: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier.fillMaxWidth().heightIn(min = 48.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(
            modifier = Modifier
                .heightIn(min = 48.dp)
                .clickable(role = Role.Button, onClick = onBack)
                .padding(end = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(DsIcons.Back, contentDescription = null, tint = tokens.fg2, modifier = Modifier.size(22.dp))
            Text(label, style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
        }
        trailing?.invoke()
    }
}

/** Quiet text button in a header (모두 읽음). 48dp hit area. */
@Composable
fun TextAction(label: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .heightIn(min = 48.dp)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 8.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, style = MaterialTheme.typography.titleMedium, color = AgentFlowTokens.colors.fg) }
}

@Composable
fun SectionLabel(text: String, modifier: Modifier = Modifier) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelLarge,
        color = AgentFlowTokens.colors.fg3,
        modifier = modifier.padding(top = 8.dp),
    )
}

@Composable
fun DsCard(
    modifier: Modifier = Modifier,
    onClick: (() -> Unit)? = null,
    selected: Boolean = false,
    contentPadding: Int = 14,
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    val bgColor = if (selected) tokens.s2 else tokens.s1
    val highlight = if (selected) tokens.hl2 else tokens.hl
    val borderColor = if (selected) tokens.fg.copy(alpha = 0.30f) else tokens.line
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(bgColor, shape)
            .innerTopHighlight(highlightColor = highlight, shape = shape, borderColor = borderColor)
            .let { if (onClick != null) it.clickable(role = Role.Button, onClick = onClick) else it }
            .padding(contentPadding.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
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
                modifier = Modifier.fillMaxWidth().padding(top = 6.dp),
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
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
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
                cornerRadius = CornerRadius(AgentFlowRadius.lg.toPx(), AgentFlowRadius.lg.toPx()),
                style = Stroke(width = 1.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(10f, 8f), 0f)),
            )
        }
    } else {
        Modifier.border(
            1.dp,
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
            .padding(14.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(resolvedIcon, null, tint = resolvedTint, modifier = Modifier.size(22.dp))
        Column(verticalArrangement = Arrangement.spacedBy(2.dp), modifier = Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            if (body.isNotBlank()) Text(body, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        }
    }
}

@Composable
fun KeyValueRow(label: String, value: String, modifier: Modifier = Modifier, labelWidth: Int = 92) {
    val tokens = AgentFlowTokens.colors
    Row(modifier = modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(
            label,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
            modifier = Modifier.widthIn(min = labelWidth.dp),
        )
        Text(
            value,
            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
            color = tokens.fg,
            modifier = Modifier.weight(1f),
        )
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
    trailing: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 64.dp)
            .let { if (onClick != null && !locked) it.clickable(role = Role.Button, onClick = onClick) else it }
            .padding(vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        if (leading != null) Icon(leading, null, tint = if (locked) tokens.fg4 else tokens.fg2, modifier = Modifier.size(22.dp))
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium, color = if (locked) tokens.fg4 else tokens.fg)
            if (subtitle != null) {
                Text(
                    subtitle,
                    style = MaterialTheme.typography.bodyMedium.let { if (subtitleMono) it.copy(fontFamily = FontFamily.Monospace) else it },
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
            .background(containerTone.copy(alpha = 0.15f), pillShape)
            .border(1.dp, containerTone.copy(alpha = 0.30f), pillShape)
            .padding(horizontal = 10.dp, vertical = 4.dp),
    )
}

@Composable
fun DsSwitch(checked: Boolean, onCheckedChange: ((Boolean) -> Unit)?, enabled: Boolean = true) {
    val tokens = AgentFlowTokens.colors
    Switch(
        checked = checked,
        onCheckedChange = onCheckedChange,
        enabled = enabled,
        colors = SwitchDefaults.colors(
            checkedThumbColor = tokens.actionInk,
            checkedTrackColor = tokens.action,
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
    title: String = "진단",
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
            .border(1.dp, tokens.line, shape),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clickable(role = Role.Button) { expanded = !expanded }
                .padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(title, style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
                Text(subtitle, style = MaterialTheme.typography.labelMedium, color = tokens.fg4)
            }
            Icon(
                if (expanded) DsIcons.ChevronDown else DsIcons.Chevron,
                contentDescription = if (expanded) "진단 접기" else "진단 펼치기",
                tint = tokens.fg3,
                modifier = Modifier.size(18.dp),
            )
        }
        if (expanded) {
            HorizontalDivider(thickness = 1.dp, color = tokens.line)
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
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
    val horizontalPadding = if (label != null) 14.dp else 13.dp
    Row(
        modifier = modifier
            .heightIn(min = 44.dp)
            .clip(pillShape)
            .background(container, pillShape)
            .innerTopHighlight(highlightColor = tokens.hl, shape = pillShape, borderColor = border)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = horizontalPadding),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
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

data class TabSpec(val label: String, val icon: ImageVector, val badgeCount: Int = 0)

@Composable
fun AgentFlowTabBar(
    tabs: List<TabSpec>,
    selectedIndex: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Column(modifier = modifier) {
        HorizontalDivider(thickness = 1.dp, color = tokens.line)
        NavigationBar(containerColor = tokens.s1, contentColor = tokens.fg) {
            tabs.forEachIndexed { index, tab ->
                NavigationBarItem(
                    selected = index == selectedIndex,
                    onClick = { onSelect(index) },
                    icon = {
                        if (tab.badgeCount > 0) {
                            BadgedBox(
                                badge = {
                                    Badge(
                                        containerColor = tokens.needs,
                                        contentColor = tokens.emberInk,
                                    ) {
                                        Text(
                                            text = if (tab.badgeCount > 99) "99+" else tab.badgeCount.toString(),
                                            style = MaterialTheme.typography.labelSmall,
                                        )
                                    }
                                },
                            ) {
                                Icon(tab.icon, contentDescription = null, modifier = Modifier.size(24.dp))
                            }
                        } else {
                            Icon(tab.icon, contentDescription = null, modifier = Modifier.size(24.dp))
                        }
                    },
                    label = { Text(tab.label, style = MaterialTheme.typography.labelMedium) },
                    colors = NavigationBarItemDefaults.colors(
                        selectedIconColor = tokens.fg,
                        selectedTextColor = tokens.fg,
                        unselectedIconColor = tokens.fg4,
                        unselectedTextColor = tokens.fg3,
                        indicatorColor = tokens.fg.copy(alpha = 0.13f),
                    ),
                )
            }
        }
    }
}

/** Snackbar drawn on the action colour, with the receipt check and an optional action such as 취소. */
@Composable
fun AgentFlowSnackbar(data: SnackbarData) {
    SnackbarSurface(message = data.visuals.message, actionLabel = data.visuals.actionLabel, onAction = { data.performAction() })
}

/** The snackbar itself, also used by the 버튼·결과 코드 reference screen. */
@Composable
fun SnackbarSurface(message: String, actionLabel: String?, onAction: () -> Unit, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Row(
        modifier = modifier
            .padding(horizontal = 16.dp, vertical = 8.dp)
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .background(tokens.action, shape)
            .padding(start = 16.dp, end = if (actionLabel != null) 4.dp else 16.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(DsIcons.Check, null, tint = tokens.actionInk, modifier = Modifier.size(20.dp))
            Text(message, style = MaterialTheme.typography.bodyMedium, color = tokens.actionInk)
        }
        if (actionLabel != null) {
            Box(
                modifier = Modifier
                    .heightIn(min = 48.dp)
                    .clickable(role = Role.Button, onClick = onAction)
                    .padding(horizontal = 12.dp),
                contentAlignment = Alignment.Center,
            ) { Text(actionLabel, style = MaterialTheme.typography.titleMedium, color = tokens.actionInk) }
        }
    }
}
