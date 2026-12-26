package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.data.repository.HostResourcesStore
import com.agentflow.mobile.ui.components.HostResourcesUiReducer
import com.agentflow.mobile.ui.components.HostResourcesUiState
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@HiltViewModel
class HostResourcesViewModel @Inject constructor(
    private val store: HostResourcesStore,
) : ViewModel() {
    private val mutableUiState = MutableStateFlow(HostResourcesUiState())
    val state: StateFlow<HostResourcesUiState> = mutableUiState.asStateFlow()

    init {
        viewModelScope.launch {
            store.activeProfile.collect { profile ->
                store.syncActiveHost(profile)
                if (profile == null) {
                    mutableUiState.value = HostResourcesUiReducer.onReset()
                } else {
                    refresh()
                }
            }
        }
        viewModelScope.launch {
            store.state.collect { storeState ->
                mutableUiState.update { prev ->
                    HostResourcesUiReducer.onSnapshotUpdated(
                        previous = prev,
                        resources = storeState.hostResources,
                        servers = storeState.servers,
                        serversLoaded = storeState.serversLoaded,
                        nowEpochMs = System.currentTimeMillis(),
                    )
                }
            }
        }
        viewModelScope.launch {
            store.realtimeEvents().collect { tagged ->
                store.applyTaggedEvent(tagged)
            }
        }
    }

    fun refresh() {
        viewModelScope.launch {
            store.refresh()
        }
    }

    fun setOffline(offline: Boolean) {
        mutableUiState.update { prev ->
            HostResourcesUiReducer.onOfflineChanged(prev, offline)
        }
    }

    fun updateNow(nowEpochMs: Long) {
        mutableUiState.update { prev ->
            if (prev.nowEpochMs == nowEpochMs) prev else prev.copy(nowEpochMs = nowEpochMs)
        }
    }

    fun openSheet() {
        mutableUiState.update(HostResourcesUiReducer::onOpenSheet)
    }

    fun closeSheet() {
        mutableUiState.update(HostResourcesUiReducer::onCloseSheet)
    }
}
