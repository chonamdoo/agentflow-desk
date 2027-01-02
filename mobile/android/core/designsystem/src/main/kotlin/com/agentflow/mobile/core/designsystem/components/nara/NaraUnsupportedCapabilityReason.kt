package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

enum class NaraUnsupportedCapabilityStyle {
    ROW,
    INLINE,
}

@Composable
fun NaraUnsupportedCapabilityReason(
    reason: String,
    modifier: Modifier = Modifier,
    label: String? = null,
    style: NaraUnsupportedCapabilityStyle = NaraUnsupportedCapabilityStyle.ROW,
    testTag: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    val taggedModifier = if (testTag != null) modifier.testTag(testTag) else modifier
    when (style) {
        NaraUnsupportedCapabilityStyle.ROW -> {
            val shape = RoundedCornerShape(AgentFlowRadius.md)
            Row(
                modifier = taggedModifier
                    .fillMaxWidth()
                    .heightIn(min = NaraTouchMetrics.touchTarget)
                    .clip(shape)
                    .background(tokens.s2, shape)
                    .border(AgentFlowBorder.hairline, tokens.line, shape)
                    .semantics(mergeDescendants = true) { disabled() }
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = DsIcons.Info,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    if (!label.isNullOrBlank()) {
                        Text(
                            text = label,
                            style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                            color = tokens.fg2,
                        )
                    }
                    Text(
                        text = reason,
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
            }
        }
        NaraUnsupportedCapabilityStyle.INLINE -> {
            val combinedText = if (!label.isNullOrBlank()) "$label · $reason" else reason
            Row(
                modifier = taggedModifier
                    .fillMaxWidth()
                    .semantics(mergeDescendants = true) {}
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.Top,
            ) {
                Icon(
                    imageVector = DsIcons.Info,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier
                        .padding(top = AgentFlowSpacing.s0_5u)
                        .size(AgentFlowComponentSize.iconSm),
                )
                Text(
                    text = combinedText,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}
