package com.agentflow.mobile.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.WifiOff
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ConnectionExpiredNotice

@Composable
internal fun ConnectionExpiredLine(
    onReconnect: () -> Unit,
    modifier: Modifier = Modifier,
    message: String = ConnectionExpiredNotice.MESSAGE_KO,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .testTag("connection-expired-line")
            .fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            Icons.Outlined.WifiOff,
            contentDescription = null,
            tint = tokens.needs,
            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
        )
        Text(
            text = message,
            modifier = Modifier.weight(1f),
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg2,
        )
        TextButton(
            onClick = onReconnect,
            modifier = Modifier.heightIn(min = AgentFlowComponentSize.controlMd),
            colors = ButtonDefaults.textButtonColors(contentColor = tokens.ring),
        ) {
            Text(ConnectionExpiredNotice.ACTION_KO, style = MaterialTheme.typography.labelLarge)
        }
    }
}

internal fun expiredSheetNotice(reconnect: (() -> Unit)?): (@Composable (close: () -> Unit) -> Unit)? =
    reconnect?.let { open ->
        { close ->
            ConnectionExpiredLine(
                onReconnect = {
                    close()
                    open()
                },
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u),
            )
        }
    }

@Composable
internal fun ConnectionExpiredButton(onReconnect: () -> Unit, modifier: Modifier = Modifier) {
    IconButton(onClick = onReconnect, modifier = modifier.size(AgentFlowComponentSize.controlMd)) {
        Icon(
            Icons.Outlined.WifiOff,
            contentDescription = ConnectionExpiredNotice.ACTION_DESCRIPTION_KO,
            tint = AgentFlowTokens.colors.fg2,
        )
    }
}
