package com.agentflow.mobile.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.remember
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.usecase.GenUiThread
import com.agentflow.mobile.viewmodel.BotLiveViewModel

private class ShownFormThread(var thread: GenUiThread? = null)

@Composable
internal fun rememberBotFormSubmit(
    viewModel: BotLiveViewModel,
    live: BotLiveUiState,
    botId: String,
): (GenUiGateResult.Allowed, Map<String, String>) -> Unit {
    val shown = remember(viewModel, botId) { ShownFormThread() }
    val origin = viewModel.formOrigin(live, shown.thread)
    SideEffect { shown.thread = origin }
    return remember(viewModel, botId, origin) {
        { block, values -> viewModel.submitForm(botId, block, values, origin) }
    }
}
