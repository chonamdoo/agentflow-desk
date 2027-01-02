package com.agentflow.mobile.ui.components

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.LIVE_SURFACE_OPENABLE_KINDS
import com.agentflow.mobile.core.model.LiveSurfaceConstants
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.LiveSurfaceKey
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.formatLiveSurfaceDisplayName
import com.agentflow.mobile.core.model.formatLiveSurfaceTime
import com.agentflow.mobile.core.model.liveSurfaceKindLabel
import com.agentflow.mobile.viewmodel.LiveSurfaceUiState
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private class DecodedLiveSurfaceFrame(
    val generation: Long,
    val frameSeq: Long,
    val bitmap: Bitmap?,
)

internal fun mapViewportPointToSurface(
    pointX: Float,
    pointY: Float,
    containerWidth: Float,
    containerHeight: Float,
    imageWidth: Float,
    imageHeight: Float,
    isRotated: Boolean,
    clampToBounds: Boolean = false,
): Pair<Double, Double>? {
    if (containerWidth <= 0f || containerHeight <= 0f) return null
    val srcW = if (imageWidth > 0f) imageWidth else containerWidth
    val srcH = if (imageHeight > 0f) imageHeight else containerHeight
    val visualW = if (isRotated) srcH else srcW
    val visualH = if (isRotated) srcW else srcH
    val scale = minOf(containerWidth / visualW, containerHeight / visualH)
    val drawW = visualW * scale
    val drawH = visualH * scale
    if (drawW <= 0f || drawH <= 0f) return null
    val left = (containerWidth - drawW) / 2f
    val top = (containerHeight - drawH) / 2f
    if (!clampToBounds &&
        (pointX < left || pointX > left + drawW || pointY < top || pointY > top + drawH)
    ) {
        return null
    }
    val u = ((pointX - left) / drawW).toDouble().coerceIn(0.0, 1.0)
    val v = ((pointY - top) / drawH).toDouble().coerceIn(0.0, 1.0)
    return if (isRotated) v to (1.0 - u) else u to v
}

@Composable
internal fun LiveSurfaceChip(
    state: LiveSurfaceUiState,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
) {
    if (!state.available || state.surfaces.isEmpty()) return
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    val accent = when {
        state.isDisconnected -> tokens.failed
        state.isReconnecting -> tokens.running
        else -> tokens.fg
    }
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u),
        horizontalArrangement = Arrangement.Start,
    ) {
        Row(
            modifier = Modifier
                .clip(shape)
                .background(tokens.s2, shape)
                .border(AgentFlowBorder.hairline, tokens.line2, shape)
                .clickable(role = Role.Button, onClick = onOpen)
                .heightIn(min = NaraTouchMetrics.touchTarget)
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u)
                .testTag("live-surface-chip"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            Icon(
                imageVector = DsIcons.Device,
                contentDescription = null,
                tint = accent,
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            )
            Text(
                text = state.chipLabel,
                style = MaterialTheme.typography.labelLarge,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
internal fun LiveSurfaceMirrorOverlay(
    state: LiveSurfaceUiState,
    frameBytes: ByteArray?,
    onClose: () -> Unit,
    onSwitchSurface: (String) -> Unit,
    onReconnect: () -> Unit,
    onClaimControl: () -> Unit,
    onReleaseControl: () -> Unit,
    onTap: (x: Double, y: Double) -> Unit,
    onSwipe: (startX: Double, startY: Double, endX: Double, endY: Double, durationMs: Int) -> Unit = { _, _, _, _, _ -> },
    onRecents: () -> Unit = { onSwipe(0.5, 0.97, 0.5, 0.55, 400) },
    onKey: (LiveSurfaceKey) -> Unit,
    onToggleTextInput: (Boolean) -> Unit,
    onEditTextDraft: (String) -> Unit,
    onSubmitText: (isComposing: Boolean) -> Unit,
    onCaptureScreenshot: () -> Unit,
    onFrameRendered: (generation: Long, frameSeq: Long) -> Unit = { _, _ -> },
    onOpenKind: (LiveSurfaceKind) -> Unit = {},
    onOpenPicker: (() -> Unit)? = null,
    onStopSurface: ((String) -> Unit)? = null,
    onShutdownDevice: ((String) -> Unit)? = null,
    decodeDispatcher: CoroutineDispatcher = Dispatchers.Default,
) {
    if (!state.isOpen || state.activeSurface == null) return

    Dialog(
        onDismissRequest = onClose,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        LiveSurfaceMirrorContent(
            state = state,
            frameBytes = frameBytes,
            onClose = onClose,
            onSwitchSurface = onSwitchSurface,
            onReconnect = onReconnect,
            onClaimControl = onClaimControl,
            onReleaseControl = onReleaseControl,
            onTap = onTap,
            onSwipe = onSwipe,
            onRecents = onRecents,
            onKey = onKey,
            onToggleTextInput = onToggleTextInput,
            onEditTextDraft = onEditTextDraft,
            onSubmitText = onSubmitText,
            onCaptureScreenshot = onCaptureScreenshot,
            onFrameRendered = onFrameRendered,
            onOpenKind = onOpenKind,
            onOpenPicker = onOpenPicker,
            onStopSurface = onStopSurface,
            onShutdownDevice = onShutdownDevice,
            decodeDispatcher = decodeDispatcher,
        )
    }
}

@Composable
internal fun LiveSurfaceMirrorContent(
    state: LiveSurfaceUiState,
    frameBytes: ByteArray?,
    onClose: () -> Unit,
    onSwitchSurface: (String) -> Unit,
    onReconnect: () -> Unit,
    onClaimControl: () -> Unit,
    onReleaseControl: () -> Unit,
    onTap: (x: Double, y: Double) -> Unit,
    onSwipe: (startX: Double, startY: Double, endX: Double, endY: Double, durationMs: Int) -> Unit = { _, _, _, _, _ -> },
    onRecents: () -> Unit = { onSwipe(0.5, 0.97, 0.5, 0.55, 400) },
    onKey: (LiveSurfaceKey) -> Unit,
    onToggleTextInput: (Boolean) -> Unit,
    onEditTextDraft: (String) -> Unit,
    onSubmitText: (isComposing: Boolean) -> Unit,
    onCaptureScreenshot: () -> Unit,
    onFrameRendered: (generation: Long, frameSeq: Long) -> Unit = { _, _ -> },
    onOpenKind: (LiveSurfaceKind) -> Unit = {},
    onOpenPicker: (() -> Unit)? = null,
    onStopSurface: ((String) -> Unit)? = null,
    onShutdownDevice: ((String) -> Unit)? = null,
    decodeDispatcher: CoroutineDispatcher = Dispatchers.Default,
) {
    val active = state.activeSurface ?: return
    val displayLabel = formatLiveSurfaceDisplayName(active.displayName)
    val tokens = AgentFlowTokens.colors
    var switcherOpen by remember(active.surfaceId) { mutableStateOf(false) }
    var moreOpen by remember(active.surfaceId) { mutableStateOf(false) }
    var confirmPowerOff by remember(active.surfaceId) { mutableStateOf(false) }
    var isRotated by remember(active.surfaceId) { mutableStateOf(false) }
    LaunchedEffect(active.surfaceId, active.state, state.isDisconnected) {
        if (state.isDisconnected || active.state == LiveSurfaceState.ERROR || active.state == LiveSurfaceState.ENDED) {
            confirmPowerOff = false
        }
    }
    var textFieldValue by remember(active.surfaceId) {
        mutableStateOf(TextFieldValue(state.textInputDraft, TextRange(state.textInputDraft.length)))
    }
    LaunchedEffect(state.textInputDraft) {
        if (state.textInputDraft != textFieldValue.text) {
            textFieldValue = TextFieldValue(state.textInputDraft, TextRange(state.textInputDraft.length))
        }
    }
    val unopenedKinds = if (state.available && !state.isReadOnly) {
        LIVE_SURFACE_OPENABLE_KINDS.filter { state.surfaceOfKind(it) == null }
    } else {
        emptyList()
    }
    val canSwitch = (state.surfaces.size > 1 || unopenedKinds.isNotEmpty()) && state.openingKind == null
    val deviceLocked = state.deviceLocked || active.reasonCode == LiveSurfaceConstants.ERROR_DEVICE_LOCKED
    val sensitiveRedacted = state.sensitiveRedacted ||
        active.reasonCode == LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN
    val canControlNow = state.canSendControlInput
    val isStarting = active.state == LiveSurfaceState.STARTING
    val isBootFailed = active.state == LiveSurfaceState.ERROR &&
        (active.reasonCode == "boot_timeout" || active.reasonCode == "boot_failed")
    val canInteract = !state.controlBlocked && active.canControl &&
        !isStarting && !state.isDisconnected && !state.isReconnecting
    val showHome = canInteract && active.actions.home && active.kind != LiveSurfaceKind.CHROME
    val showBack = canInteract && active.actions.back && active.kind == LiveSurfaceKind.ANDROID
    val showRotate = canInteract &&
        (active.kind == LiveSurfaceKind.ANDROID || active.kind == LiveSurfaceKind.IOS)
    val showRecents = canInteract && active.actions.swipe &&
        (active.kind == LiveSurfaceKind.ANDROID || active.kind == LiveSurfaceKind.IOS)
    val showTextToggle = canInteract && active.actions.unicodeText
    val viewportInteractive = canInteract && !switcherOpen && !moreOpen && !state.pickerOpen
    val currentOnTap by rememberUpdatedState(onTap)
    val currentOnSwipe by rememberUpdatedState(onSwipe)
    val canCapture = frameBytes != null && frameBytes.isNotEmpty() &&
        !sensitiveRedacted && !deviceLocked && !state.isDisconnected && !state.isReconnecting
    val showCapture = !state.isReadOnly && canCapture
    val hasNavGroup = showBack || showHome
    val hasToolGroup = showTextToggle || showCapture
    val isLocalOwner = active.controlOwner == LiveSurfaceControlOwner.USER &&
        state.holdsLocalControlLease
    val statusText = when {
        state.isReconnecting -> "다시 연결 중"
        state.isDisconnected -> "연결 끊김"
        sensitiveRedacted -> "민감한 화면"
        deviceLocked -> "잠김"
        isStarting -> "여는 중"
        state.controlBlocked || !active.canControl -> "보기 전용"
        isLocalOwner -> "내가 제어 중"
        active.controlOwner == LiveSurfaceControlOwner.USER -> "다른 기기"
        active.controlOwner == LiveSurfaceControlOwner.AGENT ->
            "${active.controlOwnerLabel?.takeIf { it.isNotBlank() } ?: "에이전트"}가 제어 중"
        else -> "대기 중"
    }
    val statusDotColor = when {
        state.isDisconnected -> tokens.failed
        state.isReconnecting || sensitiveRedacted || deviceLocked -> tokens.running
        state.controlBlocked || !active.canControl -> tokens.fg3
        isLocalOwner -> tokens.done
        else -> tokens.running
    }
    val header = state.latestFrameHeader
    val frameGen = header?.generation
    val frameSeq = header?.frameSeq
    val hasBytes = frameBytes != null && frameBytes.isNotEmpty()
    val currentOnFrameRendered by rememberUpdatedState(onFrameRendered)
    var lastAckedFrame by remember(active.surfaceId) { mutableStateOf<Pair<Long, Long>?>(null) }
    var decodedFrame by remember(active.surfaceId) { mutableStateOf<DecodedLiveSurfaceFrame?>(null) }
    LaunchedEffect(frameGen, frameSeq, hasBytes, frameBytes) {
        if (frameGen == null || frameSeq == null || !hasBytes || frameBytes == null) {
            decodedFrame = null
            return@LaunchedEffect
        }
        val decoded = withContext(decodeDispatcher) {
            runCatching { BitmapFactory.decodeByteArray(frameBytes, 0, frameBytes.size) }.getOrNull()
        }
        decodedFrame = DecodedLiveSurfaceFrame(
            generation = frameGen,
            frameSeq = frameSeq,
            bitmap = decoded,
        )
        val id = frameGen to frameSeq
        if (lastAckedFrame != id) {
            lastAckedFrame = id
            currentOnFrameRendered(frameGen, frameSeq)
        }
    }
    val bitmap = decodedFrame?.takeIf {
        header != null && it.generation == header.generation && it.frameSeq <= header.frameSeq
    }?.bitmap
    Surface(
            modifier = Modifier.fillMaxSize().testTag("live-surface-overlay"),
            color = tokens.bg,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .displayCutoutPadding()
                    .statusBarsPadding()
                    .navigationBarsPadding()
                    .imePadding(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                val barShape = RoundedCornerShape(AgentFlowRadius.pill)
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
                    contentAlignment = Alignment.Center,
                ) {
                    Row(
                        modifier = Modifier
                            .widthIn(max = AgentFlowComponentSize.composerPanel)
                            .fillMaxWidth()
                            .heightIn(min = NaraTouchMetrics.touchTarget)
                            .shadow(elevation = AgentFlowSpacing.s1u, shape = barShape, clip = false)
                            .clip(barShape)
                            .background(tokens.s1, barShape)
                            .border(AgentFlowBorder.hairline, tokens.line, barShape)
                            .padding(horizontal = AgentFlowSpacing.s1_5u)
                            .testTag("live-surface-floating-bar"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        Box(modifier = Modifier.weight(1f, fill = false)) {
                            Row(
                                modifier = Modifier
                                    .clip(barShape)
                                    .clickable(enabled = canSwitch, role = Role.Button) { switcherOpen = true }
                                    .heightIn(min = NaraTouchMetrics.touchTarget)
                                    .padding(horizontal = AgentFlowSpacing.s2u)
                                    .testTag("live-surface-switch"),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                            ) {
                                Text(
                                    text = displayLabel,
                                    style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                                    color = tokens.fg,
                                    maxLines = 1,
                                    softWrap = false,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f, fill = false),
                                )
                                if (canSwitch) {
                                    Icon(
                                        imageVector = DsIcons.ChevronDown,
                                        contentDescription = null,
                                        tint = tokens.fg3,
                                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                    )
                                }
                            }
                            DropdownMenu(
                                expanded = switcherOpen,
                                onDismissRequest = { switcherOpen = false },
                                containerColor = tokens.sheetBg,
                            ) {
                                state.surfaces.forEach { item ->
                                    DropdownMenuItem(
                                        text = { Text(formatLiveSurfaceDisplayName(item.displayName), color = tokens.fg) },
                                        trailingIcon = if (item.surfaceId == active.surfaceId) {
                                            {
                                                Icon(
                                                    imageVector = DsIcons.Check,
                                                    contentDescription = "보는 중",
                                                    tint = tokens.fg2,
                                                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                                )
                                            }
                                        } else {
                                            null
                                        },
                                        onClick = {
                                            switcherOpen = false
                                            onSwitchSurface(item.surfaceId)
                                        },
                                        modifier = Modifier.testTag("live-surface-switch-item-${item.surfaceId}"),
                                    )
                                }
                                unopenedKinds.forEach { kind ->
                                    val reason = state.kindBlockedReason(kind)
                                    DropdownMenuItem(
                                        text = {
                                            Column {
                                                Text(liveSurfaceKindLabel(kind), color = tokens.fg)
                                                Text(
                                                    text = reason ?: "열기",
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = tokens.fg3,
                                                )
                                            }
                                        },
                                        enabled = state.canOpenKind(kind),
                                        onClick = {
                                            switcherOpen = false
                                            onOpenKind(kind)
                                        },
                                        modifier = Modifier.testTag("live-surface-switch-open-${kind.wire}"),
                                    )
                                }
                            }
                        }
                        Row(
                            modifier = Modifier
                                .weight(1f)
                                .padding(horizontal = AgentFlowSpacing.s1u)
                                .testTag("live-surface-status"),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u, Alignment.End),
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(AgentFlowSpacing.s2u)
                                    .background(statusDotColor, CircleShape),
                            )
                            Text(
                                text = statusText,
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg2,
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        NaraHeadIconButton(
                            icon = DsIcons.Close,
                            contentDescription = "미러링 닫기",
                            onClick = onClose,
                            modifier = Modifier.testTag("live-surface-close"),
                        )
                    }
                }

                if (state.isReconnecting || state.isDisconnected) {
                    val lastFrameSuffix = formatLiveSurfaceTime(state.lastFrameAt)
                        ?.let { " · 마지막 화면 $it" }.orEmpty()
                    val retryAction = if (isBootFailed && onOpenPicker != null) onOpenPicker else onReconnect
                    NaraNote(
                        title = when {
                            isBootFailed -> "기기를 켜지 못했어요"
                            state.isReconnecting -> "다시 연결하는 중"
                            else -> "연결이 끊겼어요"
                        },
                        reason = (state.errorMessage ?: "화면 연결 상태를 확인해 주세요.") + lastFrameSuffix,
                        actionLabel = if (isBootFailed && onOpenPicker != null) "다시 선택" else "다시 연결",
                        onAction = retryAction,
                        isError = state.isDisconnected,
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3u)
                            .testTag("live-surface-reconnect-banner"),
                    )
                } else if (!state.errorMessage.isNullOrBlank()) {
                    NaraNote(
                        title = "조작 안내",
                        reason = state.errorMessage,
                        isError = true,
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3u)
                            .testTag("live-surface-error-notice"),
                    )
                }

                state.openFailure?.let { message ->
                    NaraNote(
                        title = "화면을 바꾸지 못했어요",
                        reason = message,
                        isError = true,
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3u)
                            .testTag("live-surface-open-failure"),
                    )
                }

                if (sensitiveRedacted) {
                    NaraNote(
                        title = "민감한 화면 보호 중",
                        reason = "인증 화면이 보여 잠시 가렸어요. 그 화면이 닫히면 다시 보여요.",
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3u)
                            .testTag("live-surface-sensitive-notice"),
                    )
                }

                Box(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s3u),
                    contentAlignment = Alignment.Center,
                ) {
                    val rawAspect = (active.geometry?.aspectRatio ?: (9f / 19.5f)).coerceIn(0.3f, 3.0f)
                    val aspect = if (isRotated) (1f / rawAspect).coerceIn(0.3f, 3.0f) else rawAspect
                    val frameShape = RoundedCornerShape(AgentFlowRadius.lg)
                    val srcWidth = bitmap?.width?.toFloat() ?: active.geometry?.width?.toFloat() ?: 0f
                    val srcHeight = bitmap?.height?.toFloat() ?: active.geometry?.height?.toFloat() ?: 0f
                    BoxWithConstraints(
                        modifier = Modifier
                            .aspectRatio(aspect, matchHeightConstraintsFirst = true)
                            .clip(frameShape)
                            .background(tokens.sunk, frameShape)
                            .border(AgentFlowBorder.hairline, tokens.line, frameShape)
                            .pointerInput(
                                viewportInteractive,
                                active.surfaceId,
                                active.controlEpoch,
                                state.holdsLocalControlLease,
                                isRotated,
                                srcWidth,
                                srcHeight,
                            ) {
                                if (viewportInteractive) {
                                    detectTapGestures { offset ->
                                        val mapped = mapViewportPointToSurface(
                                            pointX = offset.x,
                                            pointY = offset.y,
                                            containerWidth = size.width.toFloat(),
                                            containerHeight = size.height.toFloat(),
                                            imageWidth = srcWidth,
                                            imageHeight = srcHeight,
                                            isRotated = isRotated,
                                            clampToBounds = false,
                                        ) ?: return@detectTapGestures
                                        currentOnTap(mapped.first, mapped.second)
                                    }
                                }
                            }
                            .pointerInput(
                                viewportInteractive,
                                active.surfaceId,
                                active.controlEpoch,
                                state.holdsLocalControlLease,
                                isRotated,
                                srcWidth,
                                srcHeight,
                            ) {
                                if (viewportInteractive) {
                                    var dragStart: Pair<Double, Double>? = null
                                    var dragEnd: Pair<Double, Double>? = null
                                    var startedAtMs = 0L
                                    detectDragGestures(
                                        onDragStart = { start ->
                                            val mapped = mapViewportPointToSurface(
                                                pointX = start.x,
                                                pointY = start.y,
                                                containerWidth = size.width.toFloat(),
                                                containerHeight = size.height.toFloat(),
                                                imageWidth = srcWidth,
                                                imageHeight = srcHeight,
                                                isRotated = isRotated,
                                                clampToBounds = false,
                                            )
                                            dragStart = mapped
                                            dragEnd = mapped
                                            startedAtMs = System.currentTimeMillis()
                                        },
                                        onDrag = { change, _ ->
                                            if (dragStart != null) {
                                                dragEnd = mapViewportPointToSurface(
                                                    pointX = change.position.x,
                                                    pointY = change.position.y,
                                                    containerWidth = size.width.toFloat(),
                                                    containerHeight = size.height.toFloat(),
                                                    imageWidth = srcWidth,
                                                    imageHeight = srcHeight,
                                                    isRotated = isRotated,
                                                    clampToBounds = true,
                                                )
                                                change.consume()
                                            }
                                        },
                                        onDragEnd = {
                                            val start = dragStart ?: return@detectDragGestures
                                            val end = dragEnd ?: start
                                            val durationMs = (System.currentTimeMillis() - startedAtMs)
                                                .toInt()
                                                .coerceIn(1, 5_000)
                                            dragStart = null
                                            dragEnd = null
                                            currentOnSwipe(start.first, start.second, end.first, end.second, durationMs)
                                        },
                                        onDragCancel = {
                                            dragStart = null
                                            dragEnd = null
                                        },
                                    )
                                }
                            }
                            .testTag("live-surface-viewport"),
                        contentAlignment = Alignment.Center,
                    ) {
                        val currentBitmap = bitmap
                        if (currentBitmap != null &&
                            !sensitiveRedacted &&
                            !deviceLocked &&
                            !state.isPaused &&
                            !state.isDisconnected &&
                            !state.isReconnecting
                        ) {
                            if (isRotated) {
                                val bw = currentBitmap.width.toFloat().coerceAtLeast(1f)
                                val bh = currentBitmap.height.toFloat().coerceAtLeast(1f)
                                val maxW = constraints.maxWidth.toFloat()
                                val maxH = constraints.maxHeight.toFloat()
                                val fitScale = minOf(maxW / bh, maxH / bw)
                                val density = LocalDensity.current
                                val unrotW = with(density) { (bw * fitScale).toDp() }
                                val unrotH = with(density) { (bh * fitScale).toDp() }
                                Image(
                                    bitmap = currentBitmap.asImageBitmap(),
                                    contentDescription = "$displayLabel 화면",
                                    contentScale = ContentScale.FillBounds,
                                    modifier = Modifier
                                        .requiredSize(unrotW, unrotH)
                                        .graphicsLayer { rotationZ = 90f }
                                        .testTag("live-surface-frame-image"),
                                )
                            } else {
                                Image(
                                    bitmap = currentBitmap.asImageBitmap(),
                                    contentDescription = "$displayLabel 화면",
                                    contentScale = ContentScale.Fit,
                                    modifier = Modifier.fillMaxSize().testTag("live-surface-frame-image"),
                                )
                            }
                        } else {
                            Text(
                                text = when {
                                    state.openingKind != null -> "${liveSurfaceKindLabel(state.openingKind)} 여는 중…"
                                    isStarting -> if (active.displayName.startsWith("avd:")) {
                                        "가상 기기를 창 없이 켜는 중…"
                                    } else {
                                        "기기를 켜는 중…"
                                    }
                                    sensitiveRedacted -> "가려 둔 화면이에요"
                                    deviceLocked -> "잠금이 풀리면 다시 보여요"
                                    state.isReconnecting -> "다시 연결하는 중…"
                                    isBootFailed -> "기기를 켜지 못했어요"
                                    state.isDisconnected -> "연결이 끊겼어요"
                                    state.isPaused -> "화면이 잠시 멈췄어요"
                                    else -> "화면을 불러오는 중…"
                                },
                                modifier = Modifier
                                    .padding(horizontal = AgentFlowSpacing.s3u)
                                    .testTag("live-surface-placeholder"),
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg3,
                            )
                        }
                    }
                }

                state.noticeMessage?.let { notice ->
                    Text(
                        text = notice,
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg2,
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3u)
                            .testTag("live-surface-notice"),
                    )
                }

                if (state.textInputOpen && canControlNow) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(tokens.s1)
                            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        OutlinedTextField(
                            value = textFieldValue,
                            onValueChange = { next ->
                                textFieldValue = next
                                onEditTextDraft(next.text)
                            },
                            label = { Text("${displayLabel}에 넣을 글") },
                            singleLine = true,
                            modifier = Modifier.weight(1f).testTag("live-surface-text-input"),
                        )
                        val isComposing = textFieldValue.composition != null
                        PrimaryActionButton(
                            label = "넣기",
                            onClick = { onSubmitText(isComposing) },
                            enabled = !isComposing && textFieldValue.text.isNotBlank(),
                            modifier = Modifier.testTag("live-surface-text-send"),
                        )
                        NaraHeadIconButton(
                            icon = DsIcons.Close,
                            contentDescription = "글자 입력 닫기",
                            onClick = { onToggleTextInput(false) },
                        )
                    }
                } else if (deviceLocked) {
                    NaraNote(
                        title = "기기가 잠겨 있어요",
                        reason = "컴퓨터에서 기기 잠금을 풀어 주세요.",
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u)
                            .testTag("live-surface-locked-notice"),
                    )
                } else if (state.controlBlocked || !active.canControl) {
                    NaraNote(
                        title = "보기만 할 수 있어요",
                        reason = if (!state.isReadOnly && !state.capabilities.remoteControlAvailable) {
                            "이 컴퓨터는 휴대폰 조작을 지원하지 않아요."
                        } else {
                            "조작은 허용한 컴퓨터에서 해요."
                        },
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u)
                            .testTag("live-surface-readonly-note"),
                    )
                }

                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
                    contentAlignment = Alignment.Center,
                ) {
                    Row(
                        modifier = Modifier
                            .heightIn(min = NaraTouchMetrics.touchTarget)
                            .shadow(elevation = AgentFlowSpacing.s1u, shape = barShape, clip = false)
                            .clip(barShape)
                            .background(tokens.s1, barShape)
                            .border(AgentFlowBorder.hairline, tokens.line, barShape)
                            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u)
                            .testTag("live-surface-toolbar"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u, Alignment.CenterHorizontally),
                    ) {
                    if (showBack) {
                        NaraHeadIconButton(
                            icon = DsIcons.Back,
                            contentDescription = "뒤로",
                            enabled = canInteract,
                            onClick = { onKey(LiveSurfaceKey.BACK) },
                            modifier = Modifier.testTag("live-surface-back"),
                        )
                    }
                    if (showHome) {
                        NaraHeadIconButton(
                            icon = DsIcons.TabHome,
                            contentDescription = "기기 홈",
                            enabled = canInteract,
                            onClick = { onKey(LiveSurfaceKey.HOME) },
                            modifier = Modifier.testTag("live-surface-home"),
                        )
                    }
                    if (hasNavGroup && hasToolGroup) {
                        VerticalDivider(
                            modifier = Modifier
                                .heightIn(min = AgentFlowSpacing.s5u, max = AgentFlowSpacing.s5u)
                                .padding(horizontal = AgentFlowSpacing.s1u),
                            color = tokens.line,
                        )
                    }
                    if (showTextToggle) {
                        NaraHeadIconButton(
                            icon = DsIcons.Keyboard,
                            contentDescription = "글 입력",
                            enabled = canInteract,
                            onClick = { onToggleTextInput(!state.textInputOpen) },
                            modifier = Modifier.testTag("live-surface-text-toggle"),
                        )
                    }
                    if (showCapture) {
                        NaraHeadIconButton(
                            icon = DsIcons.Camera,
                            contentDescription = "화면 캡처",
                            enabled = canCapture,
                            onClick = onCaptureScreenshot,
                            modifier = Modifier.testTag("live-surface-capture"),
                        )
                    }
                    if (hasNavGroup || hasToolGroup) {
                        VerticalDivider(
                            modifier = Modifier
                                .heightIn(min = AgentFlowSpacing.s5u, max = AgentFlowSpacing.s5u)
                                .padding(horizontal = AgentFlowSpacing.s1u),
                            color = tokens.line,
                        )
                    }
                    Box {
                        NaraHeadIconButton(
                            icon = DsIcons.Dots,
                            contentDescription = "더보기",
                            onClick = { moreOpen = true },
                            modifier = Modifier.testTag("live-surface-more"),
                        )
                        DropdownMenu(
                            expanded = moreOpen,
                            onDismissRequest = { moreOpen = false },
                            containerColor = tokens.sheetBg,
                            modifier = Modifier.testTag("live-surface-more-menu"),
                        ) {
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        "스트림 새로고침",
                                        color = tokens.fg,
                                    )
                                },
                                leadingIcon = {
                                    Icon(
                                        imageVector = DsIcons.Retry,
                                        contentDescription = null,
                                        tint = tokens.fg2,
                                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                    )
                                },
                                onClick = {
                                    moreOpen = false
                                    onReconnect()
                                },
                                modifier = Modifier.testTag("live-surface-action-reload"),
                            )
                            if (showRotate) {
                                DropdownMenuItem(
                                    text = { Text("화면 회전", color = tokens.fg) },
                                    leadingIcon = {
                                        Icon(
                                            imageVector = DsIcons.Rotate,
                                            contentDescription = null,
                                            tint = tokens.fg2,
                                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                        )
                                    },
                                    onClick = {
                                        moreOpen = false
                                        isRotated = !isRotated
                                    },
                                    modifier = Modifier.testTag("live-surface-action-rotate"),
                                )
                            }
                            if (showRecents) {
                                DropdownMenuItem(
                                    text = { Text("최근 앱", color = tokens.fg) },
                                    leadingIcon = {
                                        Icon(
                                            imageVector = DsIcons.Layers,
                                            contentDescription = null,
                                            tint = tokens.fg2,
                                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                        )
                                    },
                                    onClick = {
                                        moreOpen = false
                                        onRecents()
                                    },
                                    modifier = Modifier.testTag("live-surface-action-recents"),
                                )
                            }
                            if (canInteract) {
                                DropdownMenuItem(
                                    text = { Text(if (isLocalOwner) "돌려주기" else "넘겨받기", color = tokens.fg) },
                                    leadingIcon = {
                                        Icon(
                                            imageVector = DsIcons.Controller,
                                            contentDescription = null,
                                            tint = tokens.fg2,
                                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                        )
                                    },
                                    enabled = !isStarting && !state.isDisconnected && !state.isReconnecting,
                                    onClick = {
                                        moreOpen = false
                                        if (isLocalOwner) onReleaseControl() else onClaimControl()
                                    },
                                    modifier = Modifier.testTag("live-surface-control-toggle"),
                                )
                            }
                            if (canSwitch) {
                                DropdownMenuItem(
                                    text = { Text("기기 전환", color = tokens.fg) },
                                    leadingIcon = {
                                        Icon(
                                            imageVector = DsIcons.Device,
                                            contentDescription = null,
                                            tint = tokens.fg2,
                                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                        )
                                    },
                                    onClick = {
                                        moreOpen = false
                                        if (state.surfaces.size > 1) {
                                            switcherOpen = true
                                        } else if (onOpenPicker != null) {
                                            onOpenPicker()
                                        } else {
                                            switcherOpen = true
                                        }
                                    },
                                    modifier = Modifier.testTag("live-surface-action-switch"),
                                )
                            }
                            if (!state.isReadOnly && onStopSurface != null) {
                                HorizontalDivider(color = tokens.line)
                                DropdownMenuItem(
                                    text = { Text("미러링 종료", color = tokens.failed) },
                                    leadingIcon = {
                                        Icon(
                                            imageVector = DsIcons.Close,
                                            contentDescription = null,
                                            tint = tokens.failed,
                                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                        )
                                    },
                                    onClick = {
                                        moreOpen = false
                                        onStopSurface(active.surfaceId)
                                    },
                                    modifier = Modifier.testTag("live-surface-action-stop"),
                                )
                            }
                            if (!state.isReadOnly &&
                                !isStarting &&
                                active.shutdownTargetId != null &&
                                onShutdownDevice != null
                            ) {
                                DropdownMenuItem(
                                    text = { Text("기기 전원 끄기", color = tokens.failed) },
                                    onClick = {
                                        moreOpen = false
                                        confirmPowerOff = true
                                    },
                                    modifier = Modifier.testTag("live-surface-action-power-off"),
                                )
                            }
                        }
                    }
                }
                }
            }
        }
        if (confirmPowerOff && active.shutdownTargetId != null && onShutdownDevice != null) {
            NaraAlert(
                spec = NaraAlertSpec(
                    title = "기기 전원을 끌까요?",
                    body = "$displayLabel 전원을 끄면 이 컴퓨터에서 같은 기기를 보는 다른 작업도 끊겨요.",
                    confirmLabel = "전원 끄기",
                    cancelLabel = "취소",
                    onConfirm = {
                        confirmPowerOff = false
                        onShutdownDevice(active.surfaceId)
                    },
                    onDismiss = { confirmPowerOff = false },
                ),
                onConfirm = {
                    confirmPowerOff = false
                    onShutdownDevice(active.surfaceId)
                },
                onDismiss = { confirmPowerOff = false },
            )
        }
    }

@Composable
private fun NaraHeadIconButton(
    icon: ImageVector,
    contentDescription: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    IconButton(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.size(NaraTouchMetrics.touchTarget),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = if (enabled) tokens.fg2 else tokens.fg4,
        )
    }
}
