package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.LIVE_SURFACE_OPENABLE_KINDS
import com.agentflow.mobile.core.model.LiveCapabilityState
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.liveCapabilityReasonText
import com.agentflow.mobile.core.model.liveSurfaceBootBlockedText
import com.agentflow.mobile.core.model.liveSurfaceKindLabel
import com.agentflow.mobile.viewmodel.LiveSurfaceUiState

internal fun LiveSurfaceUiState.canOpenKind(kind: LiveSurfaceKind): Boolean =
    surfaceOfKind(kind) != null ||
        (!isReadOnly && capabilities.forKind(kind) == LiveCapabilityState.Available)

internal fun LiveSurfaceUiState.kindBlockedReason(kind: LiveSurfaceKind): String? =
    if (surfaceOfKind(kind) != null) null else liveCapabilityReasonText(kind, capabilities.forKind(kind))

internal fun liveSurfaceKindIcon(kind: LiveSurfaceKind): ImageVector =
    if (kind == LiveSurfaceKind.CHROME) DsIcons.Globe else DsIcons.Device

@Composable
internal fun LiveSurfacePickerSheet(
    state: LiveSurfaceUiState,
    onDismiss: () -> Unit,
    onOpenKind: (LiveSurfaceKind, String?) -> Unit,
) {
    if (!state.pickerOpen) return
    NaraSheet(title = "실행 화면", onDismiss = onDismiss, sheetId = "live-surface-picker") {
        LiveSurfacePickerContent(state = state, onOpenKind = onOpenKind)
    }
}

@Composable
internal fun ColumnScope.LiveSurfacePickerContent(
    state: LiveSurfaceUiState,
    onOpenKind: (LiveSurfaceKind, String?) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .weight(1f, fill = false)
            .verticalScroll(rememberScrollState())
            .testTag("live-surface-picker"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().height(IntrinsicSize.Min),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            LIVE_SURFACE_OPENABLE_KINDS.forEach { kind ->
                LiveSurfaceKindTile(
                    kind = kind,
                    state = state,
                    onClick = { onOpenKind(kind, null) },
                    modifier = Modifier.weight(1f).fillMaxHeight(),
                )
            }
        }
        LIVE_SURFACE_OPENABLE_KINDS.forEach { kind ->
            state.kindBlockedReason(kind)?.let { reason ->
                Text(
                    text = "${liveSurfaceKindLabel(kind)}: $reason",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                    modifier = Modifier.testTag("live-surface-reason-${kind.wire}"),
                )
            }
        }
        state.openFailure?.let { message ->
            NaraNote(
                title = "화면을 보여 줄 수 없어요",
                reason = message,
                isError = true,
                modifier = Modifier.testTag("live-surface-open-failure"),
            )
        }
        if (state.targetChoices.isNotEmpty()) {
            Text(
                text = if (state.targetChoicesKind == LiveSurfaceKind.IOS) {
                    "어떤 iOS 시뮬레이터를 열까요?"
                } else {
                    "어떤 에뮬레이터를 열까요?"
                },
                style = MaterialTheme.typography.titleSmall,
                color = tokens.fg,
            )
            state.targetChoices.forEach { target ->
                val blockedReason = if (target.isBootBlocked) {
                    liveSurfaceBootBlockedText(target.bootBlockedReason)
                } else {
                    null
                }
                val subtitle = when {
                    blockedReason != null -> blockedReason
                    target.isStopped -> "선택하면 창 없이 시작"
                    target.id != target.name -> target.id
                    else -> null
                }
                val trailing = when {
                    target.isBootBlocked -> "제한됨"
                    target.isStopped -> "꺼짐"
                    else -> "실행 중"
                }
                val rowModifier = Modifier
                    .testTag("live-surface-target-${target.id}")
                    .then(
                        if (blockedReason != null) {
                            Modifier.semantics(mergeDescendants = true) {
                                disabled()
                                stateDescription = "켜기 제한됨"
                                contentDescription = "${target.name}, $blockedReason"
                            }
                        } else {
                            Modifier
                        },
                    )
                NaraRow(
                    title = target.name,
                    subtitle = subtitle,
                    trailing = trailing,
                    onClick = if (state.openingKind == null && !target.isBootBlocked) {
                        { onOpenKind(state.targetChoicesKind, target.id) }
                    } else {
                        null
                    },
                    modifier = rowModifier,
                )
            }
        }
        Text(
            text = if (state.isReadOnly) {
                "열린 화면을 누르면 전체 화면으로 볼 수 있어요. 조작은 허용한 컴퓨터에서 해요."
            } else {
                "화면을 누르면 전체 화면으로 열려요. 홈, 뒤로, 글자 입력은 거기서 해요."
            },
            style = MaterialTheme.typography.bodySmall,
            color = tokens.fg3,
            modifier = Modifier.testTag("live-surface-picker-caption"),
        )
    }
}

@Composable
private fun LiveSurfaceKindTile(
    kind: LiveSurfaceKind,
    state: LiveSurfaceUiState,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    val opened = state.surfaceOfKind(kind) != null
    val openable = state.canOpenKind(kind)
    val enabled = openable && state.openingKind == null
    val status = when {
        state.openingKind == kind -> "여는 중…"
        opened -> "열림"
        openable -> "열기"
        state.kindBlockedReason(kind) != null -> "쓸 수 없음"
        else -> "꺼짐"
    }
    Column(
        modifier = modifier
            .clip(shape)
            .background(if (opened) tokens.s2 else tokens.s1, shape)
            .border(AgentFlowBorder.hairline, if (opened) tokens.line2 else tokens.line, shape)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s3u)
            .testTag("live-surface-tile-${kind.wire}"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Icon(
            imageVector = liveSurfaceKindIcon(kind),
            contentDescription = null,
            tint = if (openable) tokens.fg else tokens.fg4,
            modifier = Modifier.size(AgentFlowComponentSize.iconLg),
        )
        Text(
            text = liveSurfaceKindLabel(kind).replace(' ', '\n'),
            style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Medium),
            color = if (openable) tokens.fg else tokens.fg3,
            textAlign = TextAlign.Center,
        )
        Text(
            text = status,
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg3,
            textAlign = TextAlign.Center,
        )
    }
}
