package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

val LocalNaraSheetController = staticCompositionLocalOf<NaraSheetController?> { null }

@Composable
fun ProvideNaraSheetHost(
    controller: NaraSheetController = remember { NaraSheetController() },
    content: @Composable () -> Unit,
) {
    CompositionLocalProvider(LocalNaraSheetController provides controller) {
        Box(modifier = Modifier.fillMaxSize()) {
            content()
            val alert = controller.activeAlert
            if (alert != null) {
                NaraAlert(
                    spec = alert,
                    onConfirm = controller::confirmAlert,
                    onDismiss = controller::dismissAlert,
                )
            }
        }
    }
}

@Immutable
data class NaraHeadAction(
    val contentDescription: String,
    val icon: ImageVector,
    val onClick: () -> Unit,
    val enabled: Boolean = true,
)

@Composable
fun NaraShell(
    modifier: Modifier = Modifier,
    topNotice: (@Composable () -> Unit)? = null,
    header: (@Composable () -> Unit)? = null,
    bottomBar: (@Composable () -> Unit)? = null,
    overlay: (@Composable () -> Unit)? = null,
    content: @Composable () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Box(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .testTag("nara-part-shell"),
    ) {
        Column(modifier = Modifier.fillMaxSize()) {
            header?.invoke()
            topNotice?.invoke()
            Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
                content()
            }
            bottomBar?.invoke()
        }
        overlay?.invoke()
    }
}

@Composable
fun NaraHead(
    title: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    state: NaraLoadState = NaraLoadState.READY,
    onBack: (() -> Unit)? = null,
    actions: List<NaraHeadAction> = emptyList(),
    onOverflow: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val visibleActions = actions.take(3)
    val overflowNeeded = actions.size > 3 || onOverflow != null
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget + AgentFlowSpacing.s1u)
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u)
            .testTag("nara-part-head"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        if (onBack != null) {
            IconButton(
                onClick = onBack,
                modifier = Modifier
                    .size(NaraTouchMetrics.touchTarget)
                    .naraFocusRing(RoundedCornerShape(AgentFlowRadius.md)),
            ) {
                Icon(DsIcons.Back, contentDescription = "뒤로", tint = tokens.fg2)
            }
        }
        Column(
            modifier = Modifier
                .weight(1f)
                .padding(horizontal = AgentFlowSpacing.s1u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
        ) {
            if (state == NaraLoadState.LOADING) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(0.55f)
                        .heightIn(min = AgentFlowSpacing.s4u)
                        .clip(RoundedCornerShape(AgentFlowRadius.sm))
                        .background(tokens.s2),
                )
            } else {
                Text(
                    text = title,
                    style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                    color = tokens.fg,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.semantics { heading() },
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
        visibleActions.forEach { action ->
            IconButton(
                onClick = action.onClick,
                enabled = action.enabled,
                modifier = Modifier
                    .size(NaraTouchMetrics.touchTarget)
                    .naraFocusRing(RoundedCornerShape(AgentFlowRadius.md)),
            ) {
                Icon(
                    imageVector = action.icon,
                    contentDescription = action.contentDescription,
                    tint = if (action.enabled) tokens.fg2 else tokens.fg4,
                )
            }
        }
        if (overflowNeeded && onOverflow != null) {
            IconButton(
                onClick = onOverflow,
                modifier = Modifier
                    .size(NaraTouchMetrics.touchTarget)
                    .naraFocusRing(RoundedCornerShape(AgentFlowRadius.md)),
            ) {
                Icon(DsIcons.Dots, contentDescription = "더 보기", tint = tokens.fg2)
            }
        }
    }
}

@Composable
fun NaraDock(
    title: String,
    visible: Boolean,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    if (!visible) return
    NaraOverlay(
        title = title,
        subtitle = subtitle,
        onDismiss = onDismiss,
        modifier = modifier.testTag("nara-part-dock"),
        content = content,
    )
}

@Composable
fun NaraOverlay(
    title: String,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    actions: List<NaraHeadAction> = emptyList(),
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .statusBarsPadding()
            .navigationBarsPadding()
            .testTag("nara-part-overlay"),
    ) {
        NaraHead(
            title = title,
            subtitle = subtitle,
            onBack = onDismiss,
            actions = actions,
        )
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            content = content,
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NaraSheet(
    title: String,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    primaryLabel: String? = null,
    primaryEnabled: Boolean = true,
    onPrimary: (() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    AgentFlowModalBottomSheet(
        onDismissRequest = onDismiss,
        modifier = modifier.testTag("nara-part-sheet"),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().heightIn(min = NaraTouchMetrics.touchTarget),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.headlineSmall,
                    color = tokens.fg,
                    modifier = Modifier.weight(1f).semantics { heading() },
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                IconButton(
                    onClick = onDismiss,
                    modifier = Modifier
                        .size(NaraTouchMetrics.touchTarget)
                        .naraFocusRing(RoundedCornerShape(AgentFlowRadius.md)),
                ) {
                    Icon(DsIcons.Close, contentDescription = "닫기", tint = tokens.fg2)
                }
            }
            content()
            if (primaryLabel != null && onPrimary != null) {
                PrimaryActionButton(
                    label = primaryLabel,
                    onClick = onPrimary,
                    enabled = primaryEnabled,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

@Composable
fun NaraAlert(
    spec: NaraAlertSpec,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    AlertDialog(
        onDismissRequest = onDismiss,
        modifier = modifier
            .clip(RoundedCornerShape(AgentFlowRadius.xl))
            .border(AgentFlowBorder.hairline, tokens.line, RoundedCornerShape(AgentFlowRadius.xl))
            .testTag("nara-part-alert"),
        containerColor = tokens.s1,
        titleContentColor = tokens.fg,
        textContentColor = tokens.fg2,
        title = {
            Text(spec.title, style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold))
        },
        text = {
            Text(spec.body, style = MaterialTheme.typography.bodyMedium)
        },
        confirmButton = {
            if (spec.destructive) {
                DangerActionButton(label = spec.confirmLabel, onClick = onConfirm)
            } else {
                PrimaryActionButton(label = spec.confirmLabel, onClick = onConfirm)
            }
        },
        dismissButton = spec.cancelLabel?.let { cancel ->
            {
                SecondaryActionButton(label = cancel, onClick = onDismiss)
            }
        },
    )
}
