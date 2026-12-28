package com.agentflow.mobile.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import com.agentflow.mobile.core.model.FavoriteModel
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.ui.components.FavoriteErrorEvent
import com.agentflow.mobile.ui.components.FavoriteModelsSource
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

internal class FavoriteModelsController(
    host: HostProfile,
    private val scope: CoroutineScope,
    private val applyEdit: suspend (HostProfile, WorkspaceEdit.Favorite) -> Result<*>,
    private val onSaved: () -> Unit,
    private val onFailed: suspend (String) -> Unit = {},
    private val onBackgroundFailed: suspend (String) -> Unit = {},
) {
    private var host: HostProfile = host
    var stored: Set<FavoriteModel> by mutableStateOf(emptySet())
        private set
    var overrides: Map<FavoriteModel, Boolean> by mutableStateOf(emptyMap())
        private set
    var lastError: FavoriteErrorEvent? by mutableStateOf(null)
        private set

    private val inFlightCounts = mutableMapOf<FavoriteModel, Int>()
    private val saveMutex = Mutex()
    private val openPickerCount = AtomicInteger(0)
    private val errorSequence = AtomicLong(0L)

    val shown: Set<FavoriteModel>
        get() = stored.filterTo(mutableSetOf()) { overrides[it] != false } +
            overrides.filterValues { it }.keys

    fun updateHost(nextHost: HostProfile) {
        host = nextHost
    }

    fun onPickerVisibilityChanged(open: Boolean) {
        if (open) {
            openPickerCount.incrementAndGet()
        } else {
            openPickerCount.updateAndGet { current -> (current - 1).coerceAtLeast(0) }
        }
    }

    fun updateStored(nextStored: Set<FavoriteModel>) {
        stored = nextStored
        overrides = overrides.filterKeys { model -> (inFlightCounts[model] ?: 0) > 0 }
    }

    fun toggle(model: FavoriteModel) {
        val desired = model !in shown
        overrides = overrides + (model to desired)
        inFlightCounts[model] = (inFlightCounts[model] ?: 0) + 1
        scope.launch {
            val failureMessage = saveMutex.withLock {
                val targetHost = host
                val result = applyEdit(targetHost, WorkspaceEdit.Favorite(model, desired))
                val remaining = ((inFlightCounts[model] ?: 1) - 1).coerceAtLeast(0)
                if (remaining == 0) {
                    inFlightCounts.remove(model)
                } else {
                    inFlightCounts[model] = remaining
                }
                if (result.isSuccess) {
                    stored = if (desired) stored + model else stored - model
                    if (remaining == 0) {
                        overrides = overrides - model
                    }
                    null
                } else {
                    if (remaining == 0) {
                        overrides = overrides - model
                    }
                    val reason = result.exceptionOrNull()?.message?.trim()?.takeIf { it.isNotEmpty() }
                    if (reason != null) {
                        "즐겨찾기를 저장하지 못했어요 · $reason"
                    } else {
                        "즐겨찾기를 저장하지 못했어요. 잠시 뒤 다시 눌러 주세요."
                    }
                }
            }
            if (failureMessage == null) {
                onSaved()
            } else {
                lastError = FavoriteErrorEvent(errorSequence.incrementAndGet(), failureMessage)
                onFailed(failureMessage)
                if (openPickerCount.get() == 0) {
                    onBackgroundFailed(failureMessage)
                }
            }
        }
    }
}

@Composable
internal fun rememberFavoriteModels(
    host: HostProfile?,
    stored: Set<FavoriteModel>,
    writable: Boolean,
    workspace: WorkspaceViewModel,
    onSaved: () -> Unit,
    onFailed: suspend (String) -> Unit = {},
    onBackgroundFailed: suspend (String) -> Unit = {},
): FavoriteModelsSource? {
    if (host == null) return null
    val currentOnSaved by rememberUpdatedState(onSaved)
    val currentOnFailed by rememberUpdatedState(onFailed)
    val currentOnBackgroundFailed by rememberUpdatedState(onBackgroundFailed)
    val controller = remember(host.id, workspace) {
        FavoriteModelsController(
            host = host,
            scope = workspace.mutationScope,
            applyEdit = { target, edit -> workspace.apply(target, edit) },
            onSaved = { currentOnSaved() },
            onFailed = { currentOnFailed(it) },
            onBackgroundFailed = { currentOnBackgroundFailed(it) },
        )
    }
    SideEffect {
        controller.updateHost(host)
    }
    LaunchedEffect(controller, stored) {
        controller.updateStored(stored)
    }
    val onPickerVisibilityChanged = remember(controller) { controller::onPickerVisibilityChanged }
    return FavoriteModelsSource(
        models = controller.shown,
        onToggle = controller::toggle.takeIf { writable },
        lastError = controller.lastError,
        onPickerVisibilityChanged = onPickerVisibilityChanged,
    )
}
