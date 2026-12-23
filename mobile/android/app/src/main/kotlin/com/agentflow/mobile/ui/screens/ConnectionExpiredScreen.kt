package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.Composable
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.model.ConnectionExpiredNotice
import com.agentflow.mobile.ui.components.ConnectionExpiredButton
import com.agentflow.mobile.ui.components.ConnectionExpiredLine
import com.agentflow.mobile.ui.components.ScreenList

@Composable
internal fun ConnectionExpiredScreen(
    onBack: () -> Unit,
    onReconnect: () -> Unit,
    backLabel: String = "뒤로",
    message: String = ConnectionExpiredNotice.MESSAGE_KO,
) {
    ScreenList {
        item(key = "header") {
            BackHeader(onBack = onBack, label = backLabel, trailing = { ConnectionExpiredButton(onReconnect) })
        }
        item(key = "auth-expired") { ConnectionExpiredLine(onReconnect, message = message) }
    }
}
