package com.agentflow.mobile.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import com.agentflow.mobile.core.model.FavoriteModel
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.ui.components.FavoriteModelsSource
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.launch

@Composable
internal fun rememberFavoriteModels(
    host: HostProfile?,
    stored: Set<FavoriteModel>,
    writable: Boolean,
    workspace: WorkspaceViewModel,
    onSaved: () -> Unit,
    onFailed: suspend (String) -> Unit,
): FavoriteModelsSource? {
    if (host == null) return null
    var saving by remember(host.id) { mutableStateOf(false) }
    var overrides by remember(host.id, stored) { mutableStateOf(emptyMap<FavoriteModel, Boolean>()) }
    val currentOnSaved by rememberUpdatedState(onSaved)
    val currentOnFailed by rememberUpdatedState(onFailed)
    val shown = stored.filterTo(mutableSetOf()) { overrides[it] != false } + overrides.filterValues { it }.keys
    val toggle: (FavoriteModel) -> Unit = { model ->
        if (!saving) {
            val starred = model !in shown
            saving = true
            overrides = overrides + (model to starred)
            workspace.mutationScope.launch {
                val saved = workspace.apply(host, WorkspaceEdit.Favorite(model, starred))
                saving = false
                if (saved.isSuccess) {
                    currentOnSaved()
                } else {
                    overrides = overrides - model
                    currentOnFailed("즐겨찾기를 저장하지 못했어요. 잠시 뒤 다시 눌러 주세요.")
                }
            }
        }
    }
    return FavoriteModelsSource(shown, toggle.takeIf { writable })
}
