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

    fun isExpired(host: HostProfile): Boolean {
        val expiredEpoch = epochs.value[host.id] ?: return false
        return expiredEpoch >= host.pairedAtEpochMs
    }

    fun expire(host: HostProfile) {
        mutableEpochs.update { current ->
            val previous = current[host.id]
            val next = if (previous == null) host.pairedAtEpochMs else maxOf(previous, host.pairedAtEpochMs)
            current + (host.id to next)
        }
    }
}
