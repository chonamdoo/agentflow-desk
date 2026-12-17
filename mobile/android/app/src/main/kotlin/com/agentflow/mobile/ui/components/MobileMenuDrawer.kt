package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.BrandLogo
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale
import com.agentflow.mobile.core.model.LimitWindowRow
import com.agentflow.mobile.navigation.MobileShortcut

@Composable
internal fun MobileMenuDrawer(
    onDismiss: () -> Unit,
    onSettings: () -> Unit,
    onSearch: () -> Unit,
    onNewChat: () -> Unit,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = AgentFlowTokens.colors
    val actions = LocalMobileMenu.current
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        val drawer = rememberDrawerState(DrawerValue.Open)
        val close = remember { FocusRequester() }
        var focused by remember { mutableStateOf(false) }
        LaunchedEffect(close) { close.requestFocus() }
        LaunchedEffect(drawer.currentValue) {
            if (drawer.isClosed) onDismiss()
        }
        ModalNavigationDrawer(
            drawerState = drawer,
            scrimColor = Color.Transparent,
            drawerContent = {
                ModalDrawerSheet(
                    modifier = Modifier.padding(end = AgentFlowSpacing.s7u + AgentFlowSpacing.s2u)
                        .widthIn(max = AgentFlowComponentSize.controlMd * 7).fillMaxHeight().imePadding(),
                    drawerShape = RoundedCornerShape(topEnd = AgentFlowLegacySpacing.dp22, bottomEnd = AgentFlowLegacySpacing.dp22),
                    drawerContainerColor = if (colors.isDark) colors.tileBg else colors.bg,
                ) {
                    Column(Modifier.padding(horizontal = AgentFlowSpacing.s3u)) {
                        Row(
                            Modifier.fillMaxWidth().padding(start = AgentFlowLegacySpacing.dp9, top = AgentFlowSpacing.s2_5u, bottom = AgentFlowSpacing.s1_5u),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            BrandLogo(size = AgentFlowComponentSize.avatarMd)
                            Text(
                                "AgentFlow", Modifier.weight(1f), color = colors.fg,
                                style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.Bold, fontSize = AgentFlowTypeScale.h2Size),
                            )
                            IconButton(
                                onClick = onDismiss,
                                modifier = Modifier.focusRequester(close).onFocusChanged { focused = it.isFocused }
                                    .then(if (focused) Modifier.border(AgentFlowBorder.focus, colors.ring, RoundedCornerShape(AgentFlowRadius.md)) else Modifier),
                            ) { Icon(DsIcons.Close, "메뉴 닫기", Modifier.size(AgentFlowLegacySpacing.dp21), tint = colors.fg) }
                        }
                        Column(
                            Modifier.weight(1f).verticalScroll(rememberScrollState())
                                .padding(top = AgentFlowSpacing.s1_5u, bottom = AgentFlowSpacing.s3_5u),
                        ) {
                            val surface = Modifier.clip(RoundedCornerShape(AgentFlowRadius.md)).background(colors.navigationSelection)
                            Row(
                                Modifier.fillMaxWidth().padding(bottom = AgentFlowSpacing.s3u),
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Row(
                                    Modifier.weight(1f).then(surface).heightIn(min = AgentFlowComponentSize.controlMd)
                                        .clickable(role = Role.Button, onClick = onNewChat)
                                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp13),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Icon(DsIcons.DrawerCompose, null, Modifier.size(AgentFlowLegacySpacing.dp21), tint = colors.accentTintInk)
                                    Text(MobileShortcut.CHAT.label, color = colors.accentTintInk, fontWeight = FontWeight.SemiBold, fontSize = AgentFlowTypeScale.titleSize)
                                }
                                IconButton(onClick = onSearch, modifier = surface.size(AgentFlowComponentSize.controlMd)) {
                                    Icon(DsIcons.DrawerSearch, "전체 검색", Modifier.size(AgentFlowLegacySpacing.dp21), tint = colors.accentTintInk)
                                }
                            }
                            content()
                        }
                        HorizontalDivider(color = colors.line)
                        MobileActionRow("설정", DsIcons.DrawerSettings, showChevron = true, onClick = onSettings)
                        if (actions != null) SubscriptionLinks(actions, onDismiss)
                    }
                }
            },
        ) {}
    }
}

internal fun remainingLimit(window: LimitWindowRow): Int? =
    window.usedPercent?.takeIf { !window.stale && it in 0..100 }?.let { 100 - it }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SubscriptionLinks(actions: MobileMenuActions, dismiss: () -> Unit) {
    val colors = AgentFlowTokens.colors
    var limits by remember(actions.host) { mutableStateOf<List<LimitWindowRow>>(emptyList()) }
    var selected by remember(actions.host) { mutableStateOf<String?>(null) }
    LaunchedEffect(actions.host) {
        if (actions.host != null) limits = actions.readLimits().getOrDefault(emptyList())
    }
    val services = limits.groupBy { it.key.substringBefore(':') }.filterKeys { it.isNotBlank() }
    val report = { dismiss(); actions.onUsage() }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).horizontalScroll(rememberScrollState())) {
            services.forEach { (id, rows) ->
                val name = formatProviderDisplayName(id)
                val current = rows.firstOrNull { remainingLimit(it) != null }
                val remaining = current?.let(::remainingLimit)
                val description = if (remaining == null) "$name 한도 미확인" else "$name · ${current.label} · $remaining% 남음"
                IconButton(onClick = { selected = id }, modifier = Modifier.semantics { contentDescription = description }) {
                    Box(contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(
                            progress = { (remaining ?: 0) / 100f },
                            modifier = Modifier.size(AgentFlowComponentSize.avatarMd),
                            color = colors.ring,
                            trackColor = colors.line2,
                            strokeWidth = AgentFlowBorder.thick,
                        )
                        Text(name.take(1), style = MaterialTheme.typography.labelLarge, color = colors.fg)
                    }
                }
            }
        }
        TextButton(onClick = report) {
            if (services.isEmpty()) Icon(DsIcons.DrawerUsage, null, Modifier.size(AgentFlowComponentSize.iconLg), tint = colors.fg2)
            Text("내 사용량", Modifier.padding(horizontal = AgentFlowSpacing.s1u), color = colors.fg2)
            Icon(DsIcons.Chevron, null, Modifier.size(AgentFlowComponentSize.iconMd), tint = colors.fg2)
        }
    }
    val provider = selected ?: return
    AgentFlowModalBottomSheet(onDismissRequest = { selected = null }) {
        Column(
            Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(AgentFlowSpacing.s4u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            SheetHeaderBar(formatProviderDisplayName(provider)) { selected = null }
            services[provider].orEmpty().forEach { window ->
                Text(window.label, color = colors.fg)
                Text(remainingLimit(window)?.let { "$it% 남음" } ?: if (window.stale) "이전 관측값" else "한도 미확인", color = colors.fg2)
            }
            MobileActionRow("전체 사용량 리포트", DsIcons.Gauge, onClick = report)
        }
    }
}
