package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

@Singleton
class SessionExpiry @Inject constructor() {
    private val mutableEpochs = MutableStateFlow<Map<String, Long>>(emptyMap())
    val epochs = mutableEpochs.asStateFlow()

    fun isExpired(host: HostProfile): Boolean = epochs.value[host.id] == host.pairedAtEpochMs

    fun expire(host: HostProfile) {
        mutableEpochs.update { current -> current + (host.id to host.pairedAtEpochMs) }
    }
}
