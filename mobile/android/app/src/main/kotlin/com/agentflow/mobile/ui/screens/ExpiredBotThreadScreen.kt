package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.Composable
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.ui.components.ScreenList

@Composable
internal fun ExpiredBotThreadScreen(onBack: () -> Unit, onReconnect: () -> Unit) {
    ScreenList {
        item(key = "header") { BackHeader(onBack = onBack, label = "봇") }
        item(key = "auth-expired") {
            EmptyStateCard(
                title = "다시 연결이 필요합니다",
                body = "기기 인증이 만료됐거나 해제됐습니다. 기기를 다시 연결해 주세요.",
                actionLabel = "기기 다시 연결",
                onAction = onReconnect,
            )
        }
    }
}
