package com.agentflow.mobile.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTopBarMetrics

@Composable
internal fun OpenBotsButton(modifier: Modifier = Modifier) {
    val menu = LocalMobileMenu.current ?: return
    IconButton(onClick = menu.onBots, modifier = modifier) {
        Icon(DsIcons.TabBots, contentDescription = "내 봇과 그룹", tint = AgentFlowTokens.colors.fg2)
    }
}

internal fun tabTopBarMinHeight(screenWidthDp: Int, screenHeightDp: Int): Dp =
    if (screenHeightDp <= 760 && screenWidthDp <= 760) AgentFlowTopBarMetrics.compactMinHeight else AgentFlowTopBarMetrics.minHeight

@Composable
fun AgentFlowTopBar(
    title: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    leading: (@Composable () -> Unit)? = null,
    trailing: (@Composable RowScope.() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val config = LocalConfiguration.current
    val minHeight = tabTopBarMinHeight(config.screenWidthDp, config.screenHeightDp)

    Row(
        modifier = modifier
            .testTag("agentflow-top-bar")
            .fillMaxWidth()
            .heightIn(min = minHeight)
            .padding(vertical = AgentFlowSpacing.s1u),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (leading != null) {
            leading()
        }
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.Bold,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.semantics { heading() },
            )
            if (!subtitle.isNullOrBlank()) {
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (trailing != null) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
                content = trailing,
            )
        }
    }
}
