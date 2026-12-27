package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.data.repository.HostResourcesStore
import com.agentflow.mobile.data.repository.HostResourcesStoreState
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.components.HostPressureHide
import com.agentflow.mobile.ui.components.HostPressureHideMode
import com.agentflow.mobile.ui.components.HostPressureHidePolicy
import com.agentflow.mobile.ui.components.HostResourcesFormatter
import com.agentflow.mobile.ui.components.HostResourcesUiReducer
import com.agentflow.mobile.ui.components.HostResourcesUiState
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@HiltViewModel
class HostResourcesViewModel internal constructor(
    private val store: HostResourcesStore,
    private val devicePrefs: DevicePrefs,
    private val clockMs: () -> Long,
) : ViewModel() {
    @Inject
    constructor(store: HostResourcesStore, devicePrefs: DevicePrefs) : this(store, devicePrefs, System::currentTimeMillis)

    private var hideExpiryJob: Job? = null
    private val mutableUiState = MutableStateFlow(HostResourcesUiState())
    val state: StateFlow<HostResourcesUiState> = mutableUiState.asStateFlow()

    init {
        viewModelScope.launch {
            store.activeProfile.collect { profile ->
                store.syncActiveHost(profile)
                if (profile == null) {
                    hideExpiryJob?.cancel()
                    hideExpiryJob = null
                    mutableUiState.value = HostResourcesUiReducer.onReset()
                } else {
                    refresh()
                }
            }
        }
        viewModelScope.launch {
            store.state.collect { storeState ->
                val hidden = advanceHide(storeState)
                mutableUiState.update { prev ->
                    HostResourcesUiReducer.onSnapshotUpdated(
                        previous = prev,
                        resources = storeState.hostResources,
                        servers = storeState.servers,
                        serversLoaded = storeState.serversLoaded,
                        hiddenPressureKind = hidden?.kind,
                    )
                }
            }
        }
        viewModelScope.launch {
            store.realtimeEvents().collect { tagged ->
                store.applyTaggedEvent(tagged)
            }
        }
        viewModelScope.launch {
            store.reconnectedEvents().collect { event ->
                if (store.matchesActiveHost(event.baseUrl, event.binding)) {
                    refresh()
                }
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

    fun openSheet() {
        mutableUiState.update(HostResourcesUiReducer::onOpenSheet)
    }

    fun closeSheet() {
        mutableUiState.update(HostResourcesUiReducer::onCloseSheet)
    }

    fun hidePressure(mode: HostPressureHideMode) {
        val storeState = store.state.value
        val hostId = storeState.hostId ?: return
        val kind = HostResourcesFormatter.resolvePressureKind(storeState.hostResources) ?: return
        val hide = HostPressureHidePolicy.start(kind, mode, clockMs()) ?: return
        saveHide(hostId, hide)
        mutableUiState.update { HostResourcesUiReducer.onCloseSheet(it).copy(hiddenPressureKind = hide.kind) }
    }

    fun showPressure() {
        val hostId = store.state.value.hostId ?: return
        saveHide(hostId, null)
        mutableUiState.update { it.copy(hiddenPressureKind = null) }
    }

    private fun advanceHide(storeState: HostResourcesStoreState): HostPressureHide? {
        val hostId = storeState.hostId ?: run {
            hideExpiryJob?.cancel()
            hideExpiryJob = null
            return null
        }
        val saved = HostPressureHide.decode(devicePrefs.hostPressureHide(hostId)) ?: run {
            hideExpiryJob?.cancel()
            hideExpiryJob = null
            return null
        }
        val resources = storeState.hostResources ?: return saved
        val next = HostPressureHidePolicy.advance(saved, HostResourcesFormatter.resolvePressureKind(resources), clockMs())
        saveHide(hostId, next)
        return next
    }

    private fun saveHide(hostId: String, hide: HostPressureHide?) {
        val record = hide?.encode()
        if (record != devicePrefs.hostPressureHide(hostId)) devicePrefs.setHostPressureHide(hostId, record)
        hideExpiryJob?.cancel()
        hideExpiryJob = null
        val untilMs = hide?.untilEpochMs ?: return
        hideExpiryJob = viewModelScope.launch {
            delay((untilMs - clockMs()).coerceAtLeast(0L))
            val hidden = advanceHide(store.state.value)
            mutableUiState.update { it.copy(hiddenPressureKind = hidden?.kind) }
        }
    }
}
