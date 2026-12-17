package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.LocalAgentFlowColors
import com.agentflow.mobile.core.model.BotSummary

@Composable
internal fun BotPauseButton(
    bot: BotSummary,
    enabled: Boolean,
    modifier: Modifier = Modifier,
    onToggle: (Boolean) -> Unit,
) {
    var confirming by remember(bot.botId, bot.displayName, bot.policyEpoch, bot.isPaused, enabled) {
        mutableStateOf(false)
    }
    SecondaryActionButton(
        label = if (bot.isPaused) "다시 켜기" else "이 봇 멈추기",
        onClick = { if (bot.isPaused) onToggle(false) else confirming = true },
        enabled = enabled,
        modifier = modifier,
    )
    if (confirming) {
        BotPauseConfirmation(
            name = bot.displayName.trim().ifEmpty { "이 봇" },
            onDismiss = { confirming = false },
            onConfirm = {
                if (confirming) {
                    confirming = false
                    onToggle(true)
                }
            },
        )
    }
}

@Composable
private fun BotPauseConfirmation(name: String, onDismiss: () -> Unit, onConfirm: () -> Unit) {
    val colors = AgentFlowTokens.colors.mobileShell()
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(
            modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u).fillMaxWidth(),
            shape = RoundedCornerShape(AgentFlowRadius.lg),
            color = colors.mobileSurface,
            border = BorderStroke(AgentFlowBorder.hairline, colors.line),
        ) {
            Column {
                Row(
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("이 봇 멈추기", Modifier.weight(1f), color = colors.fg, style = MaterialTheme.typography.titleMedium)
                    IconButton(onClick = onDismiss) {
                        Icon(DsIcons.Close, "닫기", Modifier.size(AgentFlowComponentSize.iconLg), tint = colors.fg3)
                    }
                }
                HorizontalDivider(color = colors.line)
                Text(
                    text = "${name}에만 적용합니다. 다른 봇과 예약 설정은 그대로 유지됩니다.",
                    modifier = Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3_5u),
                    color = colors.fg2,
                    style = MaterialTheme.typography.bodyMedium.copy(
                        fontSize = MaterialTheme.typography.labelLarge.fontSize,
                        lineHeight = MaterialTheme.typography.labelLarge.lineHeight,
                    ),
                )
                HorizontalDivider(color = colors.line, modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u))
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1_5u),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.End),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TextButton(onClick = onDismiss) { Text("취소", color = colors.fg2) }
                    CompositionLocalProvider(LocalAgentFlowColors provides colors.copy(action = colors.accent)) {
                        PrimaryActionButton(label = "멈추기", onClick = onConfirm)
                    }
                }
            }
        }
    }
}
