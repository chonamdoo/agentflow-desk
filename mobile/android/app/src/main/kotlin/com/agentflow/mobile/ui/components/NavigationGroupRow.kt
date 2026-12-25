package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.shape.ZeroCornerSize
import androidx.compose.material3.HorizontalDivider
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
internal fun NavigationGroupRow(
    title: String,
    subtitle: String,
    icon: ImageVector,
    index: Int,
    count: Int,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    isCurrent: Boolean = false,
    rowModifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val round = RoundedCornerShape(AgentFlowRadius.lg)
    val top = if (index == 0) round.topStart else ZeroCornerSize
    val bottom = if (index == count - 1) round.bottomStart else ZeroCornerSize
    Column(
        modifier.clip(RoundedCornerShape(top, top, bottom, bottom))
            .background(if (isCurrent) tokens.accentTint else tokens.s1)
            .padding(horizontal = AgentFlowSpacing.s3u),
    ) {
        if (index > 0) HorizontalDivider(color = tokens.line)
        SettingsRow(
            title = title,
            subtitle = subtitle,
            leading = icon,
            onClick = onClick,
            modifier = if (isCurrent) rowModifier.semantics { selected = true } else rowModifier,
        )
    }
}
