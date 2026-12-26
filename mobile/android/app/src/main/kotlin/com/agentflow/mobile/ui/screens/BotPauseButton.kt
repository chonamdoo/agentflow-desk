package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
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
        val name = bot.displayName.trim().ifEmpty { "이 봇" }
        NaraAlert(
            spec = NaraAlertSpec(
                title = "이 봇 멈추기",
                body = "${name}에만 적용합니다. 다른 봇과 예약 설정은 그대로 유지됩니다.",
                confirmLabel = "멈추기",
                cancelLabel = "취소",
                destructive = true,
                onConfirm = {
                    if (confirming) {
                        confirming = false
                        onToggle(true)
                    }
                },
                onDismiss = { confirming = false },
            ),
            onConfirm = {
                if (confirming) {
                    confirming = false
                    onToggle(true)
                }
            },
            onDismiss = { confirming = false },
        )
    }
}
