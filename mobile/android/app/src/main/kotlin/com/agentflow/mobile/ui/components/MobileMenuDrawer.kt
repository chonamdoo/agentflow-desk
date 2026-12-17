package com.agentflow.mobile.ui.components

import androidx.compose.foundation.border
import androidx.compose.foundation.focusable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.recalculateWindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.dropShadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDrawerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.LimitWindowRow

@Composable
internal fun MobileMenuDrawer(
    onDismiss: () -> Unit,
    onSettings: () -> Unit,
    title: @Composable () -> Unit,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = AgentFlowTokens.colors
    val actions = LocalMobileMenu.current
    ActivityDrawer(onDismiss) {
        val panel = remember { FocusRequester() }
        var focused by remember { mutableStateOf(false) }
        val metrics = AgentFlowDrawerMetrics
        BoxWithConstraints {
            val sheetBounds = Modifier.width(metrics.widthFor(maxWidth)).fillMaxHeight()
            Box(
                sheetBounds.graphicsLayer {
                    if (size.height > 0f) {
                        scaleY = 1f + 2f * metrics.panelShadow.radius.toPx() / size.height
                    }
                }.dropShadow(RectangleShape, metrics.panelShadow),
            )
            ModalDrawerSheet(
                modifier = sheetBounds.testTag("mobile-menu-sheet")
                    .focusRequester(panel).onFocusChanged { focused = it.isFocused }.focusable(),
                drawerShape = RectangleShape,
                drawerContainerColor = colors.menuBackground,
                windowInsets = WindowInsets(0),
            ) {
                Box(Modifier.fillMaxSize()) {
                    VerticalDivider(Modifier.align(Alignment.CenterEnd), color = colors.line)
                    val focusRing = if (focused && LocalInputModeManager.current.inputMode == InputMode.Keyboard) {
                        Modifier.border(AgentFlowBorder.focus, colors.ring)
                    } else Modifier
                    BoxWithConstraints(
                        Modifier.fillMaxSize().recalculateWindowInsets().windowInsetsPadding(WindowInsets.safeDrawing)
                            .then(focusRing).padding(end = AgentFlowBorder.hairline),
                    ) {
                        val compact = maxHeight < AgentFlowComponentSize.controlMd * 5
                        val close = remember { FocusRequester() }
                        LaunchedEffect(Unit) { if (!close.requestFocus()) panel.requestFocus() }
                        val footerInset = if (compact) metrics.footerInset - metrics.contentInset else metrics.footerInset
                        val footer: @Composable () -> Unit = {
                            HorizontalDivider(color = colors.line)
                            Column(Modifier.padding(horizontal = footerInset)) {
                                MobileActionRow("설정", DsIcons.Settings, forward = true, onClick = onSettings)
                                if (actions != null) SubscriptionLinks(actions, onDismiss)
                            }
                        }
                        Column {
                            Row(
                                Modifier.fillMaxWidth().padding(
                                    start = metrics.headerInset,
                                    end = metrics.contentInset,
                                    top = if (compact) AgentFlowSpacing.s0_5u else AgentFlowSpacing.s2_5u,
                                    bottom = if (compact) AgentFlowSpacing.s0_5u else AgentFlowSpacing.s3u,
                                ),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Box(Modifier.weight(1f)) { title() }
                                IconButton(onClick = onDismiss, modifier = Modifier.focusRequester(close)) {
                                    Icon(DsIcons.Close, "메뉴 닫기", tint = colors.fg)
                                }
                            }
                            Column(
                                Modifier.weight(1f).padding(horizontal = metrics.contentInset)
                                    .verticalScroll(rememberScrollState()),
                            ) {
                                content()
                                if (compact) footer()
                            }
                            if (!compact) footer()
                        }
                    }
                }
            }
        }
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
            Text("내 사용량", color = colors.fg2)
            Icon(DsIcons.Chevron, null, Modifier.size(AgentFlowComponentSize.iconMd), tint = colors.fg3)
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
