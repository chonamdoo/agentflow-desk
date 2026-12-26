package com.agentflow.mobile.ui.components

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.LiveSurfaceKey
import com.agentflow.mobile.viewmodel.LiveSurfaceUiState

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
    onKey: (LiveSurfaceKey) -> Unit,
    onToggleTextInput: (Boolean) -> Unit,
    onEditTextDraft: (String) -> Unit,
    onSubmitText: () -> Unit,
    onCaptureScreenshot: () -> Unit,
) {
    if (!state.isOpen) return
    val active = state.activeSurface ?: return
    val tokens = AgentFlowTokens.colors
    var switcherOpen by remember(active.surfaceId) { mutableStateOf(false) }
    var moreOpen by remember(active.surfaceId) { mutableStateOf(false) }
    val canSwitch = !state.isReadOnly || state.surfaces.size > 1
    val canControlNow = state.canSendControlInput
    val showHome = !state.isReadOnly && !state.isDisconnected && !state.isReconnecting
    val showBack = showHome && active.kind.supportsBackButton

    val bitmap = remember(frameBytes) {
        frameBytes?.takeIf { it.isNotEmpty() }?.let { bytes ->
            runCatching { BitmapFactory.decodeByteArray(bytes, 0, bytes.size) }.getOrNull()
        }
    }
    DisposableEffect(bitmap) {
        onDispose {
            bitmap?.recycle()
        }
    }

    Dialog(
        onDismissRequest = onClose,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Surface(
            modifier = Modifier.fillMaxSize().testTag("live-surface-overlay"),
            color = tokens.bg,
        ) {
            Column(
                modifier = Modifier.fillMaxSize(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = NaraTouchMetrics.touchTarget)
                        .background(tokens.s1)
                        .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    NaraHeadIconButton(
                        icon = DsIcons.Close,
                        contentDescription = "닫기",
                        onClick = onClose,
                        modifier = Modifier.testTag("live-surface-close"),
                    )
                    Box(modifier = Modifier.weight(1f)) {
                        Row(
                            modifier = Modifier
                                .clip(RoundedCornerShape(AgentFlowRadius.md))
                                .clickable(enabled = canSwitch, role = Role.Button) { switcherOpen = true }
                                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u)
                                .testTag("live-surface-switch"),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        ) {
                            Column(modifier = Modifier.weight(1f, fill = false)) {
                                Text(
                                    text = active.displayName,
                                    style = MaterialTheme.typography.titleSmall,
                                    color = tokens.fg,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                active.subtitle?.takeIf { it.isNotBlank() }?.let { sub ->
                                    Text(
                                        text = sub,
                                        style = MaterialTheme.typography.labelSmall,
                                        color = tokens.fg3,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                            if (canSwitch) {
                                Icon(
                                    imageVector = DsIcons.ChevronDown,
                                    contentDescription = null,
                                    tint = tokens.fg2,
                                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                )
                            }
                        }
                        DropdownMenu(
                            expanded = switcherOpen,
                            onDismissRequest = { switcherOpen = false },
                        ) {
                            state.surfaces.forEach { item ->
                                DropdownMenuItem(
                                    text = { Text(item.displayName) },
                                    onClick = {
                                        switcherOpen = false
                                        onSwitchSurface(item.surfaceId)
                                    },
                                )
                            }
                        }
                    }
                    if (showHome) {
                        NaraHeadIconButton(
                            icon = DsIcons.TabHome,
                            contentDescription = "홈",
                            onClick = { onKey(LiveSurfaceKey.HOME) },
                            modifier = Modifier.testTag("live-surface-home"),
                        )
                    }
                    if (showBack) {
                        NaraHeadIconButton(
                            icon = DsIcons.Back,
                            contentDescription = "뒤로",
                            onClick = { onKey(LiveSurfaceKey.BACK) },
                            modifier = Modifier.testTag("live-surface-back"),
                        )
                    }
                    Box {
                        NaraHeadIconButton(
                            icon = DsIcons.Dots,
                            contentDescription = "더 보기",
                            onClick = { moreOpen = true },
                            modifier = Modifier.testTag("live-surface-more"),
                        )
                        DropdownMenu(
                            expanded = moreOpen,
                            onDismissRequest = { moreOpen = false },
                        ) {
                            DropdownMenuItem(
                                text = { Text("화면 캡처") },
                                onClick = {
                                    moreOpen = false
                                    onCaptureScreenshot()
                                },
                            )
                            if (canControlNow) {
                                DropdownMenuItem(
                                    text = { Text("글자 입력") },
                                    onClick = {
                                        moreOpen = false
                                        onToggleTextInput(true)
                                    },
                                )
                            }
                            if (canSwitch) {
                                DropdownMenuItem(
                                    text = { Text("기기 바꾸기") },
                                    onClick = {
                                        moreOpen = false
                                        switcherOpen = true
                                    },
                                )
                            }
                            DropdownMenuItem(
                                text = { Text("닫기") },
                                onClick = {
                                    moreOpen = false
                                    onClose()
                                },
                            )
                        }
                    }
                }

                if (state.isReconnecting || state.isDisconnected) {
                    val lastFrameSuffix = state.lastFrameAt?.takeIf { it.isNotBlank() }
                        ?.let { " · ${it}까지 받은 화면" }.orEmpty()
                    NaraNote(
                        title = if (state.isReconnecting) "다시 연결하는 중" else "연결이 끊겼어요",
                        reason = (state.errorMessage ?: "화면 연결 상태를 확인해 주세요.") + lastFrameSuffix,
                        actionLabel = "다시 연결",
                        onAction = onReconnect,
                        isError = state.isDisconnected,
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3u)
                            .testTag("live-surface-reconnect-banner"),
                    )
                }

                if (state.sensitiveRedacted) {
                    NaraNote(
                        title = "민감한 화면 보호 중",
                        reason = "인증 화면이 보여 잠시 가렸어요.",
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
                    val aspect = (active.geometry?.aspectRatio ?: (9f / 19.5f)).coerceIn(0.3f, 3.0f)
                    val frameShape = RoundedCornerShape(AgentFlowRadius.lg)
                    Box(
                        modifier = Modifier
                            .aspectRatio(aspect, matchHeightConstraintsFirst = true)
                            .clip(frameShape)
                            .background(tokens.sunk, frameShape)
                            .border(AgentFlowBorder.hairline, tokens.line, frameShape)
                            .pointerInput(canControlNow, active.surfaceId, active.controlEpoch) {
                                if (canControlNow) {
                                    detectTapGestures { offset ->
                                        val w = size.width.toDouble()
                                        val h = size.height.toDouble()
                                        if (w > 0.0 && h > 0.0) {
                                            onTap(
                                                (offset.x / w).coerceIn(0.0, 1.0),
                                                (offset.y / h).coerceIn(0.0, 1.0),
                                            )
                                        }
                                    }
                                }
                            }
                            .testTag("live-surface-viewport"),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (bitmap != null && !state.sensitiveRedacted) {
                            Image(
                                bitmap = bitmap.asImageBitmap(),
                                contentDescription = "${active.displayName} 화면",
                                contentScale = ContentScale.Fit,
                                modifier = Modifier.fillMaxSize(),
                            )
                        } else {
                            Text(
                                text = when {
                                    state.sensitiveRedacted -> "민감한 화면을 보호하고 있어요"
                                    state.isReconnecting -> "다시 연결하는 중…"
                                    state.isDisconnected -> "연결이 끊겼어요"
                                    else -> "화면을 불러오는 중…"
                                },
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
                            value = state.textInputDraft,
                            onValueChange = onEditTextDraft,
                            label = { Text("${active.displayName}에 넣을 글") },
                            singleLine = true,
                            modifier = Modifier.weight(1f).testTag("live-surface-text-input"),
                        )
                        PrimaryActionButton(
                            label = "넣기",
                            onClick = onSubmitText,
                            enabled = state.textInputDraft.isNotBlank(),
                            modifier = Modifier.testTag("live-surface-text-send"),
                        )
                        NaraHeadIconButton(
                            icon = DsIcons.Close,
                            contentDescription = "글자 입력 닫기",
                            onClick = { onToggleTextInput(false) },
                        )
                    }
                } else if (state.isReadOnly || !active.canControl) {
                    NaraNote(
                        title = "보기만 할 수 있어요",
                        reason = "조작은 허용한 컴퓨터에서 해요.",
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u)
                            .testTag("live-surface-readonly-note"),
                    )
                } else {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(tokens.s1)
                            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        val isUserOwner = active.controlOwner == LiveSurfaceControlOwner.USER
                        Text(
                            text = when (active.controlOwner) {
                                LiveSurfaceControlOwner.USER -> "내가 다루는 중"
                                LiveSurfaceControlOwner.AGENT ->
                                    "${active.controlOwnerLabel?.takeIf { it.isNotBlank() } ?: "에이전트"}가 다루는 중"
                                LiveSurfaceControlOwner.NONE,
                                LiveSurfaceControlOwner.UNKNOWN,
                                -> "대기 중"
                            },
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg,
                            modifier = Modifier.weight(1f),
                        )
                        SecondaryActionButton(
                            label = if (isUserOwner) "돌려주기" else "넘겨받기",
                            onClick = if (isUserOwner) onReleaseControl else onClaimControl,
                            enabled = !state.isDisconnected && !state.isReconnecting,
                            modifier = Modifier.testTag("live-surface-control-toggle"),
                        )
                    }
                }
            }
        }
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
