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
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarData
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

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
    contentPadding: Int = 14,
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(16.dp)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(tokens.s1, shape)
            .border(1.dp, tokens.line2, shape)
            .let { if (onClick != null) it.clickable(role = Role.Button, onClick = onClick) else it }
            .padding(contentPadding.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
        content = content,
    )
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
    val shape = RoundedCornerShape(14.dp)
    val resolvedIcon = icon ?: when (tone) {
        NoticeTone.DANGER, NoticeTone.WARN -> DsIcons.Warning
        NoticeTone.INFO -> DsIcons.Info
    }
    Row(
        modifier = modifier
            .fillMaxWidth()
            .background(color.copy(alpha = if (tone == NoticeTone.INFO) 0.06f else 0.10f), shape)
            .border(1.dp, color.copy(alpha = if (emphasized) 0.5f else 0.2f), shape)
            .padding(14.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(resolvedIcon, null, tint = color, modifier = Modifier.size(22.dp))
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
fun StatusPill(text: String, color: Color, modifier: Modifier = Modifier) {
    Text(
        text,
        style = MaterialTheme.typography.labelLarge,
        color = color,
        modifier = modifier
            .background(color.copy(alpha = 0.14f), RoundedCornerShape(999.dp))
            .border(1.dp, color.copy(alpha = 0.35f), RoundedCornerShape(999.dp))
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
            checkedThumbColor = tokens.emberInk,
            checkedTrackColor = tokens.ember,
            uncheckedThumbColor = tokens.fg,
            uncheckedTrackColor = tokens.s3,
            uncheckedBorderColor = tokens.line2,
        ),
    )
}

/** Circle or pill header action (bell with unread count, stop). Hit area is at least 48dp. */
@Composable
fun HeaderActionButton(
    icon: ImageVector,
    label: String?,
    onClick: () -> Unit,
    contentDescription: String,
    modifier: Modifier = Modifier,
    tint: Color = AgentFlowTokens.colors.fg,
    container: Color = AgentFlowTokens.colors.s1,
    border: Color = AgentFlowTokens.colors.line2,
) {
    Row(
        modifier = modifier
            .heightIn(min = 48.dp)
            .background(container, RoundedCornerShape(999.dp))
            .border(1.dp, border, RoundedCornerShape(999.dp))
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(icon, contentDescription = contentDescription, tint = tint, modifier = Modifier.size(20.dp))
        if (label != null) Text(label, style = MaterialTheme.typography.titleMedium, color = tint)
    }
}

data class TabSpec(val label: String, val icon: ImageVector)

/** Bottom bar with exactly the Material active indicator behind the selected icon. */
@Composable
fun AgentFlowTabBar(
    tabs: List<TabSpec>,
    selectedIndex: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    NavigationBar(modifier = modifier, containerColor = tokens.s1, contentColor = tokens.fg) {
        tabs.forEachIndexed { index, tab ->
            NavigationBarItem(
                selected = index == selectedIndex,
                onClick = { onSelect(index) },
                icon = { Icon(tab.icon, contentDescription = null, modifier = Modifier.size(24.dp)) },
                label = { Text(tab.label, style = MaterialTheme.typography.labelMedium) },
                colors = NavigationBarItemDefaults.colors(
                    selectedIconColor = tokens.fg,
                    selectedTextColor = tokens.fg,
                    unselectedIconColor = tokens.fg3,
                    unselectedTextColor = tokens.fg3,
                    indicatorColor = tokens.s3,
                ),
            )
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
    Row(
        modifier = modifier
            .padding(horizontal = 16.dp, vertical = 8.dp)
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .background(tokens.action, RoundedCornerShape(14.dp))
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
