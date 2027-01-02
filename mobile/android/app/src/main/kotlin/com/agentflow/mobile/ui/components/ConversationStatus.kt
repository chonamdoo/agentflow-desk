package com.agentflow.mobile.ui.components

import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraMotionPaused
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowOpacity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import kotlinx.coroutines.delay

private const val SKELETON_GROUPS = 3
private const val SKELETON_HALF_PULSE_MS = 700
private const val FIRST_CONNECTION_DELAY_MS = 1_000L
private const val UPLOAD_TICK_MS = 1_000L
private const val UPLOAD_ELAPSED_VISIBLE_SECONDS = 2L
private const val PAUSED_RING_FRACTION = 0.25f
private val SkeletonWidths = listOf(0.25f, 1f, 0.72f)

@Composable
internal fun ConversationLoadingSkeleton(modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    val pulse = if (LocalNaraMotionPaused.current) {
        null
    } else {
        rememberInfiniteTransition(label = "conversation-skeleton").animateFloat(
            initialValue = AgentFlowOpacity.MUTED,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(tween(SKELETON_HALF_PULSE_MS), RepeatMode.Reverse),
            label = "conversation-skeleton-opacity",
        )
    }
    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("conversation-loading")
            .clearAndSetSemantics { contentDescription = "이전 대화를 불러오는 중" }
            .graphicsLayer { alpha = pulse?.value ?: AgentFlowOpacity.MUTED },
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s5u),
    ) {
        repeat(SKELETON_GROUPS) {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                SkeletonWidths.forEach { fraction ->
                    Box(
                        Modifier
                            .fillMaxWidth(fraction)
                            .height(AgentFlowSpacing.s3u)
                            .background(tokens.s2, RoundedCornerShape(AgentFlowRadius.xs)),
                    )
                }
            }
        }
    }
}

@Composable
private fun StatusSpinner() {
    CircularProgressIndicator(
        modifier = Modifier.size(AgentFlowSpacing.s3_5u),
        strokeWidth = AgentFlowBorder.thick,
        color = AgentFlowTokens.colors.fg3,
    )
}

@Composable
internal fun OlderMessagesButton(
    isLoading: Boolean,
    hasFailed: Boolean,
    onLoad: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Box(modifier = modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Row(
            modifier = Modifier
                .heightIn(min = AgentFlowComponentSize.controlMd)
                .clip(RoundedCornerShape(AgentFlowRadius.md))
                .clickable(enabled = !isLoading, role = Role.Button, onClick = onLoad)
                .padding(horizontal = AgentFlowSpacing.s3u)
                .testTag("older-messages"),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (isLoading) StatusSpinner()
            Text(
                text = when {
                    isLoading -> "이전 턴을 불러오는 중..."
                    hasFailed -> "이전 턴을 불러오지 못했어요 · 다시 시도"
                    else -> "이전 턴 더 보기"
                },
                style = MaterialTheme.typography.labelMedium,
                color = AgentFlowTokens.colors.fg3,
            )
        }
    }
}

internal enum class ConversationConnection { CONNECTED, CONNECTING, RECONNECTING, DISCONNECTED }

internal fun conversationConnection(
    status: AgUiConnectionStatus,
    isLiveAttached: Boolean = false,
): ConversationConnection = when (status) {
    AgUiConnectionStatus.LIVE -> ConversationConnection.CONNECTED
    AgUiConnectionStatus.IDLE -> if (isLiveAttached) ConversationConnection.DISCONNECTED else ConversationConnection.CONNECTED
    AgUiConnectionStatus.CONNECTING -> ConversationConnection.CONNECTING
    AgUiConnectionStatus.RECONNECTING -> ConversationConnection.RECONNECTING
    AgUiConnectionStatus.FAILED -> ConversationConnection.DISCONNECTED
}

@Composable
internal fun ConversationConnectionLine(connection: ConversationConnection, modifier: Modifier = Modifier) {
    var takesLong by remember(connection) { mutableStateOf(false) }
    LaunchedEffect(connection) {
        if (connection == ConversationConnection.CONNECTING) {
            delay(FIRST_CONNECTION_DELAY_MS)
            takesLong = true
        }
    }
    val words = when (connection) {
        ConversationConnection.CONNECTING -> "연결 중…".takeIf { takesLong }
        ConversationConnection.RECONNECTING -> "다시 연결하는 중…"
        ConversationConnection.CONNECTED, ConversationConnection.DISCONNECTED -> null
    } ?: return
    Row(
        modifier = modifier
            .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }
            .testTag("conversation-connection-line"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StatusSpinner()
        Text(words, style = MaterialTheme.typography.labelMedium, color = AgentFlowTokens.colors.fg3, maxLines = 1)
    }
}

@Composable
internal fun ProgressRing(
    color: Color,
    strokeWidth: Dp,
    modifier: Modifier = Modifier,
) {
    if (LocalNaraMotionPaused.current) {
        CircularProgressIndicator(
            progress = { PAUSED_RING_FRACTION },
            modifier = modifier,
            color = color,
            strokeWidth = strokeWidth,
            trackColor = Color.Transparent,
        )
    } else {
        CircularProgressIndicator(modifier = modifier, color = color, strokeWidth = strokeWidth)
    }
}

@Immutable
internal data class HostConnectionNotice(
    val label: String,
    val lastSeen: String?,
    val canReconnect: Boolean,
    val hostName: String = "",
    val isReconnecting: Boolean = false,
)

@Composable
internal fun HostConnectionLine(
    notice: HostConnectionNotice,
    onReconnect: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .testTag("host-connection-line"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (notice.isReconnecting) {
            StatusSpinner()
        }
        Row(
            modifier = Modifier
                .weight(1f, fill = false)
                .clearAndSetSemantics {
                    text = AnnotatedString(notice.hostName + notice.label)
                    liveRegion = LiveRegionMode.Polite
                },
        ) {
            if (notice.hostName.isNotEmpty()) {
                Text(
                    text = notice.hostName,
                    modifier = Modifier.weight(1f, fill = false),
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Text(
                text = notice.label,
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        notice.lastSeen?.let {
            Text(it, style = MaterialTheme.typography.labelMedium, color = tokens.fg3, maxLines = 1)
        }
        if (notice.canReconnect) {
            TextButton(onClick = onReconnect) {
                Text(NaraReconnectionCopy.ACTION_RECONNECT, color = tokens.fg, maxLines = 1)
            }
        }
    }
}

@Composable
internal fun ConversationDisconnectedNote(
    hasDraft: Boolean,
    isReconnecting: Boolean,
    onReconnect: () -> Unit,
    modifier: Modifier = Modifier,
) {
    if (isReconnecting) {
        ConversationConnectionLine(ConversationConnection.RECONNECTING, modifier)
    } else {
        NaraNote(
            title = NaraReconnectionCopy.OFFLINE,
            reason = "쓰던 글은 그대로 남아 있어요.".takeIf { hasDraft },
            actionLabel = NaraReconnectionCopy.ACTION_RECONNECT,
            onAction = onReconnect,
            modifier = modifier.testTag("conversation-disconnected-note"),
        )
    }
}

@Composable
internal fun AttachmentUploadProgressCard(
    scopeKey: String,
    attachmentCount: Int,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    var uploadSeconds by remember(scopeKey, attachmentCount) {
        mutableLongStateOf(0L)
    }
    LaunchedEffect(scopeKey, attachmentCount) {
        while (true) {
            delay(UPLOAD_TICK_MS)
            uploadSeconds += 1L
        }
    }
    val uploadLabel = if (attachmentCount > 0) {
        "파일 전송 중… (${attachmentCount}개)"
    } else {
        "메시지 전송 중…"
    }
    val elapsedText = if (uploadSeconds >= UPLOAD_ELAPSED_VISIBLE_SECONDS) " · ${uploadSeconds}초" else ""
    DsCard(modifier = modifier) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            CircularProgressIndicator(
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                strokeWidth = AgentFlowBorder.thick,
                color = tokens.running,
            )
            Text(
                text = "$uploadLabel$elapsedText",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
            )
        }
    }
}
