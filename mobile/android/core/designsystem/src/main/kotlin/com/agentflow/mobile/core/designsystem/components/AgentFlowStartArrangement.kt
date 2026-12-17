package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.ui.Alignment
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComposerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowStartMetrics
import kotlin.math.roundToInt

class AgentFlowStartArrangement(
    private val widthDp: Int,
    private val headerHeight: Dp,
    private val bars: WindowInsets,
) : Arrangement.Vertical {
    override val spacing = AgentFlowStartMetrics.groupGap

    override fun Density.arrange(totalSize: Int, sizes: IntArray, outPositions: IntArray) {
        if (sizes.size != 2) {
            with(Arrangement.spacedBy(spacing, Alignment.CenterVertically)) {
                arrange(totalSize, sizes, outPositions)
            }
            return
        }
        val metrics = AgentFlowStartMetrics
        val top = bars.getTop(this) + (headerHeight + metrics.panelTop - metrics.referenceHeader).toPx()
        val bottom = bars.getBottom(this) +
            (AgentFlowComposerMetrics.topGap + metrics.panelBottom - metrics.referenceComposerGap).toPx()
        val title = metrics.heading(widthDp) * metrics.headingLineRatio
        val welcome = (metrics.logo + AgentFlowSpacing.s3_5u + AgentFlowSpacing.s1u +
            AgentFlowComponentSize.controlMd + AgentFlowSpacing.s4u).toPx() + title.toPx()
        val cardTop = ((totalSize + bottom - top + welcome - sizes[1]) / 2).roundToInt()
        val leading = sizes[0] + spacing.roundToPx()
        val free = (totalSize - leading - sizes[1]).coerceAtLeast(0)
        outPositions[0] = (cardTop - leading).coerceIn(0, free)
        outPositions[1] = outPositions[0] + leading
    }
}
