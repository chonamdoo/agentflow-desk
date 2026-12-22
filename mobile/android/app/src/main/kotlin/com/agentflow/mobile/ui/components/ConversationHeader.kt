package com.agentflow.mobile.ui.components

import androidx.compose.foundation.clickable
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
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
internal fun ConversationHeader(
    title: String,
    subtitle: String?,
    leading: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    titleModifier: Modifier = Modifier,
    enabled: Boolean = true,
    onSwitchProject: (() -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val config = LocalConfiguration.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = tabTopBarMinHeight(config.screenWidthDp, config.screenHeightDp))
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        leading()
        Column(
            modifier = Modifier
                .weight(1f)
                .heightIn(min = AgentFlowSpacing.s8u)
                .clip(RoundedCornerShape(AgentFlowRadius.md))
                .then(titleModifier)
                .then(
                    if (onSwitchProject == null) {
                        Modifier.semantics(mergeDescendants = true) { heading() }
                    } else {
                        Modifier
                            .semantics { heading() }
                            .clickable(
                                enabled = enabled,
                                onClickLabel = "프로젝트 바꾸기",
                                role = Role.Button,
                                onClick = onSwitchProject,
                            )
                    },
                )
                .padding(horizontal = AgentFlowSpacing.s1u),
            verticalArrangement = Arrangement.Center,
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = title,
                    modifier = Modifier.weight(1f, fill = false),
                    style = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.Bold),
                    color = tokens.fg,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (onSwitchProject != null) {
                    Icon(
                        imageVector = DsIcons.ChevronDown,
                        contentDescription = null,
                        tint = if (enabled) tokens.fg2 else tokens.fg4,
                        modifier = Modifier.size(AgentFlowSpacing.s3_5u),
                    )
                }
            }
            if (!subtitle.isNullOrBlank()) {
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg2,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        trailing?.invoke()
    }
}
