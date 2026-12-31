package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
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
    backHandler: NaraBackHandlerRegistration? = null,
    content: @Composable () -> Unit,
) {
    CompositionLocalProvider(
        LocalNaraSheetController provides controller,
        LocalNaraBackHandler provides backHandler,
    ) {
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
private fun NaraHeadIconButton(
    icon: ImageVector,
    contentDescription: String,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    IconButton(
        onClick = onClick,
        enabled = enabled,
        interactionSource = interactionSource,
        modifier = Modifier
            .size(NaraTouchMetrics.touchTarget)
            .naraFocusBorder(focused, RoundedCornerShape(AgentFlowRadius.md)),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = if (enabled) tokens.fg2 else tokens.fg4,
            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
        )
    }
}

@Composable
fun NaraHead(
    title: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    state: NaraLoadState = NaraLoadState.READY,
    onBack: (() -> Unit)? = null,
    onTitleClick: (() -> Unit)? = null,
    actions: List<NaraHeadAction> = emptyList(),
    onOverflow: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val visibleActions = actions.take(3)
    val overflowActions = actions.drop(3)
    val showOverflow = overflowActions.isNotEmpty() || onOverflow != null
    var overflowExpanded by remember { mutableStateOf(false) }

    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u)
            .testTag("nara-part-head"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        if (onBack != null) {
            NaraHeadIconButton(
                icon = DsIcons.Back,
                contentDescription = "뒤로",
                onClick = onBack,
            )
        }
        val titleModifier = Modifier
            .weight(1f)
            .clip(RoundedCornerShape(AgentFlowRadius.md))
            .then(
                if (onTitleClick != null) {
                    Modifier
                        .heightIn(min = NaraTouchMetrics.touchTarget)
                        .clickable(role = Role.Button, onClick = onTitleClick)
                } else {
                    Modifier
                },
            )
            .padding(horizontal = AgentFlowSpacing.s1u)
        Column(
            modifier = titleModifier,
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u, Alignment.CenterVertically),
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
            NaraHeadIconButton(
                icon = action.icon,
                contentDescription = action.contentDescription,
                enabled = action.enabled,
                onClick = action.onClick,
            )
        }
        if (showOverflow) {
            Box {
                NaraHeadIconButton(
                    icon = DsIcons.Dots,
                    contentDescription = "더 보기",
                    onClick = {
                        if (overflowActions.isNotEmpty()) {
                            overflowExpanded = true
                        } else {
                            onOverflow?.invoke()
                        }
                    },
                )
                if (overflowActions.isNotEmpty()) {
                    DropdownMenu(
                        expanded = overflowExpanded,
                        onDismissRequest = { overflowExpanded = false },
                        containerColor = tokens.sheetBg,
                    ) {
                        overflowActions.forEach { action ->
                            DropdownMenuItem(
                                text = { Text(action.contentDescription, color = tokens.fg) },
                                enabled = action.enabled,
                                onClick = {
                                    overflowExpanded = false
                                    action.onClick()
                                },
                            )
                        }
                        if (onOverflow != null) {
                            DropdownMenuItem(
                                text = { Text("더 보기", color = tokens.fg2) },
                                onClick = {
                                    overflowExpanded = false
                                    onOverflow()
                                },
                            )
                        }
                    }
                }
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
    overlayId: String = "dock:$title",
    content: @Composable ColumnScope.() -> Unit,
) {
    if (!visible) return
    NaraOverlay(
        title = title,
        subtitle = subtitle,
        onDismiss = onDismiss,
        overlayId = overlayId,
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
    overlayId: String = "overlay:$title",
    actions: List<NaraHeadAction> = emptyList(),
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val controller = LocalNaraSheetController.current
    val currentOnDismiss by rememberUpdatedState(onDismiss)
    DisposableEffect(controller, overlayId) {
        controller?.openOverlay(overlayId) { currentOnDismiss() }
        onDispose { controller?.clearOverlaySlot(overlayId) }
    }
    LocalNaraBackHandler.current?.invoke(true) {
        if (controller != null) controller.closeOverlay(overlayId) else currentOnDismiss()
    }
    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .statusBarsPadding()
            .navigationBarsPadding()
            .onPreviewKeyEvent {
                if (it.key == Key.Escape && it.type == KeyEventType.KeyUp) {
                    onDismiss()
                    true
                } else {
                    false
                }
            }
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
    sheetId: String = title,
    primaryLabel: String? = null,
    primaryEnabled: Boolean = true,
    onPrimary: (() -> Unit)? = null,
    headerActions: (@Composable RowScope.() -> Unit)? = null,
    leadingHeaderAction: (@Composable () -> Unit)? = null,
    onBack: (() -> Unit)? = null,
    containerColor: Color = AgentFlowTokens.colors.sheetBg,
    stickyHeader: (@Composable ColumnScope.() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val controller = LocalNaraSheetController.current
    val currentOnDismiss by rememberUpdatedState(onDismiss)
    var admitted by remember(controller, sheetId) { mutableStateOf(controller == null) }
    DisposableEffect(controller, sheetId) {
        if (controller != null) {
            admitted = controller.openSheet(sheetId) { currentOnDismiss() }
        }
        onDispose {
            if (controller != null && admitted) {
                controller.clearSheetSlot(sheetId)
            }
        }
    }
    if (!admitted) return

    val dismissAction: () -> Unit = {
        if (controller != null) controller.closeSheet(sheetId) else currentOnDismiss()
    }

    val tokens = AgentFlowTokens.colors
    AgentFlowModalBottomSheet(
        onDismissRequest = dismissAction,
        modifier = modifier.testTag("nara-part-sheet"),
        shouldDismissOnBackPress = onBack == null,
        containerColor = containerColor,
        contentWindowInsets = { WindowInsets(0) },
    ) {
        LocalNaraBackHandler.current?.invoke(true, onBack ?: dismissAction)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().heightIn(min = NaraTouchMetrics.touchTarget),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                if (leadingHeaderAction != null) leadingHeaderAction()
                Text(
                    text = title,
                    style = MaterialTheme.typography.headlineSmall,
                    color = tokens.fg,
                    modifier = Modifier.weight(1f).semantics { heading() },
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (headerActions != null) headerActions()
                NaraHeadIconButton(
                    icon = DsIcons.Close,
                    contentDescription = "닫기",
                    onClick = dismissAction,
                )
            }
            if (stickyHeader != null) stickyHeader()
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
    NaraAlert(
        onDismissRequest = onDismiss,
        modifier = modifier.testTag("nara-part-alert"),
        title = {
            Text(
                spec.title,
                style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                modifier = Modifier.semantics { heading() },
            )
        },
        text = {
            Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                Text(spec.body, style = MaterialTheme.typography.bodyMedium)
            }
        },
        confirmButton = {
            PrimaryActionButton(label = spec.confirmLabel, onClick = onConfirm)
        },
        dismissButton = spec.cancelLabel?.let { cancel ->
            {
                SecondaryActionButton(label = cancel, onClick = onDismiss)
            }
        },
    )
}

@Composable
fun NaraAlert(
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    title: @Composable () -> Unit,
    text: @Composable () -> Unit,
    confirmButton: @Composable () -> Unit,
    dismissButton: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.xl)
    AlertDialog(
        onDismissRequest = onDismissRequest,
        modifier = modifier,
        shape = shape,
        containerColor = tokens.sheetBg,
        tonalElevation = 0.dp,
        titleContentColor = tokens.fg,
        textContentColor = tokens.fg2,
        title = title,
        text = text,
        confirmButton = confirmButton,
        dismissButton = dismissButton,
    )
}
