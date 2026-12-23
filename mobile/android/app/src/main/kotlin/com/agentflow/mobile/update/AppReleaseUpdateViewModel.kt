package com.agentflow.mobile.update

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.prefs.DevicePrefs
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import javax.inject.Inject

@HiltViewModel
class AppReleaseUpdateViewModel internal constructor(
    private val updateSource: AppReleaseUpdateSource,
    private val persistAlertsEnabled: (Boolean) -> Unit,
    initialAlertsEnabled: Boolean,
    alertsFlow: StateFlow<Boolean>?,
) : ViewModel() {

    @Inject
    constructor(
        updateSource: AppReleaseUpdateSource,
        devicePrefs: DevicePrefs,
    ) : this(
        updateSource = updateSource,
        persistAlertsEnabled = devicePrefs::setAppUpdateAlerts,
        initialAlertsEnabled = devicePrefs.state.value.appUpdateAlertsEnabled,
        alertsFlow = null,
    ) {
        if (devicePrefs.state.value.appUpdateAlertsEnabled) checkForUpdates()
        viewModelScope.launch {
            devicePrefs.state.collect { prefs ->
                mutableState.update { AppReleaseUpdateReducer.setAlertsEnabled(it, prefs.appUpdateAlertsEnabled) }
            }
        }
    }

    private val mutableState = MutableStateFlow(
        AppReleaseUpdateUiState(
            installedBuild = updateSource.installedBuild(),
            alertsEnabled = initialAlertsEnabled,
        ),
    )
    val state: StateFlow<AppReleaseUpdateUiState> = mutableState.asStateFlow()

    private var activeCheckJob: Job? = null

    init {
        if (alertsFlow != null) {
            viewModelScope.launch {
                alertsFlow.collect { enabled ->
                    mutableState.update { AppReleaseUpdateReducer.setAlertsEnabled(it, enabled) }
                }
            }
        }
    }

    fun checkForUpdates() {
        var requestId = 0L
        var installed: AppReleaseInstalledBuild? = null
        while (true) {
            val current = mutableState.value
            val started = AppReleaseUpdateReducer.beginCheck(current) ?: return
            val (checkingState, nextRequestId) = started
            if (mutableState.compareAndSet(current, checkingState)) {
                requestId = nextRequestId
                installed = checkingState.installedBuild
                break
            }
        }
        val targetBuild = installed ?: return
        activeCheckJob = viewModelScope.launch {
            val outcome = try {
                updateSource.checkForAppUpdate(targetBuild)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Throwable) {
                AppReleaseCheckOutcome.Unavailable(error.message)
            }
            mutableState.update { current ->
                AppReleaseUpdateReducer.applyCheckOutcome(current, requestId, outcome)
            }
        }
    }

    fun toggleReleaseNotes() {
        mutableState.update(AppReleaseUpdateReducer::toggleReleaseNotes)
    }

    fun openGuideSheet() {
        mutableState.update(AppReleaseUpdateReducer::openGuideSheet)
    }

    fun closeGuideSheet() {
        mutableState.update(AppReleaseUpdateReducer::closeGuideSheet)
    }

    fun toggleDeferCurrentVersion(): Boolean {
        var didDefer = false
        mutableState.update { current ->
            val (next, deferredNow) = AppReleaseUpdateReducer.toggleDeferCurrentVersion(current)
            didDefer = deferredNow
            next
        }
        return didDefer
    }

    fun toggleAlertsEnabled() {
        val next = !mutableState.value.alertsEnabled
        mutableState.update { AppReleaseUpdateReducer.setAlertsEnabled(it, next) }
        persistAlertsEnabled(next)
    }

    override fun onCleared() {
        activeCheckJob?.cancel()
        super.onCleared()
    }
}
