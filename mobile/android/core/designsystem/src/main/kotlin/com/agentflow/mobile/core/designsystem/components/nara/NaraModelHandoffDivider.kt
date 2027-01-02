package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.ProviderAccountBadge
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale

@Immutable
data class NaraModelHandoffHop(
    val providerId: String,
    val providerName: String,
    val modelLabel: String,
    val accountBadge: String? = null,
    val isUnknownAccount: Boolean = false,
)

enum class NaraModelHandoffStatus {
    COMPLETED,
    FAILED,
}

@Immutable
data class NaraModelHandoffState(
    val hops: List<NaraModelHandoffHop>,
    val status: NaraModelHandoffStatus = NaraModelHandoffStatus.COMPLETED,
    val afterMessageId: String? = null,
    val failureReason: String? = null,
) {
    val priorHops: List<NaraModelHandoffHop>
        get() = if (hops.size > 1) hops.dropLast(1) else emptyList()

    val targetHop: NaraModelHandoffHop?
        get() = hops.lastOrNull()

    companion object {
        fun singleHop(
            from: NaraModelHandoffHop,
            to: NaraModelHandoffHop,
            status: NaraModelHandoffStatus = NaraModelHandoffStatus.COMPLETED,
            afterMessageId: String? = null,
            failureReason: String? = null,
        ): NaraModelHandoffState = NaraModelHandoffState(
            hops = listOf(from, to),
            status = status,
            afterMessageId = afterMessageId,
            failureReason = failureReason,
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun NaraModelHandoffDivider(
    state: NaraModelHandoffState,
    modifier: Modifier = Modifier,
    onCancelChange: (() -> Unit)? = null,
    onRetry: (() -> Unit)? = null,
) {
    if (state.hops.size < 2) return
    val tokens = AgentFlowTokens.colors
    if (state.status == NaraModelHandoffStatus.FAILED) {
        val targetName = state.targetHop?.modelLabel?.takeIf { it.isNotBlank() } ?: "선택한 모델"
        val shape = RoundedCornerShape(AgentFlowRadius.lg)
        Column(
            modifier = modifier
                .fillMaxWidth()
                .clip(shape)
                .background(tokens.s1, shape)
                .border(AgentFlowBorder.hairline, tokens.line, shape)
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2_5u)
                .semantics { liveRegion = LiveRegionMode.Polite }
                .testTag("nara-model-handoff-failed"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Icon(
                    imageVector = DsIcons.Warning,
                    contentDescription = null,
                    tint = tokens.failed,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
                Text(
                    text = "${targetName}에 대화를 전달하지 못했어요.",
                    style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold),
                    color = tokens.fg,
                    modifier = Modifier.weight(1f),
                )
            }
            Text(
                text = state.failureReason?.takeIf { it.isNotBlank() }
                    ?: "이전 대화와 작성 중인 글은 그대로 남아 있어요.",
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
            )
            if (onCancelChange != null || onRetry != null) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (onCancelChange != null) {
                        HandoffTextAction(
                            label = "변경 취소",
                            color = tokens.fg2,
                            onClick = onCancelChange,
                            modifier = Modifier.testTag("nara-model-handoff-cancel"),
                        )
                    }
                    if (onRetry != null) {
                        HandoffTextAction(
                            label = "다시 시도",
                            color = tokens.running,
                            onClick = onRetry,
                            modifier = Modifier.testTag("nara-model-handoff-retry"),
                        )
                    }
                }
            }
        }
        return
    }

    val prior = state.priorHops
    val target = state.targetHop ?: return
    val a11ySummary = buildString {
        append("컨텍스트 인계: ")
        append(prior.joinToString(", ") { it.modelLabel })
        append("에서 ")
        append(target.modelLabel)
        append("로 전환")
    }
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(vertical = AgentFlowSpacing.s1_5u)
            .semantics(mergeDescendants = true) { contentDescription = a11ySummary }
            .testTag("nara-model-handoff-divider"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        HorizontalDivider(color = tokens.line)
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u, Alignment.CenterHorizontally),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Icon(
                    imageVector = DsIcons.Swap,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
                Text(
                    text = "컨텍스트 인계",
                    style = MaterialTheme.typography.labelMedium.copy(
                        fontSize = AgentFlowTypeScale.xs2Size,
                        fontWeight = FontWeight.Medium,
                    ),
                    color = tokens.fg3,
                )
            }
            prior.forEachIndexed { idx, hop ->
                HandoffHopItem(
                    hop = hop,
                    suffix = if (idx < prior.lastIndex) "," else "",
                    emphasized = false,
                )
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Text(
                    text = "→",
                    style = MaterialTheme.typography.labelMedium.copy(fontSize = AgentFlowTypeScale.xs2Size),
                    color = tokens.fg3,
                )
                HandoffHopItem(
                    hop = target,
                    suffix = "",
                    emphasized = true,
                )
            }
        }
        HorizontalDivider(color = tokens.line)
    }
}

@Composable
private fun HandoffHopItem(
    hop: NaraModelHandoffHop,
    suffix: String,
    emphasized: Boolean,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        if (hop.providerId.isNotBlank()) {
            ProviderAccountBadge(
                providerId = hop.providerId,
                displayName = hop.providerName.ifBlank { hop.providerId },
                accountBadge = hop.accountBadge,
                isUnknownAccount = hop.isUnknownAccount,
                size = AgentFlowComponentSize.iconMd,
                showTile = false,
                ringColor = tokens.bg,
            )
        }
        Text(
            text = "${hop.modelLabel}$suffix",
            style = MaterialTheme.typography.labelMedium.copy(
                fontSize = AgentFlowTypeScale.xs2Size,
                fontWeight = if (emphasized) FontWeight.SemiBold else FontWeight.Normal,
            ),
            color = if (emphasized) tokens.fg else tokens.fg2,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun HandoffTextAction(
    label: String,
    color: androidx.compose.ui.graphics.Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .clip(RoundedCornerShape(AgentFlowRadius.md))
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s1_5u),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Medium),
            color = color,
        )
    }
}
