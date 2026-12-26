package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.Composable
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.ui.components.ScreenList

@Composable
internal fun ExpiredBotThreadScreen(onBack: () -> Unit, onReconnect: () -> Unit) {
    ScreenList {
        item(key = "header") { BackHeader(onBack = onBack, label = "봇") }
        item(key = "auth-expired") {
            NaraReconnectionNote(
                draftCleared = false,
                onReconnect = onReconnect,
            )
        }
    }
}
