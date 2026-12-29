package com.agentflow.mobile.ui.components

import androidx.compose.foundation.border
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.recalculateWindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalDrawerSheet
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
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDrawerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
internal fun MobileMenuDrawer(
    onDismiss: () -> Unit,
    onSettings: () -> Unit,
    title: @Composable () -> Unit,
    onNotifications: (() -> Unit)? = null,
    footerPrefix: (@Composable ColumnScope.() -> Unit)? = null,
    usageHint: String? = null,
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
                    val focusRing = if (focused && LocalInputModeManager.current.inputMode == InputMode.Keyboard) {
                        Modifier.border(AgentFlowBorder.focus, colors.ring)
                    } else Modifier
                    BoxWithConstraints(
                        Modifier.fillMaxSize().recalculateWindowInsets().windowInsetsPadding(WindowInsets.safeDrawing)
                            .then(focusRing),
                    ) {
                        val compact = maxHeight < AgentFlowComponentSize.controlMd * 5
                        val close = remember { FocusRequester() }
                        LaunchedEffect(Unit) { if (!close.requestFocus()) panel.requestFocus() }
                        val footerInset = if (compact) AgentFlowSpacing.s1u else metrics.footerInset
                        Column(modifier = Modifier.fillMaxSize()) {
                            Row(
                                Modifier.fillMaxWidth().padding(
                                    start = metrics.headerInset,
                                    end = metrics.contentInset,
                                    top = if (compact) AgentFlowSpacing.s0_5u else AgentFlowSpacing.s2_5u,
                                    bottom = if (compact) AgentFlowSpacing.s0_5u else AgentFlowSpacing.s2u,
                                ).testTag("drawer-fixed-header"),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Box(Modifier.weight(1f)) { title() }
                                if (onNotifications != null) {
                                    IconButton(
                                        onClick = onNotifications,
                                        modifier = Modifier.testTag("drawer-notifications-button"),
                                    ) {
                                        Icon(
                                            DsIcons.Bell,
                                            "알림함",
                                            tint = colors.fg3,
                                            modifier = Modifier.size(16.dp),
                                        )
                                    }
                                }
                                IconButton(onClick = onDismiss, modifier = Modifier.focusRequester(close)) {
                                    Icon(DsIcons.Close, "메뉴 닫기", tint = colors.fg)
                                }
                            }
                            Column(
                                Modifier.weight(1f).fillMaxWidth().padding(horizontal = metrics.contentInset)
                                    .verticalScroll(rememberScrollState())
                                    .testTag("drawer-scroll-content"),
                            ) {
                                content()
                                Spacer(Modifier.height(AgentFlowSpacing.s3u))
                                if (footerPrefix != null || actions != null) {
                                    HorizontalDivider(color = colors.line)
                                    Spacer(Modifier.height(AgentFlowSpacing.s1u))
                                    footerPrefix?.invoke(this)
                                    if (actions != null) {
                                        MobileActionRow(
                                            "사용량",
                                            DsIcons.Gauge,
                                            modifier = Modifier.testTag("drawer-usage-row"),
                                            hint = usageHint,
                                            compact = true,
                                            onClick = { onDismiss(); actions.onUsage() },
                                        )
                                    }
                                    Spacer(Modifier.height(AgentFlowSpacing.s2u))
                                }
                            }
                            Column(
                                Modifier
                                    .fillMaxWidth()
                                    .testTag("drawer-fixed-settings-footer"),
                            ) {
                                HorizontalDivider(
                                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u),
                                    color = colors.line,
                                )
                                Box(
                                    Modifier
                                        .fillMaxWidth()
                                        .padding(
                                            start = footerInset,
                                            end = footerInset,
                                            bottom = if (compact) AgentFlowSpacing.s1u else AgentFlowSpacing.s3u,
                                        ),
                                ) {
                                    MobileActionRow(
                                        "설정",
                                        DsIcons.Settings,
                                        modifier = Modifier.testTag("drawer-settings-row"),
                                        compact = true,
                                        trailingDotLabel = actions?.updateNoticeLabel,
                                        onClick = onSettings,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
