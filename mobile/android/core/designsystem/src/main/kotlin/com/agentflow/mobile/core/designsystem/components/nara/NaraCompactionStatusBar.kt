package com.agentflow.mobile.core.designsystem.components.nara

import android.animation.ValueAnimator
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

enum class NaraCompactionPhase {
    IDLE,
    BUSY,
    DONE,
    FAILED,
    INTERRUPTED,
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun NaraCompactionStatusBar(
    phase: NaraCompactionPhase,
    errorMessage: String? = null,
    canRetry: Boolean = false,
    retryBlockedReason: String? = null,
    onRetry: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    if (phase == NaraCompactionPhase.IDLE) return
    val tokens = AgentFlowTokens.colors
    val motionPaused = LocalNaraMotionPaused.current || !ValueAnimator.areAnimatorsEnabled()
    var expanded by remember(phase) { mutableStateOf(false) }
    val showRetry = phase == NaraCompactionPhase.FAILED || phase == NaraCompactionPhase.INTERRUPTED
    val retryDisabled = !canRetry || onRetry == null
    val label = when (phase) {
        NaraCompactionPhase.IDLE -> ""
        NaraCompactionPhase.BUSY -> "대화 압축 요청 중"
        NaraCompactionPhase.DONE -> "압축 준비됨 · 다음 답변부터 적용"
        NaraCompactionPhase.FAILED -> "대화를 압축하지 못했어요"
        NaraCompactionPhase.INTERRUPTED -> "대화 압축이 중단됐어요"
    }
    val detailText = if (showRetry) {
        errorMessage?.trim()?.takeIf { it.isNotEmpty() }
            ?: if (retryDisabled) retryBlockedReason?.trim()?.takeIf { it.isNotEmpty() } else null
    } else if (expanded) {
        "이전 대화를 요약해 다음 답변부터 사용해요. 대화 기록과 작성 중인 글은 그대로 남아요."
    } else {
        null
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u)
            .padding(bottom = AgentFlowSpacing.s1u)
            .testTag("compaction-status-bar"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
    ) {
        FlowRow(
            modifier = Modifier
                .widthIn(max = 480.dp)
                .heightIn(min = NaraTouchMetrics.touchTarget),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.CenterHorizontally),
            verticalArrangement = Arrangement.Center,
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            when (phase) {
                NaraCompactionPhase.IDLE -> Unit
                NaraCompactionPhase.BUSY -> if (motionPaused) {
                    CircularProgressIndicator(
                        progress = { 0.72f },
                        modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                        strokeWidth = 2.dp,
                        color = tokens.fg2,
                    )
                } else {
                    CircularProgressIndicator(
                        modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                        strokeWidth = 2.dp,
                        color = tokens.fg2,
                    )
                }
                NaraCompactionPhase.DONE -> Icon(
                    imageVector = DsIcons.CheckCircle,
                    contentDescription = null,
                    tint = tokens.done,
                    modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                )
                NaraCompactionPhase.FAILED -> Icon(
                    imageVector = DsIcons.Warning,
                    contentDescription = null,
                    tint = tokens.failed,
                    modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                )
                NaraCompactionPhase.INTERRUPTED -> Icon(
                    imageVector = DsIcons.Stop,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                )
            }
            Text(
                text = label,
                style = MaterialTheme.typography.labelLarge,
                color = tokens.fg2,
                modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            )
            if (showRetry) {
                Box(
                    modifier = Modifier
                        .heightIn(min = NaraTouchMetrics.touchTarget)
                        .clip(RoundedCornerShape(AgentFlowRadius.pill))
                        .background(tokens.hov)
                        .alpha(if (retryDisabled) 0.45f else 1f)
                        .clickable(
                            enabled = !retryDisabled,
                            role = Role.Button,
                            onClick = { if (!retryDisabled) onRetry?.invoke() },
                        )
                        .padding(horizontal = AgentFlowSpacing.s2_5u)
                        .testTag("compaction-status-retry"),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = "다시 시도",
                        style = MaterialTheme.typography.labelMedium,
                        color = if (retryDisabled) tokens.fg3 else tokens.fg,
                    )
                }
            } else {
                Box(
                    modifier = Modifier
                        .size(NaraTouchMetrics.touchTarget)
                        .clip(RoundedCornerShape(AgentFlowRadius.pill))
                        .clickable(
                            role = Role.Button,
                            onClick = { expanded = !expanded },
                        )
                        .semantics {
                            contentDescription = "압축 설명"
                            stateDescription = if (expanded) "펼쳐짐" else "접힘"
                        }
                        .testTag("compaction-status-explain-toggle"),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = if (expanded) DsIcons.ChevronUp else DsIcons.ChevronDown,
                        contentDescription = null,
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                    )
                }
            }
        }
        if (detailText != null) {
            Text(
                text = detailText,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
                textAlign = TextAlign.Center,
                modifier = Modifier
                    .widthIn(max = 480.dp)
                    .padding(horizontal = AgentFlowSpacing.s2u)
                    .testTag(if (showRetry) "compaction-status-error" else "compaction-status-explain"),
            )
        }
    }
}
